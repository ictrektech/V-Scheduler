#[path = "../../platform/shared/application_backend_channel.rs"]
pub(super) mod wire;
use super::*;
use axum::body::Bytes;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, io::{self, Read}, os::unix::fs::MetadataExt,
    path::{Path as FsPath, PathBuf}, sync::{Mutex, OnceLock}, time::Duration};

fn conflict(code: &'static str) -> Error {
    Error(StatusCode::CONFLICT, code)
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    model_id: String,
    files: Vec<File>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    file_id: String,
    path: String,
    size_bytes: u64,
    sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime_path: Option<String>,
}

impl Manifest {
    fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        let shared = self.source.as_deref() == Some("shared");
        !self.model_id.is_empty()
            && self.model_id.len() <= 512
            && !self.model_id.chars().any(char::is_control)
            && (self.source.is_none() || shared)
            && (1..=32).contains(&self.files.len())
            && self.files.iter().all(|file| {
                wire::identifier(&file.file_id)
                    && ids.insert(&file.file_id)
                    && !file.path.starts_with('.')
                    && (1..=200).contains(&file.path.len())
                    && !file.path.contains(['/', '\\'])
                    && !file.path.chars().any(char::is_control)
                    && match file.shared_path.as_deref() {
                        Some(path) if shared => path.len() <= 1024
                            && !path.contains('\\') && !path.chars().any(char::is_control)
                            && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                            && path.rsplit('/').next() == Some(file.path.as_str()),
                        None => !shared,
                        _ => false,
                    }
                    && (1..=(1_u64 << 40)).contains(&file.size_bytes)
                    && file.runtime_path.as_deref().is_none_or(|path| !shared && path.len() <= 1024
                        && !path.contains('\\') && !path.chars().any(char::is_control)
                        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                        && path.rsplit('/').next() == Some(file.path.as_str()))
                    && file.sha256.len() == 64
                    && file.sha256.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
    }
}

type Fingerprint = (u64, u64, u64, i64, i64, i64, i64);
type VerifiedFiles = HashMap<PathBuf, (Fingerprint, String)>;

fn fingerprint(metadata: &fs::Metadata) -> Fingerprint {
    (metadata.dev(), metadata.ino(), metadata.len(), metadata.mtime(), metadata.mtime_nsec(),
     metadata.ctime(), metadata.ctime_nsec())
}

// Only the primary may attest to a revision in the primary's export. Resolve
// mutable `current` links before sending paths to a read-only NFS worker.
fn verify_primary_export(root: &FsPath, manifest: &mut Manifest) -> io::Result<()> {
    static CACHE: OnceLock<Mutex<VerifiedFiles>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let root = root.canonicalize()?;
    let invalid_file = || io::Error::new(io::ErrorKind::InvalidData, "invalid primary weight revision");
    for row in &mut manifest.files {
        let requested = root.join(row.shared_path.as_ref().ok_or_else(invalid_file)?);
        let pinned = requested.parent().ok_or_else(invalid_file)?.canonicalize()?.join(&row.path);
        let path = pinned.canonicalize()?;
        let relative = pinned.strip_prefix(&root).map_err(|_| invalid_file())?;
        if !(relative.starts_with("export/hf") || relative.starts_with("export/ms") || relative.starts_with("ollama/models"))
            || !path.starts_with(root.join(relative.components().take(2).collect::<PathBuf>()))
            || relative.file_name().and_then(|name| name.to_str()) != Some(row.path.as_str()) {
            return Err(invalid_file());
        }
        let before = path.metadata()?;
        if !before.is_file() || before.len() != row.size_bytes { return Err(invalid_file()); }
        let identity = fingerprint(&before);
        let cached = crate::modelhub::storage::verified_snapshot_checksum(&path, &before).or_else(|| {
            cache.lock().unwrap().get(&path).filter(|(stamp, _)| *stamp == identity)
                .map(|(_, digest)| digest.clone())
        });
        let digest = match cached {
            Some(digest) => digest,
            None => {
                let mut input = fs::File::open(&path)?;
                let mut digest = Sha256::new();
                let mut buf = vec![0; 1024 * 1024];
                loop {
                    let read = input.read(&mut buf)?;
                    if read == 0 { break; }
                    digest.update(&buf[..read]);
                }
                if fingerprint(&path.metadata()?) != identity { return Err(invalid_file()); }
                let digest = format!("{:x}", digest.finalize());
                let mut saved = cache.lock().unwrap();
                if saved.len() >= 4096 { saved.clear(); }
                saved.insert(path.clone(), (identity, digest.clone()));
                digest
            }
        };
        if digest != row.sha256 { return Err(invalid_file()); }
        row.shared_path = Some(relative.to_str().ok_or_else(invalid_file)?.to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn nfs_receipt_pins_the_snapshot_and_rejects_mismatched_weights() {
        let root = std::env::temp_dir().join(format!("scheduler-weight-receipt-{}", Uuid::new_v4()));
        let repo = root.join("export/ms/owner/repo");
        let snapshot = repo.join("snapshots/version-one");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("weight.safetensors"), b"weights").unwrap();
        symlink("snapshots/version-one", repo.join("current")).unwrap();
        crate::modelhub::storage::record_directory_sha256(&snapshot).unwrap();
        let mut manifest: Manifest = serde_json::from_value(json!({
            "model_id":"test-model", "source":"shared", "files":[{
                "file_id":"model", "path":"weight.safetensors", "size_bytes":7,
                "sha256": format!("{:x}", Sha256::digest(b"weights")),
                "shared_path":"export/ms/owner/repo/current/weight.safetensors"
            }]
        })).unwrap();
        verify_primary_export(&root, &mut manifest).unwrap();
        assert_eq!(manifest.files[0].shared_path.as_deref(),
            Some("export/ms/owner/repo/snapshots/version-one/weight.safetensors"));
        fs::write(snapshot.join("weight.safetensors"), b"changed").unwrap();
        assert!(verify_primary_export(&root, &mut manifest).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Offset {
    offset: u64,
}

pub(super) async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut manifest): Json<Manifest>,
) -> Api<Json<Value>> {
    if !manifest.valid() { return Err(invalid()); }
    let target = backend_deployments::channel_target(&app, &headers, &id).await?;
    if target.app_id != "com.ictrek.comfyui" && manifest.files.iter().any(|file| file.runtime_path.is_some()) {
        return Err(invalid());
    }
    let primary_verified = if manifest.source.is_some() {
        let mount = probe_model_hub(&app, &headers, &id).await?
            .ok_or_else(|| conflict("BACKEND_SHARED_MODEL_HUB_UNAVAILABLE"))?;
        target.kind == "ssh" && mount == ("nfs", true)
    } else { false };
    if primary_verified {
        manifest = tokio::task::spawn_blocking(move || {
            let root = std::env::var_os("MODELS_BASE_DIR").map(PathBuf::from).unwrap_or_else(|| "/data".into());
            verify_primary_export(&root, &mut manifest)?;
            Ok::<_, io::Error>(manifest)
        }).await.map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "BACKEND_PRIMARY_WEIGHT_CHECK_FAILED"))?
            .map_err(|_| conflict("BACKEND_PRIMARY_WEIGHTS_NOT_VERIFIED"))?;
    }
    let mut payload = serde_json::to_value(&manifest).map_err(|_| invalid())?;
    if primary_verified { payload["primary_verified"] = json!(true); }
    let bytes = serde_json::to_vec(&payload).map_err(|_| invalid())?;
    let mut tx = app.db.begin().await.map_err(unavailable)?;
    sqlx::query("SELECT id FROM vrs_backend_deployments WHERE id=$1 FOR SHARE")
        .bind(&id).fetch_optional(&mut *tx).await.map_err(unavailable)?;
    backend_models::ensure_model_not_deleting(&mut tx, &id, &manifest.model_id).await?;
    let reply = backend_deployments::exchange(&app, &headers, &id, wire::Operation::CreateTransfer, &bytes).await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(reply)
}

async fn probe_model_hub(app: &App, headers: &HeaderMap, id: &str) -> Api<Option<(&'static str, bool)>> {
    match backend_deployments::exchange(app, headers, id, wire::Operation::ModelHub, &[]).await {
        Ok(reply) => {
            let data = &reply.0["data"];
            Ok((data["state"] == "ready").then_some((if data["weight_transport"] == "local" {
                "local"
            } else {
                "nfs"
            }, data["configured_transport"] == "nfs" && data["weight_transport"] == "nfs"
                && data["primary_verification"] == true)))
        }
        Err(Error(_, "BACKEND_CHANNEL_UNAVAILABLE" | "BACKEND_TRANSFER_NOT_FOUND")) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) async fn model_hub(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let target = backend_deployments::channel_target(&app, &headers, &id).await?;
    let fallback = if target.kind == "ssh" { "ssh" } else { "copy" };
    let response = backend_deployments::exchange(&app, &headers, &id, wire::Operation::ModelHub, &[]).await;
    let data = match response {
        Ok(reply) => reply.0["data"].clone(),
        Err(Error(_, "BACKEND_CHANNEL_UNAVAILABLE" | "BACKEND_TRANSFER_NOT_FOUND")) => Value::Null,
        Err(error) => return Err(error),
    };
    let ready = data["state"] == "ready";
    let actual = if ready { if data["weight_transport"] == "local" { "local" } else { "nfs" } } else { fallback };
    let backup = if target.kind == "ssh" && data["configured_transport"].is_null() {
        let rows = backend_deployments::managed_inventory().await?;
        rows.iter().find(|row| row["id"] == target.id.as_str()).map(|row| {
            if row["app_model_hub_local"] == true { "local" }
            else if row["app_model_hub_nfs"] == true { "nfs" }
            else { "ssh" }
        }).ok_or_else(|| conflict("BACKEND_TARGET_MODEL_HUB_UNAVAILABLE"))?
    } else { actual };
    let configured = data["configured_transport"].as_str().filter(|mode| matches!(*mode, "local" | "nfs" | "ssh"))
        .unwrap_or(backup);
    Ok(ok(json!({"state": if ready { "ready" } else { "unavailable" },
        "weight_transport": actual, "configured_transport": configured})))
}

pub(super) async fn local_manifest(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, model_id)): Path<(String, String)>,
) -> Api<Json<Value>> {
    if !wire::model_identifier(&model_id) { return Err(invalid()); }
    if probe_model_hub(&app, &headers, &id).await?.is_none() {
        return Err(Error(StatusCode::CONFLICT, "BACKEND_SHARED_MODEL_HUB_UNAVAILABLE"));
    }
    backend_deployments::exchange(&app, &headers, &id, wire::Operation::LocalWeightManifest { model_id }, &[]).await
}

