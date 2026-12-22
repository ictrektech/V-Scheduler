use super::*;
use anyhow::{Context, bail};
use axum::body::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path as FilePath, PathBuf},
};

const SHARE: &str = "/modelhub-shared";
const MAX_FILES: usize = 2048;
pub const CHUNK: usize = 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    source: String,
    model_id: String,
    pub(crate) files: Vec<File>,
}
impl Manifest {
    fn id(&self) -> Result<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(self)?)))
    }
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            canonical(&self.source, &self.model_id)? == self.model_id,
            "invalid weight model"
        );
        ensure!(
            !self.files.is_empty() && self.files.len() <= MAX_FILES,
            "invalid file count"
        );
        let mut paths = HashSet::new();
        for file in &self.files {
            ensure!(
                file.path.len() <= 512 && digest(&file.sha256) && paths.insert(&file.path),
                "invalid file record"
            );
            safe_relative(&file.path)?;
            if self.source == "ollama" {
                let expected = ollama_manifest(&self.model_id)?;
                ensure!(
                    FilePath::new(&file.path) == expected
                        || file.path.strip_prefix("blobs/sha256-") == Some(file.sha256.as_str()),
                    "invalid Ollama file"
                );
            }
        }
        Ok(())
    }
}
pub struct Plan {
    pub manifest: Manifest,
    files: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRef {
    pub source: String,
    pub model_id: String,
}

fn enabled() -> bool {
    std::env::var("SCHEDULER_REMOTE_OLLAMA_WORKER").as_deref() == Ok("true")
}

pub(super) fn routes() -> Router<Arc<Hub>> {
    if !enabled() {
        return Router::new();
    }
    Router::new()
        .route("/api/v1/node-weights/shared", post(shared))
        .route("/api/v1/node-weights/transfers", post(begin))
        .route(
            "/api/v1/node-weights/transfers/{id}/complete",
            post(complete),
        )
        .route(
            "/api/v1/node-weights/transfers/{id}/{index}",
            axum::routing::put(write_chunk),
        )
}

pub(super) fn allowed_share(path: &FilePath) -> bool {
    enabled() && path.starts_with(FilePath::new(SHARE).join("export"))
}

pub(super) fn shared_store() -> Option<Store> {
    enabled().then(|| Store { root: SHARE.into() })
}

// The primary publishes its model registry atomically. Read it without taking
// a write lock on the read-only mount or copying entries into the local registry.
pub(super) fn shared_models(store: &Store) -> impl Iterator<Item = (String, Value)> + '_ {
    let registry = storage::read(&store.root.join("registry/models.json"))
        .ok().flatten().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    registry.into_iter().filter_map(|(key, mut model)| {
        let source = model["source"].as_str()?;
        if model["status"] != "ready" {
            return None;
        }
        let id = canonical(source, &key).ok()?;
        let root = store.model_root(source, &id).ok()?;
        let ollama = source == "ollama";
        model["path"] = json!(root);
        if ollama {
            if !root.join(ollama_manifest(&id).ok()?).is_file() {
                return None;
            }
        } else if !store.access(&model).ok()?.is_dir() {
            return None;
        }
        model["model_id"] = json!(id);
        model["weight_transport"] = json!("nfs");
        model["shared_read_only"] = json!(true);
        Some((id, model))
    })
}

pub(super) async fn prepare_shared_ollama(hub: &Hub, store: Store, model: &str) -> Result<()> {
    let id = canonical("ollama", model)?;
    let local_manifest = hub.store.model_root("ollama", &id)?.join(ollama_manifest(&id)?);
    if local_manifest.is_file() || !shared_models(&store).any(|(key, _)| key == id) {
        return Ok(());
    }
    let _model = hub.lock_model_change(&id).await?;
    if !local_manifest.is_file() {
        ensure_ready(hub, &id).await?;
        let plan = tokio::task::spawn_blocking(move || {
            plan(store.root, &ModelRef { source: "ollama".into(), model_id: id })
        }).await??;
        install(hub, &plan.manifest, &plan.files, true)?;
    }
    Ok(())
}

