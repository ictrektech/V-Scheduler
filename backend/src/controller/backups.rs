mod codec;
mod config;
mod package;
use super::{Api, App, Error, auth, invalid, ok, require};
use crate::modelhub::{
    node_weights as weights,
    storage::{Store, safe_relative},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};
use tower::ServiceExt;
use uuid::Uuid;
const BASE: &str = "/config/.backups";
fn private(p: &std::path::Path) -> Result<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?)
}
fn yes() -> bool {
    true
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Options {
    action: String,
    password: String,
    folder: String,
    file: String,
    model: String,
    weights: String,
    images: String,
    #[serde(default = "yes")]
    node_credentials: bool,
    #[serde(default = "yes")]
    upstream_credentials: bool,
    confirm: bool,
}
#[derive(Clone, Default)]
struct Job(Arc<Mutex<Value>>);
impl Job {
    fn set(&self, k: &str, v: Value) {
        self.0.lock().unwrap()[k] = v
    }
    fn begin(&self, label: &str) {
        self.0.lock().unwrap()["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":label,"state":"running","done":0,"total":0}))
    }
    fn progress(&self, n: u64, t: u64) {
        if let Some(item) = self.0.lock().unwrap()["items"]
            .as_array_mut()
            .unwrap()
            .last_mut()
        {
            item["done"] = json!(n);
            item["total"] = json!(t)
        }
    }
    fn done(&self) {
        self.0.lock().unwrap()["items"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["state"] = json!("done")
    }
}
static JOBS: LazyLock<Mutex<Vec<Job>>> = LazyLock::new(Default::default);
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
fn volumes() -> Vec<String> {
    fs::read_dir("/proc/1/root/share")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let p = d.path().join("public");
            (d.file_type().ok()?.is_dir() && p.symlink_metadata().ok()?.is_dir())
                .then(|| d.file_name().to_string_lossy().to_string())
        })
        .collect()
}
fn directory(folder: &str, create: bool) -> Result<PathBuf> {
    if folder.is_empty() {
        fs::create_dir_all(BASE)?;
        return Ok(BASE.into());
    }
    let rel = safe_relative(folder)?;
    let mut parts = rel.iter();
    let vol = parts.next().and_then(|s| s.to_str()).context("volume")?;
    ensure!(volumes().iter().any(|s| s == vol), "volume");
    let mut p = PathBuf::from("/proc/1/root/share").join(vol).join("public");
    for sub in parts {
        p.push(sub);
        if create && !p.try_exists()? {
            fs::create_dir(&p)?
        }
        ensure!(p.symlink_metadata()?.is_dir(), "directory")
    }
    Ok(p)
}
fn locate(folder: &str, name: &str) -> Result<PathBuf> {
    ensure!(
        (name.ends_with(".vsb") || name.ends_with(".tar"))
            && !name.contains('/')
            && !name.starts_with('.'),
        "file"
    );
    let p = directory(folder, false)?.join(safe_relative(name)?);
    let m = p.symlink_metadata()?;
    ensure!(m.is_file(), "file");
    Ok(p)
}
fn input(p: &std::path::Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(p)?)
}
pub(super) async fn index(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let folder = q.get("folder").map(String::as_str).unwrap_or("");
    let mut files = vec![];
    if let Ok(dir) = directory(folder, false) {
        for e in fs::read_dir(dir).map_err(|_| invalid())?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if (name.ends_with(".vsb") || name.ends_with(".tar"))
                && !name.starts_with('.')
                && e.file_type().is_ok_and(|m| m.is_file())
            {
                files.push(json!({"name":name,"bytes":e.metadata().map(|m|m.len()).unwrap_or(0)}))
            }
        }
    }
    let jobs = JOBS
        .lock()
        .unwrap()
        .iter()
        .map(|j| j.0.lock().unwrap().clone())
        .collect::<Vec<_>>();
    Ok(ok(json!({"volumes":volumes(),"files":files,"jobs":jobs})))
}
pub(super) async fn start(
    State(a): State<App>,
    h: HeaderMap,
    Json(o): Json<Options>,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let id = Uuid::new_v4().to_string();
    if o.action == "upload" {
        private(
            &directory("", true)
                .map_err(|_| invalid())?
                .join(format!("{id}.part")),
        )
        .map_err(|_| invalid())?;
        return Ok(ok(json!({"id":id})));
    }
    match o.action.as_str() {
        "backup"
            if o.password.chars().count() >= 12
                && matches!(o.weights.as_str(), "reference" | "bundle")
                && matches!(o.images.as_str(), "reference" | "bundle") => {}
        "restore"
            if o.confirm
                && o.file.ends_with(".vsb")
                && o.password.chars().count() >= 12
                && matches!(o.weights.as_str(), "archive" | "online" | "skip")
                && matches!(o.images.as_str(), "archive" | "online" | "host" | "skip") => {}
        "export" if !o.model.is_empty() => {}
        _ => return Err(invalid()),
    }
    let guard = LOCK
        .try_lock()
        .map_err(|_| Error(StatusCode::CONFLICT, "BACKUP_BUSY"))?;
    let job = Job(Arc::new(Mutex::new(
        json!({"id":id,"action":o.action,"state":"running","items":[],"folder":o.folder}),
    )));
    {
        let mut list = JOBS.lock().unwrap();
        list.insert(0, job.clone());
        list.truncate(16)
    }
    let result = ok(json!({"id":id}));
    let rt = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        job.begin("storage");
        let r = rt.block_on(package::run(&a.db, &o, &id, &job));
        if let Err(err) = r {
            let mut v = job.0.lock().unwrap();
            let code = if let Some(io) = err.downcast_ref::<std::io::Error>() {
                format!("{:?}", io.kind())
            } else if err.is::<sqlx::Error>() {
                "DATABASE".into()
            } else {
                err.downcast_ref::<Failure>()
                    .map_or("CHECK_INPUT", |e| e.0)
                    .to_owned()
            };
            v["error"] = json!(code);
            if let Some(item) = v["items"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .filter(|v| v["state"] == "running")
            {
                item["state"] = json!("failed")
            }
            v["state"] = json!("failed");
        } else {
            job.set("state", json!("done"))
        }
    });
    Ok(result)
}
#[derive(Debug)]
struct Failure(&'static str);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}
#[derive(Deserialize)]
pub(super) struct Chunk {
    offset: u64,
    #[serde(default)]
    finish: bool,
}
static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub(super) async fn chunk(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<Chunk>,
    req: Request,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let data = axum::body::to_bytes(req.into_body(), 4 * 1024 * 1024)
        .await
        .map_err(|_| invalid())?;
    let _guard = WRITE.lock().await;
    let p = PathBuf::from(BASE).join(format!("{id}.part"));
    let mut out = tokio::fs::OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&p)
        .await
        .map_err(|_| invalid())?;
    let offset = out.metadata().await.map_err(|_| invalid())?.len();
    if offset != q.offset {
        return Err(Error(StatusCode::CONFLICT, "OFFSET_MISMATCH"));
    }
    use tokio::io::AsyncWriteExt;
    out.write_all(&data)
        .await
        .map_err(|_| Error(StatusCode::INSUFFICIENT_STORAGE, "WRITE_FAILED"))?;
    out.flush().await.map_err(|_| invalid())?;
    let name = format!("{id}.vsb");
    if q.finish {
        out.sync_all().await.map_err(|_| invalid())?;
        tokio::fs::rename(&p, p.with_extension("vsb"))
            .await
            .map_err(|_| invalid())?
    }
    Ok(ok(
        json!({"offset":offset+data.len() as u64,"file":if q.finish{Some(name)}else{None}}),
    ))
}
pub(super) async fn download(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    req: Request,
) -> Api<Response> {
    require(&auth(&a, &h).await?, "admin")?;
    let p = locate(q.get("folder").map_or("", String::as_str), &id).map_err(|_| invalid())?;
    let file = input(&p).map_err(|_| invalid())?;
    let mut res = tower_http::services::ServeFile::new(format!(
        "/proc/self/fd/{}",
        std::os::fd::AsRawFd::as_raw_fd(&file)
    ))
    .oneshot(req)
    .await
    .unwrap()
    .into_response();
    res.headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    res.headers_mut()
        .insert("content-disposition", "attachment".parse().unwrap());
    Ok(res)
}
pub(super) async fn remove(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let _lock = LOCK
        .try_lock()
        .map_err(|_| Error(StatusCode::CONFLICT, "BACKUP_BUSY"))?;
    let _guard = WRITE.lock().await;
    let (stem, ext) = id.rsplit_once('.').ok_or_else(invalid)?;
    if !matches!(ext, "part" | "tar" | "vsb") || Uuid::parse_str(stem).is_err() {
        return Err(invalid());
    }
    fs::remove_file(PathBuf::from(BASE).join(id)).map_err(|_| invalid())?;
    Ok(ok(json!({"deleted":true})))
}