async fn target_hub(app: &App, headers: &HeaderMap, id: &str) -> Api<String> {
    let target = backend_deployments::channel_target(app, headers, id).await?;
    if target.kind != "ssh" || !matches!(probe_model_hub(app, headers, id).await?, Some(("local", _))) {
        return Err(conflict("BACKEND_TARGET_MODEL_HUB_UNAVAILABLE"));
    }
    Ok(target.id)
}

pub(super) async fn target_downloads(
    State(app): State<App>, headers: HeaderMap, Path(id): Path<String>,
) -> Api<Json<Value>> {
    let node = target_hub(&app, &headers, &id).await?;
    let result = target_hub_request(&node, "tasks", Value::Null).await?;
    let items = result.as_array().ok_or_else(|| conflict("BACKEND_TARGET_MODEL_HUB_UNAVAILABLE"))?;
    Ok(ok(json!({"items": items})))
}

pub(super) async fn target_download(
    State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(input): Json<Value>,
) -> Api<Json<Value>> {
    let node = target_hub(&app, &headers, &id).await?;
    let source = input["source"].as_str().filter(|source| matches!(*source, "hf" | "ms")).ok_or_else(invalid)?;
    let model_id = input["model_id"].as_str().ok_or_else(invalid)?;
    let model_id = crate::modelhub::node_weights::canonical(source, model_id).map_err(|_| invalid())?;
    let mut request = json!({"source": source, "model_id": model_id});
    if let Some(files) = input.get("files") {
        let files = files.as_array().filter(|rows| !rows.is_empty() && rows.len() <= 256).ok_or_else(invalid)?;
        if files.iter().any(|file| !file.as_str().is_some_and(|path| (1..=1024).contains(&path.len()))) {
            return Err(invalid());
        }
        request["files"] = json!(files);
        request["append"] = json!(true);
    }
    Ok(ok(target_hub_request(&node, "pull", request).await?))
}