fn worker() -> Api<()> {
    if enabled() {
        Ok(())
    } else {
        Err(missing("node weight receiver is unavailable"))
    }
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn hash(path: &FilePath) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}
pub fn canonical(source: &str, id: &str) -> Result<String> {
    let id = normalize_id(source, id)?;
    if source != "ollama" {
        return Ok(id);
    }
    let name = id.strip_prefix("ollama://").unwrap();
    ensure!(
        name.len() <= 240
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._:/-".contains(&c)),
        "invalid Ollama name"
    );
    safe_relative(name)?;
    Ok(if name.rsplit('/').next().unwrap_or("").contains(':') {
        id
    } else {
        format!("{id}:latest")
    })
}
fn ollama_manifest(id: &str) -> Result<PathBuf> {
    let name = id
        .strip_prefix("ollama://")
        .context("invalid Ollama model")?;
    let (repo, tag) = name.rsplit_once(':').context("missing model tag")?;
    let count = repo.split('/').count();
    ensure!(
        (1..=3).contains(&count)
            && !tag.is_empty()
            && !tag.contains('/')
            && safe_relative(tag).is_ok(),
        "invalid Ollama model"
    );
    let repo = match count {
        1 => format!("registry.ollama.ai/library/{repo}"),
        2 => format!("registry.ollama.ai/{repo}"),
        _ => repo.to_owned(),
    };
    Ok(FilePath::new("manifests")
        .join(safe_relative(&repo)?)
        .join(tag))
}
fn ollama_blobs(path: &FilePath) -> Result<Vec<(String, u64)>> {
    ensure!(
        fs::metadata(path)?.len() <= 1024 * 1024,
        "invalid Ollama manifest"
    );
    let entries: Value = serde_json::from_reader(fs::File::open(path)?)?;
    let layers = entries["layers"]
        .as_array()
        .context("missing manifest layers")?;
    ensure!(
        !layers.is_empty() && layers.len() < MAX_FILES,
        "invalid manifest layers"
    );
    let mut out = std::collections::BTreeMap::new();
    for entry in std::iter::once(&entries["config"]).chain(layers) {
        let digest_ref = entry["digest"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|sha| digest(sha))
            .context("invalid blob digest")?;
        let size = entry["size"].as_u64().context("invalid blob size")?;
        ensure!(
            out.insert(digest_ref.to_owned(), size)
                .is_none_or(|previous| previous == size),
            "conflicting blob size"
        );
    }
    Ok(out.into_iter().collect())
}
fn entry(base: &FilePath, path: &str, expected: Option<(&str, u64)>,
         primary_verified: bool) -> Result<(File, PathBuf)> {
    let file = base.join(safe_relative(path)?).canonicalize()?;
    ensure!(
        file.is_file() && file.starts_with(base),
        "weight file outside model root"
    );
    let size = fs::metadata(&file)?.len();
    let sha256 = if let Some((sha, _)) = expected.filter(|_| primary_verified) {
        let _ = fs::File::open(&file)?;
        sha.to_owned()
    } else {
        hash(&file)?
    };
    if let Some((sha, len)) = expected {
        ensure!(
            sha256 == sha && size == len,
            "Ollama weight does not match manifest"
        );
    }
    Ok((
        File {
            path: path.into(),
            size,
            sha256,
        },
        file,
    ))
}
fn plan(root: PathBuf, input: &ModelRef) -> Result<Plan> {
    let id = canonical(&input.source, &input.model_id)?;
    let root = root.canonicalize()?;
    let mut entries = Vec::new();
    if input.source == "ollama" {
        let primary_verified = root == FilePath::new(SHARE) &&
            shared_models(&Store { root: root.clone() }).any(|(model, _)| model == id);
        let base = root.join("ollama/models").canonicalize()?;
        ensure!(base.starts_with(&root), "invalid Ollama storage");
        let manifest = ollama_manifest(&id)?;
        let metadata = entry(
            &base,
            manifest.to_str().context("invalid manifest path")?,
            None,
            false,
        )?;
        for (digest, size) in ollama_blobs(&metadata.1)? {
            entries.push(entry(
                &base,
                &format!("blobs/sha256-{digest}"),
                Some((&digest, size)),
                primary_verified,
            )?);
        }
        entries.push(metadata);
    } else {
        let store = Store { root };
        let path = store.model_root(&input.source, &id)?;
        let model = json!({"path":path,"source":input.source});
        let base = store.access(&model)?;
        let directory = store.local_files(&model)?;
        ensure!(directory.len() <= MAX_FILES, "too many weight files");
        for row in directory {
            entries.push(entry(
                &base,
                row["path"].as_str().context("invalid repository file")?,
                None,
                false,
            )?);
        }
    }
    let (records, paths) = entries.into_iter().unzip();
    let manifest = Manifest {
        source: input.source.clone(),
        model_id: id,
        files: records,
    };
    manifest.validate()?;
    Ok(Plan {
        manifest,
        files: paths,
    })
}
pub fn main_plan(input: &ModelRef) -> Result<Plan> {
    plan(
        PathBuf::from(download::env("MODELS_BASE_DIR", "/data")),
        input,
    )
}
impl Plan {
    pub fn chunks(&self, index: usize, offset: u64) -> Result<std::io::Take<fs::File>> {
        let mut file = fs::File::open(&self.files[index])?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(file.take(self.manifest.files[index].size.saturating_sub(offset)))
    }
    pub fn sizes(&self) -> Vec<u64> {
        self.manifest.files.iter().map(|f| f.size).collect()
    }
}

