use super::*;
use codec::{BLOCK, Stream};
use std::{collections::BTreeSet, path::Path as FsPath, time::Duration};
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = fs::remove_file(&self.0);
        }
    }
}
fn store() -> Store {
    Store {
        root: std::env::var("MODELS_BASE_DIR")
            .unwrap_or_else(|_| "/data".into())
            .into(),
    }
}
fn plan(id: &str, source: &str) -> Result<weights::Plan> {
    weights::main_plan(&weights::ModelRef {
        source: source.into(),
        model_id: id.into(),
    })
}
fn send(w: &mut Stream<&File>, mut r: impl Read, j: &Job, n: &mut u64, total: u64) -> Result<()> {
    let mut buf = vec![0; BLOCK];
    loop {
        let size = r.read(&mut buf)?;
        if size == 0 {
            break;
        }
        w.send(&buf[..size])?;
        *n += size as u64;
        j.progress(*n, total)
    }
    Ok(())
}
struct Count<'a, T>(T, &'a Job, u64, u64);
impl<T: Read> Read for Count<'_, T> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(b)?;
        self.2 += n as u64;
        self.1.progress(self.2, self.3);
        Ok(n)
    }
}
fn export(out: &File, id: &str, j: &Job) -> Result<()> {
    j.begin(id);
    let model = store().model(id)?;
    let p = plan(id, model["source"].as_str().context("source")?)?;
    let mut writer = tar::Builder::new(out);
    let total = p.sizes().iter().sum();
    let mut n = 0;
    for (i, f) in p.manifest.files.iter().enumerate() {
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(f.size);
        hdr.set_mode(0o644);
        hdr.set_cksum();
        writer.append_data(&mut hdr, &f.path, Count(p.chunks(i, 0)?, j, n, total))?;
        n += f.size;
    }
    writer.finish()?;
    j.done();
    Ok(())
}
fn registry() -> String {
    format!(
        "127.0.0.1:{}",
        std::env::var("VOS_IMAGE_HUB_REGISTRY_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(36113)
    )
}
fn valid(s: &str) -> bool {
    if let Some((repo, hash)) = s.split_once("@sha256:") {
        return !repo.contains('@')
            && valid(repo)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit());
    }
    !s.is_empty()
        && s.len() < 512
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/".contains(&b))
        && !s.starts_with(['-', '/'])
        && !s.contains("..")
        && !s.contains("//")
}
async fn pages(client: &reqwest::Client, url: &str, key: &str) -> Result<Vec<String>> {
    let mut all = Vec::new();
    loop {
        let mut request = client.get(url).query(&[("n", "100")]);
        if let Some(last) = all.last() {
            request = request.query(&[("last", last)])
        }
        let response = request.send().await?.error_for_status()?;
        let more = response.headers().contains_key("link");
        let body = response.json::<Value>().await?;
        if body[key].is_null() && key == "tags" {
            break;
        }
        let page = body[key].as_array().context("invalid registry inventory")?;
        if page.is_empty() {
            break;
        }
        let prior = all.last().cloned();
        for item in page {
            all.push(item.as_str().context("invalid name")?.to_owned());
        }
        ensure!(prior.as_ref() != all.last(), "registry pagination stalled");
        if !more && page.len() < 100 {
            break;
        }
    }
    Ok(all)
}
async fn images(db: &PgPool) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for (table, col) in [
        // The full catalog is in the database snapshot. Only materialize deployed or cached images.
        ("modelinfer_deployment_containers", "image"),
        ("vrs_backend_deployments", "image"),
    ] {
        if sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
            .bind(table)
            .fetch_one(db)
            .await?
        {
            for image in sqlx::query_scalar::<_, String>(&format!(
                "select distinct {col} from {table} where {col} is not null and {col}<>''"
            ))
            .fetch_all(db)
            .await?
            {
                names.insert(
                    image
                        .strip_prefix(&format!("{}/", registry()))
                        .unwrap_or(&image)
                        .to_owned(),
                );
            }
        }
    }
    let url = format!("http://{}/v2", registry());
    let client = reqwest::Client::new();
    for repo in pages(&client, &format!("{url}/_catalog"), "repositories").await? {
        ensure!(valid(&repo), "repo");
        for tag in pages(&client, &format!("{url}/{repo}/tags/list"), "tags").await? {
            names.insert(format!("{repo}:{tag}"));
        }
    }
    Ok(names)
}
fn copy_image(name: &str, path: &FsPath, mode: &str, j: &Job) -> Result<()> {
    ensure!(valid(name), "invalid image");
    let target = if mode != "save" {
        name.split_once("@sha256:")
            .map(|(repo, sha)| format!("{repo}:sha256-{sha}"))
            .unwrap_or_else(|| name.to_owned())
    } else {
        name.to_owned()
    };
    let local = format!("docker://{}/{target}", registry());
    let archive = format!("docker-archive:{}", path.display());
    let mut cmd = std::process::Command::new("skopeo");
    cmd.arg("copy");
    if mode == "save" {
        cmd.args(["--src-tls-verify=false", &local, &archive]);
    } else {
        cmd.arg("--dest-tls-verify=false");
        match mode {
            "host" => {
                cmd.arg("--src-daemon-host=unix:///proc/1/root/run/docker.sock")
                    .arg(format!("docker-daemon:{name}"));
            }
            "online" => {
                cmd.arg(format!("docker://{name}"));
            }
            "archive" => {
                cmd.arg(archive);
            }
            _ => anyhow::bail!("mode"),
        }
        cmd.arg(local);
    }
    use std::process::Stdio;
    let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), Failure("IMAGE_COPY"));
            break;
        }
        let stats = fs::read_to_string(format!("/proc/{}/io", child.id())).unwrap_or_default();
        let bytes = stats
            .lines()
            .find_map(|s| s.strip_prefix("wchar: ")?.parse().ok())
            .unwrap_or(0);
        j.progress(bytes, 0);
        std::thread::sleep(Duration::from_millis(350));
    }
    Ok(())
}
async fn backup(db: &PgPool, o: &Options, out: &File, work: &FsPath, j: &Job) -> Result<()> {
    let mut w = Stream::writer(out, &o.password)?;
    let snapshot = config::collect(db, o, j).await?;
    j.begin("configuration");
    w.json(&json!({"config":snapshot}))?;
    j.done();
    for (id, m) in store().entries("models")?.as_object().context("models")? {
        j.begin(id);
        let source = m["source"].as_str().context("source")?;
        let mut meta = json!({"model":id,"source":source,"revision":m["revision"],"files":m["files"],"name":m["name"]});
        if o.weights == "bundle" && m["status"] == "ready" {
            let p = plan(id, source)?;
            meta["manifest"] = json!(p.manifest);
            w.json(&meta)?;
            let total = p.sizes().iter().sum();
            let mut n = 0;
            for i in 0..p.sizes().len() {
                send(&mut w, p.chunks(i, 0)?, j, &mut n, total)?
            }
            ensure!(n == total, "short read");
        } else {
            w.json(&meta)?
        }
        j.done();
    }
    j.begin("image inventory");
    let refs = images(db).await?;
    j.done();
    for name in refs {
        j.begin(&name);
        let path = work.join("image.tar");
        if o.images == "bundle" {
            if copy_image(&name, &path, "save", j).is_err() {
                let _ = fs::remove_file(&path);
                ensure!(valid(&name), "image name");
                let status = std::process::Command::new("skopeo")
                    .args([
                        "copy",
                        "--src-daemon-host=unix:///proc/1/root/run/docker.sock",
                        &format!("docker-daemon:{name}"),
                        &format!("docker-archive:{}", path.display()),
                    ])
                    .output()?;
                ensure!(status.status.success(), Failure("IMAGE_MISSING"));
            }
            let size = path.metadata()?.len();
            w.json(&json!({"image":name,"size":size}))?;
            send(&mut w, input(&path)?, j, &mut 0, size)?;
            fs::remove_file(path)?;
        } else {
            w.json(&json!({"image":name}))?
        }
        j.done();
    }
    w.send(&[])?;
    Ok(())
}
async fn idle(db: &PgPool) -> Result<()> {
    let busy=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM vrs_permits WHERE state<>'released') OR EXISTS(SELECT 1 FROM vrs_reservations WHERE state<>'released') OR EXISTS(SELECT 1 FROM vrs_tasks WHERE status IN ('assigned','running','cancelling'))").fetch_one(db).await?;
    ensure!(!busy, Failure("BUSY"));
    if sqlx::query_scalar::<_, bool>("SELECT to_regclass('modelinfer_deployments') IS NOT NULL")
        .fetch_one(db)
        .await?
    {
        ensure!(!sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM modelinfer_deployments WHERE state IN ('running','starting','stopping'))").fetch_one(db).await?,Failure("BUSY"));
    }
    Ok(())
}
async fn restore(db: &PgPool, o: &Options, work: &FsPath, j: &Job) -> Result<()> {
    j.begin("verify");
    idle(db).await?;
    let mut r = Stream::reader(input(&locate(&o.folder, &o.file)?)?, &o.password)?;
    let header = r
        .metadata()
        .context(Failure("PASSWORD_OR_DAMAGE"))?
        .context("header")?;
    ensure!(header["config"]["tables"].is_object(), "config");
    j.done();
    let mut queue = vec![];
    while let Some(meta) = r.metadata()? {
        let model = meta["model"].as_str();
        let name = model.or_else(|| meta["image"].as_str()).context("record")?;
        j.begin(&format!("verify · {name}"));
        let mode = if model.is_some() {
            &o.weights
        } else {
            &o.images
        };
        let mut files = vec![];
        let sizes = if meta["manifest"].is_object() {
            let m: weights::Manifest = serde_json::from_value(meta["manifest"].clone())?;
            m.validate()?;
            ensure!(meta["manifest"]["model_id"] == name, "model mismatch");
            m.files.iter().map(|f| f.size).collect::<Vec<_>>()
        } else {
            meta["size"].as_u64().into_iter().collect()
        };
        let total = sizes
            .iter()
            .try_fold(0u64, |a, b| a.checked_add(*b))
            .context("size")?;
        let mut n = 0;
        for mut size in sizes {
            let path = work.join(Uuid::new_v4().to_string());
            let mut file = if mode == "archive" {
                files.push(path.clone());
                Some(private(&path)?)
            } else {
                None
            };
            while size > 0 {
                let b = r.next()?;
                let len = b.len() as u64;
                ensure!(len > 0 && len <= size, "bad size");
                if let Some(f) = &mut file {
                    f.write_all(&b)?
                }
                size -= len;
                n += len;
                j.progress(n, total)
            }
        }
        j.done();
        queue.push((meta, files));
    }
    idle(db).await?;
    for (meta, files) in queue {
        if let Some(id) = meta["model"].as_str() {
            if o.weights == "skip" {
                continue;
            }
            j.begin(id);
            if files.is_empty() {
                let t = crate::modelhub::recover_download(
                    json!({"source":meta["source"],"model_id":id,"force":true,"files":meta["files"],"name":meta["name"]}),
                )
                .await?;
                loop {
                    let task = store().task(t["task_id"].as_str().context("task")?)?;
                    j.progress(
                        task["bytes_received"].as_u64().unwrap_or(0),
                        task["bytes_total"].as_u64().unwrap_or(0),
                    );
                    match task["phase"].as_str() {
                        Some("READY") => break,
                        Some("FAILED" | "CANCELLED" | "CANCELED") => {
                            return Err(Failure("DOWNLOAD_FAILED").into());
                        }
                        _ => tokio::time::sleep(Duration::from_secs(1)).await,
                    }
                }
            } else {
                weights::restore_snapshot(serde_json::from_value(meta["manifest"].clone())?, files)
                    .await?
            }
        } else {
            if o.images == "skip" {
                continue;
            }
            let name = meta["image"].as_str().context("image")?;
            j.begin(name);
            let mode = if files.is_empty() && o.images == "archive" {
                "online"
            } else {
                &o.images
            };
            copy_image(name, files.first().map_or(work, PathBuf::as_path), mode, j)?;
        }
        j.done();
    }
    idle(db).await?;
    config::apply(db, &header["config"], j).await
}
pub(super) async fn run(db: &PgPool, o: &Options, id: &str, j: &Job) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let work = Cleanup(directory("", true)?.join(id));
    fs::DirBuilder::new().mode(0o700).create(&work.0)?;
    j.done();
    if o.action == "restore" {
        return restore(db, o, &work.0, j).await;
    }
    let dir = directory(&o.folder, true)?;
    let tmp = Cleanup(dir.join(format!(".{id}.tmp")));
    let out = private(&tmp.0)?;
    let ext = if o.action == "export" {
        export(&out, &o.model, j)?;
        "tar"
    } else {
        backup(db, o, &out, &work.0, j).await?;
        "vsb"
    };
    if !o.folder.is_empty() {
        use std::os::unix::fs::PermissionsExt;
        out.set_permissions(fs::Permissions::from_mode(0o644))?;
    }
    out.sync_all()?;
    let name = format!("{id}.{ext}");
    fs::rename(&tmp.0, dir.join(&name))?;
    j.set("file", json!(name));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "run only inside an empty disposable container with temporary PostgreSQL"]
    async fn isolated_restore() -> Result<()> {
        ensure!(
            FsPath::new("/isolated-backup-test").exists()
                && !FsPath::new("/config/controller.json").exists(),
            "requires clean sandbox"
        );
        let db = PgPool::connect(&std::env::var("BACKUP_TEST_DB")?).await?;
        sqlx::raw_sql("CREATE TABLE vrs_nodes(id text primary key, definition jsonb);INSERT INTO vrs_nodes values ('test','{}');CREATE TABLE vrs_permits(state text);CREATE TABLE vrs_reservations(state text);CREATE TABLE vrs_tasks(status text);CREATE TABLE modelinfer_nodes(id text primary key, ssh_key text);INSERT INTO modelinfer_nodes VALUES ('node','sample');").execute(&db).await?;
        let server = tokio::net::TcpListener::bind("127.0.0.1:36113").await?;
        tokio::spawn(async move {
            axum::serve(
                server,
                axum::Router::new().route(
                    "/v2/_catalog",
                    axum::routing::get(|| async { Json(json!({"repositories":[]})) }),
                ),
            )
            .await
            .unwrap()
        });
        let _hub = crate::modelhub::start("127.0.0.1:0".into()).await?;
        fs::create_dir_all("/gateway-data")?;
        fs::write(
            "/gateway-data/state.json",
            br#"{"upstreams":[{"id":"fixture","api_key":"sample","source":"api"}]}"#,
        )?;
        let keys = json!({"keys":[{"id":"test","owner":"user","name":"fixture","prefix":"vs-key","created_at":"2026-01-01T00:00:00Z","hash":"a".repeat(64),"models":["example"]}]});
        let mut key = private(FsPath::new("/gateway-data/api-keys.json"))?;
        key.write_all(&serde_json::to_vec(&keys)?)?;
        let model = "hf://tiny/test";
        let root = store().model_root("hf", model)?;
        fs::create_dir_all(root.join("current"))?;
        fs::write(root.join("current/sample.bin"), vec![7; BLOCK + 7])?;
        store().put_model(json!({"model_id":model,"path":root,"source":"hf","status":"ready"}))?;
        let mut o: Options = serde_json::from_value(
            json!({"action":"backup","password":"sample passphrase","weights":"bundle","images":"reference"}),
        )?;
        let j = Job(Arc::new(Mutex::new(json!({"items":[]}))));
        j.begin("storage");
        run(&db, &o, "fixture", &j).await?;
        sqlx::raw_sql("DELETE FROM vrs_nodes;DELETE FROM modelinfer_nodes;")
            .execute(&db)
            .await?;
        fs::remove_file("/gateway-data/api-keys.json")?;
        fs::remove_dir_all(&root)?;
        o.action = "restore".into();
        o.weights = "archive".into();
        o.images = "skip".into();
        o.file = "fixture.vsb".into();
        j.begin("storage");
        run(&db, &o, "restore", &j).await?;
        assert_eq!(
            fs::read(root.join("current/sample.bin"))?,
            vec![7; BLOCK + 7]
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read("/gateway-data/api-keys.json")?)?,
            keys
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("select ssh_key from modelinfer_nodes")
                .fetch_one(&db)
                .await?,
            "sample"
        );
        let tar = File::create("/config/export.tar")?;
        export(&tar, model, &j)?;
        tar.sync_all()?;
        assert_eq!(
            tar::Archive::new(input(FsPath::new("/config/export.tar"))?)
                .entries()?
                .count(),
            1
        );
        Ok(())
    }
}