pub(super) async fn target_models(
    State(app): State<App>, headers: HeaderMap, Path(id): Path<String>,
) -> Api<Json<Value>> {
    let node = target_hub(&app, &headers, &id).await?;
    let result = target_hub_request(&node, "models", Value::Null).await?;
    let models: Vec<_> = result.as_array().ok_or_else(|| conflict("BACKEND_TARGET_MODEL_HUB_UNAVAILABLE"))?.iter()
        .filter(|row| row["status"] == "ready" && row["shared_read_only"] != true)
        .map(|row| json!({"model_id": row["model_id"], "version": row["version"], "files": row["files"]})).collect();
    Ok(ok(json!({"items": models})))
}

async fn target_hub_request(node: &str, operation: &str, input: Value) -> Api<Value> {
    let unavailable = || Error(StatusCode::SERVICE_UNAVAILABLE, "BACKEND_TARGET_MODEL_HUB_UNAVAILABLE");
    let response = reqwest::Client::new().post(format!(
        "{}/nodes/{node}/application-model-hub/{operation}", crate::managed_nodes::origin(),
    )).timeout(Duration::from_secs(35)).json(&input).send().await.map_err(|_| unavailable())?;
    let value = response.error_for_status().map_err(|_| unavailable())?
        .json::<Value>().await.map_err(|_| unavailable())?;
    let status = value["status"].as_u64().and_then(|code| StatusCode::from_u16(code as u16).ok())
        .ok_or_else(unavailable)?;
    if !status.is_success() {
        return Err(Error(status, "BACKEND_TARGET_MODEL_HUB_REJECTED"));
    }
    Ok(value["data"].clone())
}

pub(super) async fn read(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, transfer_id)): Path<(String, String)>,
) -> Api<Json<Value>> {
    backend_deployments::exchange(&app, &headers, &id, wire::Operation::ReadTransfer { transfer_id }, &[]).await
}

pub(super) async fn write(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, transfer_id, file_id)): Path<(String, String, String)>,
    Query(Offset { offset }): Query<Offset>,
    bytes: Bytes,
) -> Api<Json<Value>> {
    if headers.get(axum::http::header::CONTENT_TYPE).and_then(|value| value.to_str().ok()) != Some("application/octet-stream") {
        return Err(Error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "BACKEND_TRANSFER_CONTENT_TYPE"));
    }
    backend_deployments::exchange(
        &app, &headers, &id, wire::Operation::WriteChunk { transfer_id, file_id, offset }, &bytes,
    ).await
}

pub(super) async fn complete(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, transfer_id)): Path<(String, String)>,
) -> Api<Json<Value>> {
    backend_deployments::exchange(&app, &headers, &id, wire::Operation::CompleteTransfer { transfer_id }, &[]).await
}