fn staging(store: &Store, id: &str) -> Result<PathBuf> {
    ensure!(digest(id), "invalid transfer id");
    Ok(store.root.join("weight-transfers").join(id))
}
fn load(dir: &FilePath) -> Result<Manifest> {
    let value = read(&dir.join("manifest.json"))?.context("transfer manifest missing")?;
    let manifest: Manifest = serde_json::from_value(value)?;
    manifest.validate()?;
    Ok(manifest)
}

pub(super) async fn begin(
    State(hub): State<Arc<Hub>>,
    Json(manifest): Json<Manifest>,
) -> Api<Json<Value>> {
    worker()?;
    manifest.validate()?;
    let id = manifest.id()?;
    let dir = staging(&hub.store, &id)?;
    let _lock = FileLock::acquire(&hub.store.root.join("shared/locks/node-transfer.lock"))?;
    fs::create_dir_all(&dir).map_err(anyhow::Error::from)?;
    if read(&dir.join("receipt.json"))?.is_some() {
        if hub
            .store
            .model(&manifest.model_id)
            .is_ok_and(|current| current["version"] == id && current["status"] == "ready")
        {
            return Ok(Json(
                json!({"transfer_id": id,"offsets":manifest.files.iter().map(|file|file.size).collect::<Vec<_>>()}),
            ));
        }
        fs::remove_file(dir.join("receipt.json")).map_err(anyhow::Error::from)?;
    }

    atomic_json(
        &dir.join("manifest.json"),
        &serde_json::to_value(&manifest).map_err(anyhow::Error::from)?,
    )?;
    let offsets: Vec<_> = manifest
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            fs::metadata(dir.join(i.to_string()))
                .map(|m| m.len().min(f.size))
                .unwrap_or(0)
        })
        .collect();
    Ok(Json(json!({"transfer_id":id,"offsets":offsets})))
}

#[derive(Deserialize)]
pub(super) struct Offset {
    offset: u64,
}
pub(super) async fn write_chunk(
    State(hub): State<Arc<Hub>>,
    Path((id, index)): Path<(String, usize)>,
    Query(offset): Query<Offset>,
    bytes: Bytes,
) -> Api<Json<Value>> {
    worker()?;
    let dir = staging(&hub.store, &id)?;
    let reference = load(&dir)?;
    let file = reference
        .files
        .get(index)
        .ok_or_else(|| bad("invalid file index"))?;
    if bytes.is_empty()
        || bytes.len() > CHUNK
        || offset.offset > file.size
        || bytes.len() as u64 > file.size - offset.offset
    {
        return Err(bad("invalid transfer offset or chunk size"));
    }
    let _lock = FileLock::acquire(&hub.store.root.join("shared/locks/node-transfer.lock"))?;
    let mut out = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join(index.to_string()))
        .map_err(anyhow::Error::from)?;
    let actual = out.metadata().map_err(anyhow::Error::from)?.len();
    if offset.offset != actual {
        return Ok(Json(json!({"offset":actual})));
    }
    out.write_all(&bytes).map_err(anyhow::Error::from)?;
    out.sync_data().map_err(anyhow::Error::from)?;
    Ok(Json(json!({"offset":actual+bytes.len() as u64})))
}

