//! Black-box model management acceptance using only small loopback fixtures.
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{OriginalUri, Query, State},
    http::{HeaderMap, Method, Request, Response, StatusCode},
    response::IntoResponse,
    routing::any,
};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    io::{Cursor, Write},
    net::{SocketAddr, TcpListener},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{process::Command, time::sleep};
use uuid::Uuid;

struct Source {
    files: BTreeMap<&'static str, Bytes>,
    running: Mutex<BTreeSet<String>>,
    ranges: Mutex<Vec<(String, Option<String>)>>,
    revision: AtomicU64,
    fail: AtomicBool,
    slow: AtomicBool,
}

impl Source {
    fn new() -> Self {
        Self {
            files: BTreeMap::from([
                (
                    "config.json",
                    Bytes::from_static(br#"{"architecture":"fixture"}"#),
                ),
                ("weights/Q4.gguf", Bytes::from(b"Q4weight".repeat(100))),
                ("weights/Q8.gguf", Bytes::from(b"Q8weight".repeat(150))),
                (
                    "weights/slow.gguf",
                    Bytes::from(b"slow-weights".repeat(65536)),
                ),
            ]),
            running: Mutex::new(BTreeSet::new()),
            ranges: Mutex::new(Vec::new()),
            revision: AtomicU64::new(1000),
            fail: AtomicBool::new(false),
            slow: AtomicBool::new(false),
        }
    }

    fn siblings(&self, ms: bool) -> Vec<Value> {
        self.files.iter().map(|(path,data)| {
            let hash = format!("{:x}",Sha256::digest(data));
            if ms { json!({"Path":path,"Size":data.len(),"Sha256":hash,"Type":"blob"}) }
            else { json!({"rfilename":path,"size":data.len(),"lfs":{"size":data.len(),"sha256":hash}}) }
        }).collect()
    }

    fn range(&self, file: &str, header: Option<&str>) -> Response<Body> {
        let Some(data) = self.files.get(file) else {
            return (StatusCode::NOT_FOUND, Json(json!({}))).into_response();
        };
        let offset: usize = header
            .and_then(|value| value.strip_prefix("bytes="))
            .and_then(|value| value.split_once('-'))
            .and_then(|(start, _)| start.parse().ok())
            .unwrap_or(0);
        if offset >= data.len() {
            return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        }
        let slow = file.contains("slow") && self.slow.load(Relaxed);
        let mut response = Response::builder()
            .status(if offset == 0 { 200 } else { 206 })
            .header("content-length", data.len() - offset);
        if offset > 0 {
            response = response.header(
                "content-range",
                format!("bytes {offset}-{}/{}", data.len() - 1, data.len()),
            );
        }
        let data = data.slice(offset..);
        response
            .body(if slow {
                Body::from_stream(futures_util::stream::unfold(
                    data,
                    |mut remaining| async move {
                        if remaining.is_empty() {
                            return None;
                        }
                        sleep(Duration::from_millis(30)).await;
                        let chunk = remaining.split_to(remaining.len().min(4096));
                        Some((Ok::<_, std::convert::Infallible>(chunk), remaining))
                    },
                ))
            } else {
                Body::from(data)
            })
            .unwrap()
    }
}

async fn fixture(
    State(source): State<Arc<Source>>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    request: Request<Body>,
) -> Response<Body> {
    let path = uri.path();
    let range = headers.get("range").and_then(|value| value.to_str().ok());
    source
        .ranges
        .lock()
        .unwrap()
        .push((path.to_owned(), range.map(str::to_owned)));
    let revision = source.revision.load(Relaxed);
    let payload = match request.method() {
        &Method::GET if path.ends_with("/revisions") => {
            json!({"Data":{"RevisionMap":{"Branches":[{"Revision":"master","CreatedAt":revision}]}}})
        }
        &Method::GET if path.starts_with("/api/models/") => {
            json!({"sha":format!("fixture-{revision}"),"siblings":source.siblings(false)})
        }
        &Method::GET if path.ends_with("/repo/files") => {
            json!({"Data":{"Files":source.siblings(true)}})
        }
        &Method::GET if path.ends_with("/repo") || path.contains("/resolve/") => {
            if source.fail.load(Relaxed) {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error":"fixture failure"})),
                )
                    .into_response();
            }
            let file = if path.ends_with("/repo") {
                query.get("FilePath").map(String::as_str)
            } else {
                path.split_once("/resolve/")
                    .and_then(|(_, path)| path.split_once('/'))
                    .map(|(_, file)| file)
            }
            .unwrap_or_default();
            return source.range(file, range);
        }
        &Method::GET if path.ends_with("/api/version") => json!({"version":"fixture-ollama"}),
        &Method::GET if path.ends_with("/api/tags") => json!({"models":[
            {"name":"qwen:latest","size":4096,"digest":"sha256:fixture","capabilities":["completion"]},
            {"name":"embed:latest","capabilities":["embedding"]},{"name":"rank:latest","capabilities":["rerank"]}
        ]}),
        &Method::GET if path.ends_with("/api/ps") => {
            let models: Vec<_> = source
                .running
                .lock()
                .unwrap()
                .iter()
                .map(|name| {
                    json!({
                        "name":name,"size_vram":2048,"context_length":8192
                    })
                })
                .collect();
            json!({"models":models})
        }
        &Method::GET if path.ends_with("/v1/models") => {
            json!({"data":[{"id":"qwen:latest"},{"id":"embed:latest"},{"id":"rank:latest"}]})
        }
        &Method::GET if path.ends_with("/metrics") => json!({"active_slots":1,"total_slots":8,
            "model_metrics":{"qwen:latest":{"active_slots":1,"phase":"decode","tokens_per_second":12.5}}}),
        &Method::POST if path.ends_with("/api/pull") => {
            return ([( "content-type","application/x-ndjson")],
                "{\"status\":\"pulling\",\"digest\":\"fixture\",\"completed\":10,\"total\":10}\n{\"status\":\"success\"}\n").into_response();
        }
        &Method::POST
            if ["/api/generate", "/api/embed", "/v1/rerank"]
                .iter()
                .any(|suffix| path.ends_with(suffix)) =>
        {
            let bytes = axum::body::to_bytes(request.into_body(), 64 * 1024)
                .await
                .unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let name = value["model"].as_str().unwrap();
            let mut models = source.running.lock().unwrap();
            if value["keep_alive"] == 0 {
                models.remove(name);
            } else {
                models.insert(name.to_owned());
            }
            json!({"done":true})
        }
        &Method::DELETE => json!({"deleted":true}),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(payload).into_response()
}

struct Run {
    root: PathBuf,
    container: Option<String>,
}

impl Run {
    fn create() -> Self {
        let base = env::var_os("SCHEDULER_TEST_BUILD_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").expect("HOME or SCHEDULER_TEST_BUILD_ROOT"))
                    .join("dev/build/V-Scheduler")
            });
        let root = base.join(format!("model-hub-lab-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            root,
            container: None,
        }
    }

    fn write(&self, path: &str, value: impl AsRef<[u8]>) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }

    fn start(&mut self, address: SocketAddr, upstream: &str) -> tokio::process::Child {
        let mut settings = BTreeMap::from([
            (
                "MODELS_BASE_DIR".to_owned(),
                self.root.display().to_string(),
            ),
            ("TMPDIR".into(), self.root.display().to_string()),
            ("MODELSCOPE_ENDPOINT".into(), upstream.to_owned()),
            ("HF_MIRROR_ENABLED".into(), "true".into()),
            ("HF_ENDPOINT".into(), upstream.to_owned()),
            ("VOS_APP_VERSION".into(), "acceptance-fixture".into()),
            ("MODEL_HUB_PROFILE".into(), "amd".into()),
            (
                "V_SCHEDULER_IMAGE".into(),
                "fixture/scheduler:amd_fixture".into(),
            ),
            (
                "V_ROUTER_BACKEND_IMAGE".into(),
                "fixture/router:amd_fixture".into(),
            ),
            (
                "OLLAMA_SERVER_IMAGE".into(),
                "fixture/ollama:amd_fixture".into(),
            ),
        ]);
        for role in ["QA", "EMBEDDING", "RERANK"] {
            for kind in ["API", "GATEWAY"] {
                settings.insert(format!("OLLAMA_{role}_{kind}_URL"), upstream.to_owned());
            }
        }
        let mut command = if let Ok(image) = env::var("SCHEDULER_TEST_MODEL_HUB_IMAGE") {
            let container = format!(
                "vs-model-hub-{}",
                &Uuid::new_v4().simple().to_string()[..12]
            );
            let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
                libc::getegid()
            });
            let mount = format!("{0}:{0}", self.root.display());
            let mut command = Command::new("docker");
            command.args([
                "run",
                "--rm",
                "--pull",
                "never",
                "--network",
                "host",
                "--name",
                &container,
                "--user",
                &user,
                "--volume",
                &mount,
            ]);
            for (key, value) in settings {
                command.args(["--env", &format!("{key}={value}")]);
            }
            command.arg(image);
            self.container = Some(container);
            command
        } else {
            let binary = env::var_os("SCHEDULER_TEST_BINARY")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
            let mut command = Command::new(binary);
            command
                .env_clear()
                .env("PATH", env::var_os("PATH").unwrap_or_default())
                .envs(settings);
            command
        };
        let log = fs::File::create(self.root.join("runtime.log")).unwrap();
        command
            .args(["model-hub", "--listen", &address.to_string()])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .expect("run model management fixture")
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(container) = &self.container {
            let _ = std::process::Command::new("docker")
                .args(["rm", "-f", container])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Management {
    client: Client,
    base: String,
}

impl Management {
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        expected: u16,
    ) -> Value {
        let mut request = self.client.request(method, format!("{}{path}", self.base));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        assert_eq!(
            response.status().as_u16(),
            expected,
            "unexpected model management status at {path}"
        );
        response.json().await.unwrap()
    }

    async fn get(&self, path: &str) -> Value {
        self.request(reqwest::Method::GET, path, None, 200).await
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        self.request(reqwest::Method::POST, path, Some(body), 200)
            .await
    }

    async fn pull(&self, source: &str, repo: &str, options: Value) -> String {
        let mut body = json!({"source":source,"model_id":format!("{source}://{repo}")});
        body.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        self.post("/api/v1/models/pull", body).await["task_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn task(&self, id: &str, phase: &str) {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let state = self.get(&format!("/api/v1/tasks/detail/{id}")).await;
                if matches!(state["phase"].as_str(), Some("READY" | "FAILED")) {
                    assert_eq!(state["phase"], phase);
                    return;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("model management task timed out");
    }

    async fn retry(&self, id: &str) {
        let next = self
            .post(&format!("/api/v1/tasks/{id}/retry"), json!({}))
            .await;
        self.task(next["task_id"].as_str().unwrap(), "READY").await;
    }

    async fn import(&self, source: &str, id: &str, filename: &str, media: &str, archive: Vec<u8>) {
        let boundary = format!("archive-{}", Uuid::new_v4().simple());
        let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"source\"\r\n\r\n{source}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"model_id\"\r\n\r\n{id}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"archive\"; filename=\"{filename}\"\r\nContent-Type: {media}\r\n\r\n").into_bytes();
        body.extend(archive);
        body.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
        let response = self
            .client
            .post(format!("{}/api/v1/models/import-archive", self.base))
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "archive import failed");
        assert_eq!(response.json::<Value>().await.unwrap()["status"], "ready");
    }
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, content) in files {
        archive
            .start_file(
                path.to_owned(),
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        archive.write_all(content).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn tar() -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(2);
    header.set_mode(0o644);
    archive
        .append_data(&mut header, "wrapper/config.json", &b"{}"[..])
        .unwrap();
    archive.into_inner().unwrap()
}

async fn external_compression(tool: &str, data: &[u8]) -> Vec<u8> {
    use tokio::io::AsyncWriteExt;
    let mut process = Command::new(tool)
        .arg("-c")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    input.write_all(data).await.unwrap();
    drop(input);
    let output = process.wait_with_output().await.unwrap();
    assert!(
        output.status.success(),
        "archive compression fixture failed"
    );
    output.stdout
}

fn seed_legacy(run: &Run) -> PathBuf {
    let legacy = "export/hf/legacy/model/snapshots/old/weights.gguf";
    run.write(legacy, b"legacy weights");
    symlink(
        "snapshots/old",
        run.root.join("export/hf/legacy/model/current"),
    )
    .unwrap();
    run.write(
        "registry/models.json",
        json!({"hf://legacy/model":{
            "model_id":"hf://legacy/model","name":"Legacy","source":"hf","status":"ready","size":14,
            "path":run.root.join("export/hf/legacy/model"),"version":"old","files":["weights.gguf"],
            "created_at":"2026-01-01T00:00:00Z","sha256":null,"legacy_field":"keep"
        }})
        .to_string(),
    );
    run.write(
        "registry/aliases.json",
        json!({"legacy":"hf://legacy/model"}).to_string(),
    );
    run.write(
        "registry/containers.json",
        json!({"legacy-container":{"container_id":"legacy-container",
        "model_id":"hf://legacy/model","ref_count":1,"mounted_at":"2026-01-01T00:00:00Z"}})
        .to_string(),
    );
    run.write("shared/tasks/legacy-task.json",json!({"task_id":"legacy-task","model_id":"hf://legacy/model",
        "phase":"READY","progress":1,"speed":null,"eta":null,"error_msg":null,"files":["weights.gguf"],"append":false}).to_string());
    run.root.join(legacy)
}

async fn startup(management: &Management, process: &mut tokio::process::Child) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if management
                .client
                .get(format!("{}/health", management.base))
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                return;
            }
            assert!(
                process.try_wait().unwrap().is_none(),
                "model management process exited"
            );
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("model management health check timed out");
}