fn install_weight(
    file: &FilePath,
    destination: &FilePath,
    digest: &str,
    shared: bool,
) -> Result<()> {
    let parent = destination
        .parent()
        .context("missing weight parent directory")?;
    fs::create_dir_all(parent)?;
    if !shared && destination.is_symlink() {
        // Switching to SSH must work even if the old NFS mount has gone away.
        let temporary = parent.join(format!(".weight-{}", uuid::Uuid::new_v4()));
        fs::hard_link(file, &temporary)?;
        if let Err(error) = fs::rename(&temporary, destination) {
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
    } else if shared && destination.is_symlink() && destination.canonicalize().ok().as_deref() == Some(file) {
        return Ok(());
    } else if destination.exists() {
        ensure!(
            hash(destination)? == digest,
            "existing weight has a conflicting digest"
        );
    } else if shared {
        std::os::unix::fs::symlink(file, destination)?;
    } else {
        fs::hard_link(file, destination)?;
    }
    Ok(())
}

fn install(hub: &Hub, manifest: &Manifest, files: &[PathBuf], shared: bool) -> Result<Value> {
    let id = &manifest.model_id;
    let revision = manifest.id()?;
    let _lock = FileLock::acquire(&hub.store.root.join("shared/locks/node-transfer.lock"))?;
    let root = hub.store.model_root(&manifest.source, id)?;
    if manifest.source == "ollama" {
        let manifest_name = ollama_manifest(id)?;
        let manifest_index = manifest
            .files
            .iter()
            .position(|f| FilePath::new(&f.path) == manifest_name)
            .context("missing Ollama manifest")?;
        let required = ollama_blobs(&files[manifest_index])?;
        ensure!(
            required.iter().all(|(sha, size)| manifest
                .files
                .iter()
                .any(|file| file.path == format!("blobs/sha256-{sha}") && file.size == *size)),
            "Ollama manifest references missing weights"
        );
        for (index, (record, file)) in manifest.files.iter().zip(files).enumerate() {
            if index == manifest_index {
                continue;
            }
            let destination = root.join(safe_relative(&record.path)?);
            install_weight(file, &destination, &record.sha256, shared)?;
        }
        let destination = root.join(manifest_name);
        fs::create_dir_all(destination.parent().unwrap())?;
        atomic_json(
            &destination,
            &serde_json::from_reader(fs::File::open(&files[manifest_index])?)?,
        )?;
    } else {
        let snapshot = root.join("snapshots").join(&revision);
        fs::create_dir_all(&snapshot)?;
        for (record, file) in manifest.files.iter().zip(files) {
            let destination = snapshot.join(safe_relative(&record.path)?);
            install_weight(file, &destination, &record.sha256, shared)?;
        }
        publish(&root, &revision)?;
    }
    let shared_revision = if shared {
        shared_store().and_then(|store| shared_models(&store)
            .find_map(|(model, entry)| (model == *id).then(|| entry["version"].clone())))
    } else { None };
    let record = json!({"model_id":id,"source":manifest.source,"name":id.split_once("://").map_or(id.as_str(),|(_,name)|name),
        "path":root,"status":"ready","size":manifest.files.iter().map(|file|file.size).sum::<u64>(),"files":null,
        "version":revision,"shared_revision":shared_revision,"created_at":now(),"weight_transport":if shared {"nfs"} else {"ssh"}});
    hub.store.put_model(record.clone())?;
    Ok(record)
}
pub(super) async fn complete(
    State(hub): State<Arc<Hub>>,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    worker()?;
    let dir = staging(&hub.store, &id)?;
    let manifest = load(&dir)?;
    ensure_ready(&hub, &manifest.model_id).await?;
    let _model = hub.lock_model_change(&manifest.model_id).await?;
    let result = tokio::task::spawn_blocking(move || -> Result<Value> {
        if let Some(receipt) = read(&dir.join("receipt.json"))? {
            return Ok(receipt);
        }
        let mut files = Vec::new();
        for (index, entry) in manifest.files.iter().enumerate() {
            let path = dir.join(index.to_string());
            if entry.size == 0 && !path.exists() {
                fs::File::create(&path)?;
            }
            if fs::metadata(&path)?.len() != entry.size || hash(&path)? != entry.sha256 {
                fs::remove_file(path)?;
                bail!("weight checksum mismatch");
            }
            files.push(path);
        }
        let record = install(&hub, &manifest, &files, false)?;
        atomic_json(&dir.join("receipt.json"), &record)?;
        for file in files {
            fs::remove_file(file)?;
        }
        Ok(record)
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(result))
}
async fn ensure_ready(hub: &Hub, id: &str) -> Result<()> {
    ensure!(
        !hub.active
            .lock()
            .await
            .values()
            .any(|(model, _)| model == id),
        "model has an active download"
    );
    Ok(())
}
pub(super) async fn shared(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<ModelRef>,
) -> Api<Json<Value>> {
    worker()?;
    let id = canonical(&input.source, &input.model_id)?;
    ensure_ready(&hub, &id).await?;
    let _model = hub.lock_model_change(&id).await?;
    let result = tokio::task::spawn_blocking(move || -> Result<Value> {
        let plan = plan(PathBuf::from(SHARE), &input)?;
        install(&hub, &plan.manifest, &plan.files, true)
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn primary_catalog_resolves_weights_on_target_share() {
        let root = std::env::temp_dir().join(format!("shared-catalog-{}", uuid::Uuid::new_v4()));
        let shared = Store::new(root.clone()).unwrap();
        let id = "ms://publisher/model";
        let repo = shared.model_root("ms", id).unwrap();
        let snapshot = repo.join("snapshots/ready");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("weights.bin"), b"shared").unwrap();
        publish(&repo, "ready").unwrap();
        shared.put_model(json!({"model_id":id,"source":"ms","status":"ready","path":"/data/export/ms/publisher/model"})).unwrap();
        shared.put_model(json!({"model_id":"hf://publisher/absent","source":"hf","status":"ready","path":"/etc"})).unwrap();
        let rows = shared_models(&shared).collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, id);
        assert_eq!(rows[0].1["shared_read_only"], true);
        assert_eq!(shared.local_files(&rows[0].1).unwrap()[0]["path"], "weights.bin");
        assert_eq!(shared.model(id).unwrap()["path"], "/data/export/ms/publisher/model");
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn first_ollama_start_links_primary_weights() {
        let root = std::env::temp_dir().join(format!("shared-ollama-{}", uuid::Uuid::new_v4()));
        let shared = Store::new(root.join("primary")).unwrap();
        let id = "ollama://fixture";
        let canonical_id = "ollama://fixture:latest";
        let weights = shared.model_root("ollama", id).unwrap();
        let digest = format!("{:x}", Sha256::digest(b"abc"));
        let blob = format!("blobs/sha256-{digest}");
        fs::create_dir_all(weights.join("blobs")).unwrap();
        fs::write(weights.join(&blob), b"abc").unwrap();
        let manifest = ollama_manifest(canonical_id).unwrap();
        fs::create_dir_all(weights.join(&manifest).parent().unwrap()).unwrap();
        let entry = json!({"digest":format!("sha256:{digest}"),"size":3});
        atomic_json(&weights.join(&manifest), &json!({"config":entry,"layers":[entry]})).unwrap();
        shared.put_model(json!({"model_id":id,"source":"ollama","status":"ready"})).unwrap();
        let hub = Hub {
            store: Store::new(root.join("target")).unwrap(),
            client: reqwest::Client::new(),
            active: Default::default(),
            model_locks: Default::default(),
        };
        let target = hub.store.model_root("ollama", id).unwrap();
        assert!(!target.join(&manifest).exists());
        prepare_shared_ollama(&hub, shared.clone(), "fixture").await.unwrap();
        prepare_shared_ollama(&hub, shared, "fixture").await.unwrap();
        assert!(target.join(manifest).is_file());
        assert_eq!(fs::read_link(target.join(&blob)).unwrap(), weights.join(blob).canonicalize().unwrap());
        assert_eq!(hub.store.model(canonical_id).unwrap()["weight_transport"], "nfs");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sha_verified_ssh_snapshot_lands_in_target_store() {
        let scratch = std::env::temp_dir().join(format!("ollama-weights-{}", uuid::Uuid::new_v4()));
        let primary = Store::new(scratch.join("primary")).unwrap();
        let remote = Store::new(scratch.join("remote")).unwrap();
        let local = primary.model_root("hf", "hf://fixtures/embedding").unwrap();
        fs::create_dir_all(local.join("snapshots/first")).unwrap();
        fs::write(local.join("snapshots/first/weights.gguf"), b"test-weights").unwrap();
        publish(&local, "first").unwrap();
        let input = ModelRef {
            source: "hf".into(),
            model_id: "fixtures/embedding".into(),
        };
        let plan = plan(primary.root.clone(), &input).unwrap();
        assert_eq!(plan.sizes(), vec![12]);
        let mut resumed = Vec::new();
        plan.chunks(0, 5)
            .unwrap()
            .read_to_end(&mut resumed)
            .unwrap();
        assert_eq!(resumed, b"weights");
        let staged = remote.root.join("staged");
        fs::copy(&plan.files[0], &staged).unwrap();
        let hub = Hub {
            store: remote,
            client: reqwest::Client::new(),
            active: Default::default(),
            model_locks: Default::default(),
        };
        let shared = install(&hub, &plan.manifest, &plan.files, true).unwrap();
        let destination = hub.store.access(&shared).unwrap().join("weights.gguf");
        assert!(destination.is_symlink());
        // A disconnected share must not prevent restoring a verified local copy.
        fs::remove_file(&plan.files[0]).unwrap();
        let installed = install(&hub, &plan.manifest, &[staged], false).unwrap();
        let destination = hub.store.access(&installed).unwrap().join("weights.gguf");
        assert!(!destination.is_symlink());
        assert_eq!(hash(&destination).unwrap(), plan.manifest.files[0].sha256);
        assert_eq!(installed["weight_transport"], "ssh");
        let mut unsafe_manifest = plan.manifest;
        unsafe_manifest.files[0].path = "../../not-a-weight".into();
        assert!(unsafe_manifest.validate().is_err());
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_manifest_paths_match_repository_and_tag() {
        assert_eq!(
            ollama_manifest("ollama://llama3:latest").unwrap(),
            FilePath::new("manifests/registry.ollama.ai/library/llama3/latest")
        );
        assert_eq!(
            ollama_manifest("ollama://owner/model:small").unwrap(),
            FilePath::new("manifests/registry.ollama.ai/owner/model/small")
        );
        assert!(ollama_manifest("ollama://name:../subdir").is_err());
        assert!(canonical("ollama", "name/../other").is_err());
    }
}

pub(crate) async fn restore_snapshot(manifest: Manifest, files: Vec<PathBuf>) -> Result<()> {
    let hub = super::ACTIVE_HUB.get().and_then(std::sync::Weak::upgrade).context("model hub unavailable")?;
    manifest.validate()?;
    ensure_ready(&hub, &manifest.model_id).await?;
    let _guard = hub.lock_model_change(&manifest.model_id).await?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        ensure!(files.len() == manifest.files.len(), "missing files");
        for (file, record) in files.iter().zip(&manifest.files) {
            ensure!(file.metadata()?.len() == record.size && hash(file)? == record.sha256, "weight digest mismatch");
        }
        install(&hub, &manifest, &files, false)?;
        Ok(())
    }).await?
}