#[tokio::test]
#[ignore = "uses the candidate process and the bzip2/xz executables on a Linux build host"]
async fn model_hub_acceptance() {
    let mut run = Run::create();
    let legacy = seed_legacy(&run);
    let legacy_inode = fs::metadata(&legacy).unwrap().ino();
    let source = Arc::new(Source::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .fallback(any(fixture))
        .with_state(source.clone());
    let peer = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let management = Management {
        client: Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap(),
        base: format!("http://{address}"),
    };
    let mut process = run.start(address, &upstream);
    startup(&management, &mut process).await;

    assert_eq!(management.get("/api/v1/models").await[0]["name"], "Legacy");
    assert_eq!(
        management.get("/api/v1/aliases").await[0]["alias"],
        "legacy"
    );
    assert_eq!(
        management.get("/api/v1/containers").await[0]["ref_count"],
        1
    );
    assert_eq!(
        management.get("/api/v1/tasks").await[0]["task_id"],
        "legacy-task"
    );
    assert_eq!(fs::metadata(&legacy).unwrap().ino(), legacy_inode);
    management
        .request(
            reqwest::Method::DELETE,
            "/api/v1/models?model_id=legacy",
            None,
            409,
        )
        .await;
    const REPOSITORY: &str = "/api/v1/models/repository-files?source=ms&model_id=org/repo";
    const LOCAL: &str = "/api/v1/models/files?model_id=ms%3A%2F%2Forg%2Frepo";
    const UPDATE: &str = "/api/v1/models/check-update?model_id=ms%3A%2F%2Forg%2Frepo";
    assert_eq!(
        management.get(REPOSITORY).await["files"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert!(
        !source
            .ranges
            .lock()
            .unwrap()
            .iter()
            .any(|(path, _)| path.ends_with("/repo"))
    );
    let first = management
        .pull(
            "ms",
            "org/repo",
            json!({"files":["config.json","weights/Q4.gguf"]}),
        )
        .await;
    management.task(&first, "READY").await;
    let local = management.get(LOCAL).await;
    let files: BTreeSet<_> = local["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, BTreeSet::from(["config.json", "weights/Q4.gguf"]));
    assert_eq!(
        management.get(REPOSITORY).await["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|file| file["downloaded"] == true)
            .count(),
        2
    );
    let current = run.root.join("export/ms/org/repo/current");
    let inode = fs::metadata(current.join("weights/Q4.gguf")).unwrap().ino();
    let append = management
        .pull(
            "ms",
            "org/repo",
            json!({"files":["weights/Q8.gguf"],"append":true}),
        )
        .await;
    management.task(&append, "READY").await;
    assert_eq!(
        fs::metadata(current.join("weights/Q4.gguf")).unwrap().ino(),
        inode
    );
    assert_eq!(
        fs::read(current.join("weights/Q8.gguf")).unwrap(),
        source.files["weights/Q8.gguf"]
    );
    assert_eq!(
        management.post(UPDATE, json!({})).await["has_update"],
        false
    );
    source.revision.fetch_add(1, Relaxed);
    assert_eq!(management.post(UPDATE, json!({})).await["has_update"], true);

    let old = fs::read_link(&current).unwrap();
    source.fail.store(true, Relaxed);
    let failure = management
        .pull(
            "ms",
            "org/repo",
            json!({"files":["weights/Q4.gguf"],"force":true}),
        )
        .await;
    management.task(&failure, "FAILED").await;
    assert_eq!(fs::read_link(&current).unwrap(), old);
    let models = management.get("/api/v1/models").await;
    assert_eq!(
        models
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["model_id"] == "ms://org/repo")
            .unwrap()["status"],
        "ready"
    );
    source.fail.store(false, Relaxed);
    management.retry(&failure).await;
    for path in [
        "../escape",
        "/etc/passwd",
        "weights/*.gguf",
        "weights\\escape",
    ] {
        management
            .request(
                reqwest::Method::POST,
                "/api/v1/models/pull",
                Some(json!({"source":"ms","model_id":"org/bad","files":[path]})),
                400,
            )
            .await;
    }
    assert!(!run.root.join("escape").exists());
    let hf = management
        .pull(
            "hf",
            "org/hf",
            json!({"files":["config.json","weights/Q4.gguf"]}),
        )
        .await;
    management.task(&hf, "READY").await;
    assert_eq!(
        fs::read(run.root.join("export/hf/org/hf/current/weights/Q4.gguf")).unwrap(),
        source.files["weights/Q4.gguf"]
    );
    let append = management
        .pull(
            "ms",
            "org/append-new",
            json!({"files":["config.json"],"append":true}),
        )
        .await;
    management.task(&append, "READY").await;
    source.slow.store(true, Relaxed);
    let slow = management
        .pull("ms", "org/slow", json!({"files":["weights/slow.gguf"]}))
        .await;
    let partial = run
        .root
        .join("shared/tmp")
        .join(&slow)
        .join("weights/slow.gguf.incomplete");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !fs::metadata(&partial).is_ok_and(|file| file.len() > 0) {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("slow fixture did not write a partial download");
    management
        .post(&format!("/api/v1/tasks/{slow}/cancel"), json!({}))
        .await;
    management.task(&slow, "FAILED").await;
    source.slow.store(false, Relaxed);
    management.retry(&slow).await;
    assert!(
        source
            .ranges
            .lock()
            .unwrap()
            .iter()
            .any(|(_, header)| header.as_deref().is_some_and(|range| range != "bytes=0-"))
    );

    let ollama = management.pull("ollama", "qwen:latest", json!({})).await;
    management.task(&ollama, "READY").await;
    let runtime = management.get("/api/v1/ollama/runtime").await;
    assert_eq!(runtime["runtimes"].as_array().unwrap().len(), 3);
    assert_eq!(
        runtime["runtimes"][0]["models"][0]["tokens_per_second"],
        12.5
    );
    for action in ["start", "stop"] {
        assert_eq!(
            management
                .post(
                    &format!("/api/v1/ollama/runtime/{action}"),
                    json!({
                        "runtime":"qa","model":"qwen:latest","confirm_timeout_seconds":1
                    })
                )
                .await["confirmed"],
            true
        );
    }
    management
        .post(
            "/api/v1/inference-services/register",
            json!({"service_id":"external","name":"External Ollama",
        "kind":"ollama","base_url":upstream,"gateway_url":upstream,"role":"generate"}),
        )
        .await;
    assert!(
        management
            .get("/api/v1/inference-services")
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|service| service["service_id"] == "external")
    );
    assert_eq!(
        management.get("/api/v1/inference-services/external").await["healthy"],
        true
    );

    management
        .import(
            "hf",
            "local/imported",
            "fixture.zip",
            "application/zip",
            zip(&[
                ("wrapper/model.safetensors", b"imported weight"),
                ("wrapper/config.json", b"{}"),
            ]),
        )
        .await;
    assert_eq!(
        fs::read(
            run.root
                .join("export/hf/local/imported/current/model.safetensors")
        )
        .unwrap(),
        b"imported weight"
    );
    let tar = tar();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tar).unwrap();
    for (extension, bytes) in [
        ("tar", tar.clone()),
        ("tar.gz", gzip.finish().unwrap()),
        ("tar.bz2", external_compression("bzip2", &tar).await),
        ("tar.xz", external_compression("xz", &tar).await),
    ] {
        let id = format!("flat-{}", extension.replace('.', "-"));
        management
            .import(
                "hf",
                &id,
                &format!("fixture.{extension}"),
                "application/octet-stream",
                bytes,
            )
            .await;
        assert_eq!(
            fs::read(run.root.join(format!("export/hf/{id}/current/config.json"))).unwrap(),
            b"{}"
        );
    }
    management
        .import(
            "ms",
            "large-upload",
            "large.zip",
            "application/zip",
            zip(&[("model.gguf", &vec![b'x'; 3 * 1024 * 1024])]),
        )
        .await;
    assert_eq!(
        fs::metadata(run.root.join("export/ms/large-upload/current/model.gguf"))
            .unwrap()
            .len(),
        3 * 1024 * 1024
    );

    management
        .post(
            "/api/v1/aliases",
            json!({"alias":"new-model","target_model_id":"hf://local/imported"}),
        )
        .await;
    management
        .post(
            "/api/v1/containers/bind",
            json!({"container_id":"consumer","model_id":"hf://local/imported","ref_count":2}),
        )
        .await;
    management
        .request(
            reqwest::Method::DELETE,
            "/api/v1/models?model_id=new-model",
            None,
            409,
        )
        .await;
    management
        .request(
            reqwest::Method::DELETE,
            "/api/v1/containers/unbind",
            Some(json!({"container_id":"consumer"})),
            200,
        )
        .await;
    management
        .request(
            reqwest::Method::DELETE,
            "/api/v1/models?model_id=new-model",
            None,
            200,
        )
        .await;
    assert!(
        !management
            .get("/api/v1/aliases")
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|alias| alias["alias"] == "new-model")
    );
    let spec = management.get("/openapi.json").await;
    assert!(spec["paths"].get("/api/v1/models/pull").is_some());
    assert!(spec["paths"].get("/api/v1/ollama/chat").is_none());
    let integration = management.get("/api/v1/integration").await;
    assert_eq!(
        integration["endpoints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|endpoint| endpoint["name"] == "Model management")
            .unwrap()["host_port"],
        "36005"
    );
    let installed = management.get("/api/v1/version").await;
    assert_eq!(installed["version"], "acceptance-fixture");
    assert_eq!(installed["profile"], "amd");
    let images = installed["images"].as_array().unwrap();
    assert_eq!(images.len(), 6);
    assert!(
        images.iter().all(|image| image["tag"] == "amd_fixture"
            && !image["image"].as_str().unwrap().contains('/'))
    );
    assert_eq!(fs::metadata(&legacy).unwrap().ino(), legacy_inode);
    assert_eq!(fs::read(&legacy).unwrap(), b"legacy weights");
    process.kill().await.unwrap();
    peer.abort();
    println!("MODEL_HUB_PROTOCOL_ACCEPTANCE_PASSED");
}
