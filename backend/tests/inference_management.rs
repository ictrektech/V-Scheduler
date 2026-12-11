//! Isolated verification of model residency, native admission and model-management linkage.
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::BTreeSet,
    env,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::task::JoinHandle;

#[path = "inference_management/admission.rs"]
mod admission;
#[path = "inference_management/lifecycle.rs"]
mod lifecycle;
#[path = "inference_management/residency.rs"]
mod residency;
mod support;
use support::{Lab, docker, fixture_secret, mount, wait_status};

const QA: &str = "chat:latest";
const OTHER: &str = "other:latest";
const HUB: &str = "/model-hub/api/v1";
const RESIDENCY: &str = "/api/v1/model-residency";
const QUEUE: &str = "/api/v1/inference-queue";

struct Peer {
    active: u32,
    peak: u32,
    calls: u32,
    loads: u32,
    unloads: u32,
    valid: bool,
    loaded: BTreeSet<String>,
    models: Vec<Value>,
    history: Vec<Value>,
    mutations: Vec<Value>,
}

impl Peer {
    fn new() -> Self {
        Self {
            active: 0,
            peak: 0,
            calls: 0,
            loads: 0,
            unloads: 0,
            valid: true,
            loaded: BTreeSet::new(),
            models: vec![
                json!({"name":QA,"size":1048576}),
                json!({"name":OTHER,"size":1048576}),
            ],
            history: Vec::new(),
            mutations: Vec::new(),
        }
    }
}

type PeerState = Arc<Mutex<Peer>>;

struct Computation(PeerState);
impl Drop for Computation {
    fn drop(&mut self) {
        self.0.lock().unwrap().active -= 1;
    }
}

async fn peer(State(state): State<PeerState>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let permit = request
        .headers()
        .get("x-vscheduler-permit-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let other = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.ends_with("bob"));
    let bytes = axum::body::to_bytes(request.into_body(), 65_536)
        .await
        .unwrap();
    let input: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    let model = input["model"].as_str().unwrap_or_default();
    if path == "/v1/chat/completions" {
        let Some(permit) = permit else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error":"missing Scheduler permit"})),
            )
                .into_response();
        };
        {
            let mut state = state.lock().unwrap();
            state.active += 1;
            state.peak = state.peak.max(state.active);
            state.calls += 1;
            if state.loaded.insert(model.to_owned()) {
                state.loads += 1;
            }
            state
                .history
                .push(json!({"model":model,"permit":permit,"keep_alive":input["keep_alive"]}));
        }
        let active = Computation(state.clone());
        if input["messages"][0]["content"] == "hold" {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        if input["keep_alive"] == 0 {
            state.lock().unwrap().loaded.remove(model);
        }
        drop(active);
        if input["stream"] == true {
            return (
                [("content-type", "text/event-stream")],
                "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\ndata: [DONE]\n\n",
            )
                .into_response();
        }
        return Json(json!({"choices":[{"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}]}))
            .into_response();
    }
    if path == "/api/pull" {
        {
            let mut state = state.lock().unwrap();
            let observed = json!({"kind":"pull","active":state.active,"loaded":state.loaded});
            state.mutations.push(observed);
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if let Some(model) = state
            .lock()
            .unwrap()
            .models
            .iter_mut()
            .find(|entry| entry["name"] == model)
        {
            model["size"] = json!(model["size"].as_u64().unwrap_or_default() + 1_048_576);
        }
        return (
            [("content-type", "application/x-ndjson")],
            "{\"status\":\"success\"}\n",
        )
            .into_response();
    }
    let mut state = state.lock().unwrap();
    let value = match path.as_str() {
        "/metrics" => json!({"active_slots":state.active}),
        "/api/tags" => json!({"models":state.models}),
        "/api/show" => json!({"capabilities":["completion"]}),
        "/api/version" => json!({"version":"fixture"}),
        "/v1/models" => {
            json!({"data":state.models.iter().map(|model|json!({"id":model["name"]})).collect::<Vec<_>>()})
        }
        "/api/ps" => {
            json!({"models":state.loaded.iter().map(|name|json!({"name":name,"size":1_073_741_824,"size_vram":0})).collect::<Vec<_>>()})
        }
        "/stats" => {
            json!({"active":state.active,"peak":state.peak,"calls":state.calls,"loads":state.loads,
            "unloads":state.unloads,"loaded":state.loaded,"history":state.history,"mutations":state.mutations})
        }
        "/proof-mode" => {
            state.valid = input["valid"] == true;
            json!({})
        }
        "/api/delete" => {
            let observed = json!({"kind":"delete","active":state.active,"loaded":state.loaded});
            state.mutations.push(observed);
            state.models.retain(|entry| entry["name"] != model);
            json!({})
        }
        "/api/scheduler/confirm-stopped" => {
            if state.active != 0 {
                return StatusCode::CONFLICT.into_response();
            }
            if state.valid {
                state.unloads += 1;
                state.loaded.remove(model);
            }
            json!({"protocol_version":1,"model":model,"nonce":if state.valid{input["nonce"].clone()}else{json!("stale")},
                "stopped":state.valid,"native_exit_barrier":state.valid})
        }
        "/v1000/user/check" => {
            json!({"code":0,"data":{"id":"fixture-user","role_code":"user","enable":1,"delete":0}})
        }
        "/v1000/oauth2/userinfo" => {
            json!({"sub":if other{"bob"}else{"alice"},"preferred_username":"fixture"})
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(value).into_response()
}

#[tokio::test]
#[ignore = "private Ollama and VOS fixture launched by inference_management_acceptance"]
async fn inference_management_peer() {
    assert_eq!(
        env::var("SCHEDULER_INFERENCE_MANAGEMENT_PEER").as_deref(),
        Ok("1")
    );
    let app = Router::new()
        .fallback(peer)
        .with_state(Arc::new(Mutex::new(Peer::new())));
    let native = tokio::net::TcpListener::bind("0.0.0.0:11434")
        .await
        .unwrap();
    let compatible = tokio::net::TcpListener::bind("0.0.0.0:11535")
        .await
        .unwrap();
    let (native, compatible) = tokio::join!(
        axum::serve(native, app.clone()),
        axum::serve(compatible, app)
    );
    native.unwrap();
    compatible.unwrap();
}

struct Heartbeat(JoinHandle<()>);
impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Scenario {
    lab: Lab,
    controller: String,
    origin: String,
    gateway: String,
    peer: String,
    client: Client,
    db: PgPool,
    admin: String,
    gateway_key: String,
    worker: String,
    batch: String,
    available: Arc<AtomicI64>,
    _heartbeat: Heartbeat,
}

enum Inference<'a> {
    Immediate,
    Wait { id: &'a str, priority: &'a str },
    NoWait { id: &'a str },
}

struct Reply {
    status: u16,
    content: String,
    value: Value,
}

impl Reply {
    fn expect(self, status: u16) -> Self {
        let actual = self.status;
        assert_eq!(
            actual, status,
            "unexpected inference fixture response: {}",
            self.value
        );
        self
    }
}

async fn send(request: reqwest::RequestBuilder) -> Reply {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let content = response.text().await.unwrap();
    let value = serde_json::from_str(&content).unwrap_or(Value::Null);
    Reply {
        status,
        content,
        value,
    }
}

impl Scenario {
    async fn start() -> Self {
        let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
        let binary = env::var_os("SCHEDULER_TEST_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
        let identity = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
            libc::getegid()
        });
        let mut lab = Lab::create("inference-management");
        let (pg, password) = lab.postgres().await;
        let db = PgPool::connect(&format!(
            "postgres://postgres:{password}@{}:5432/test",
            lab.ip(&pg)
        ))
        .await
        .unwrap();
        let fixture = lab.start(
            "peer",
            &[
                "--user",
                &identity,
                "--network-alias",
                "v-scheduler-ollama-qa",
                "--network-alias",
                "v-scheduler-ollama-embedding",
                "--network-alias",
                "v-scheduler-ollama-rerank",
                "--env",
                "SCHEDULER_INFERENCE_MANAGEMENT_PEER=1",
                "-v",
                &mount(&env::current_exe().unwrap(), "/fixture:ro"),
                "--entrypoint",
                "/fixture",
                &runtime,
                "--ignored",
                "--exact",
                "inference_management_peer",
            ],
        );
        let peer = format!("http://{}:11434", lab.ip(&fixture));
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        wait_status(&client, &format!("{peer}/stats"), None, 200).await;
        let [admin, worker, batch, gateway_key] = [(); 4].map(|()| fixture_secret());
        let capacity = if env::var("SCHEDULER_TEST_NATIVE_QUEUE").as_deref() == Ok("1") {
            3000
        } else {
            1000
        };
        let upstream = if capacity == 3000 {
            "http://v-voice-backend:7070/v1"
        } else {
            "http://fixture:9999/v1"
        };
        let config=lab.private_file("config/controller.json",json!({
            "principals":[{"token":admin,"role":"admin","app_id":"test"},
                {"token":worker,"role":"worker","node_id":"local","app_id":"worker"},
                {"token":batch,"role":"submitter","app_id":"batch"}],
            "nodes":[{"id":"local","capacities":{"cpu_millicores":capacity,"memory_mib":8192}}],
            "executors":[{"id":"batch.fixture","contract_version":"1","task_type":"batch.test",
                "node_id":"local","app_id":"batch","resources":{"cpu_millicores":1000,"memory_mib":128},"retry_mode":"none","max_attempts":1},
                {"id":"batch.infer","contract_version":"1","task_type":"model.infer","node_id":"local","app_id":"batch",
                "upstream_urls":[upstream],"resources":{"cpu_millicores":1000,"memory_mib":128}}],
            "local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]}
        }).to_string());
        lab.private_file("models/registry/models.json",json!({
            "ollama://chat:latest":{"model_id":"ollama://chat:latest","name":"Chat","source":"ollama","status":"ready","size":1048576},
            "hf://fixture/weights":{"model_id":"hf://fixture/weights","name":"Selected weights","source":"hf","status":"ready",
                "files":["weights.gguf"],"path":"/models/export/hf/fixture/weights/current"}
        }).to_string());
        let env=lab.private_file("controller.env",format!(
            "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nVOS_APP_VERSION=feature-acceptance\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_ROUTER_ADDR=:8080\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={gateway_key}\nV_ROUTER_SCHEDULER_REQUIRED=true\nV_ROUTER_DISCOVERY_INTERVAL=1s\nSCHEDULER_EMBEDDED_MODEL_HUB=true\nMODEL_HUB_LISTEN=0.0.0.0:6005\nMODELS_BASE_DIR=/models\nV_SCHEDULER_MODEL_MANAGEMENT_URL=http://127.0.0.1:6005\nSCHEDULER_VOS_URL={peer}\nV_ROUTER_MODEL_HUB_URL=\nV_ROUTER_IMAGE_STUDIO_URL=\nV_ROUTER_V_VOICE_URLS=\nV_ROUTER_V_MUSIC_URLS=\nV_ROUTER_V_SUB_URLS=\nV_ROUTER_ML_SERVER_URLS=\nV_ROUTER_VIDEO_STRUCTURE_URLS=\nV_ROUTER_VIDEO_STRUCTURE_DETECT_URLS=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"));
        std::fs::create_dir(lab.root.join("data")).unwrap();
        let controller = lab.start(
            "controller",
            &[
                "--user",
                &identity,
                "--network-alias",
                "v-scheduler",
                "--env-file",
                env.to_str().unwrap(),
                "-v",
                &mount(config.parent().unwrap(), "/config:ro"),
                "-v",
                &mount(&lab.root.join("data"), "/data"),
                "-v",
                &mount(&lab.root.join("models"), "/models"),
                "-v",
                &mount(&binary, "/scheduler:ro"),
                "--entrypoint",
                "/scheduler",
                &runtime,
                "controller",
                "--config",
                "/config/controller.json",
                "--listen",
                "0.0.0.0:38120",
            ],
        );
        let ip = lab.ip(&controller);
        let origin = format!("http://{ip}:38120");
        let gateway = format!("http://{ip}:8080");
        wait_status(&client, &format!("{origin}/health"), None, 200).await;
        let available = Arc::new(AtomicI64::new(12_288));
        let tick = tokio::spawn({
            let client = client.clone();
            let origin = origin.clone();
            let available = available.clone();
            let worker = worker.clone();
            async move {
                let mut timer = tokio::time::interval(Duration::from_millis(500));
                loop {
                    timer.tick().await;
                    let _=client.post(format!("{origin}/api/v1/workers/local/heartbeat")).bearer_auth(&worker)
                        .json(&json!({"session_id":"feature-test","report":{"observed_at":chrono::Utc::now(),
                            "cpu_logical_count":4,"cpu_used_percent":0,"memory_total_mib":16384,
                            "memory_available_mib":available.load(Ordering::Relaxed),"gpus":[]}})).send().await;
                }
            }
        });
        let scenario = Self {
            lab,
            controller,
            origin,
            gateway,
            peer,
            client,
            db,
            admin,
            gateway_key,
            worker,
            batch,
            available,
            _heartbeat: Heartbeat(tick),
        };
        until("model bindings", || async {
            std::fs::read_dir(scenario.lab.root.join("data/ollama-bindings")).is_ok_and(|items| {
                items
                    .filter_map(Result::ok)
                    .filter(|path| path.path().extension().is_some_and(|ext| ext == "json"))
                    .count()
                    == 6
            })
        })
        .await;
        until("Ollama gateway catalog", || async {
            scenario.has_builtin_models().await
        })
        .await;
        scenario
    }

    async fn has_builtin_models(&self) -> bool {
        let reply = self.api(Method::GET, "/v1/models", None).await;
        let Some(models) = reply.value["data"].as_array() else {
            return false;
        };
        [QA, OTHER].into_iter().all(|model| {
            let id = format!("v-scheduler/ollama-qa/{model}");
            models.iter().any(|row| row["id"] == id)
        })
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> Reply {
        self.request(&self.gateway, &self.gateway_key, method, path, body, None)
            .await
    }

    async fn request(
        &self,
        origin: &str,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
        idempotency: Option<&str>,
    ) -> Reply {
        let mut request = self.client.request(method, format!("{origin}{path}"));
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(key) = idempotency {
            request = request.header("Idempotency-Key", key);
        }
        send(request).await
    }

    async fn chat(
        &self,
        model: &str,
        stream: bool,
        prompt: &str,
        wait: Inference<'_>,
        token: Option<&str>,
    ) -> Reply {
        let mut request = self
            .client
            .post(format!("{}/v1/chat/completions", self.gateway))
            .bearer_auth(token.unwrap_or(&self.gateway_key))
            .json(&json!({
                "model":format!("v-scheduler/ollama-qa/{model}"),"stream":stream,
                "messages":[{"role":"user","content":prompt}]}));
        match wait {
            Inference::Immediate => {}
            Inference::Wait { id, priority } => {
                request = request
                    .header("X-VScheduler-Request-ID", id)
                    .header("X-VScheduler-Priority", priority)
                    .header("X-VScheduler-Queue-Wait-Seconds", "5");
            }
            Inference::NoWait { id } => {
                request = request
                    .header("X-VScheduler-Request-ID", id)
                    .header("X-VScheduler-Queue-Wait-Seconds", "0");
            }
        }
        send(request).await
    }

    async fn stats(&self) -> Value {
        send(self.client.get(format!("{}/stats", self.peer)))
            .await
            .expect(200)
            .value
    }

    async fn residency(&self, seconds: u32) {
        self.api(
            Method::PUT,
            RESIDENCY,
            Some(json!({"idle_seconds":seconds})),
        )
        .await
        .expect(200);
    }
    fn binding(&self, key: &str) -> Value {
        std::fs::read_dir(self.lab.root.join("data/ollama-bindings"))
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| std::fs::read(entry.path()).ok())
            .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .find(|record| record["models"].get(key).is_some())
            .unwrap()
    }

    async fn permit_count(&self, where_clause: &str) -> i64 {
        sqlx::query_scalar(&format!(
            "SELECT count(*) FROM vrs_permits WHERE {where_clause}"
        ))
        .fetch_one(&self.db)
        .await
        .unwrap()
    }
    async fn set_available(&self, value: i64) {
        self.available.store(value, Ordering::Relaxed);
        until("simulated memory observation", || async {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT report->>'memory_available_mib' FROM vrs_nodes WHERE id='local'",
            )
            .fetch_one(&self.db)
            .await
            .unwrap()
            .as_deref()
                == Some(&value.to_string())
        })
        .await;
    }
}

async fn until(label: &str, mut condition: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(35), async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {label}"));
}

#[tokio::test]
#[ignore = "requires Docker with Scheduler and PostgreSQL images"]
async fn inference_management_acceptance() {
    let scenario = Scenario::start().await;
    let first = residency::initial(&scenario).await;
    if env::var("SCHEDULER_TEST_NATIVE_QUEUE").as_deref() == Ok("1") {
        admission::native_queue(&scenario).await;
    } else if env::var("SCHEDULER_TEST_MULTI_RESIDENCY").as_deref() == Ok("1") {
        residency::multiple(&scenario, &first).await;
    } else {
        residency::memory_floor(&scenario, &first).await;
        if env::var("SCHEDULER_TEST_RESIDENCY_ONLY").as_deref() != Ok("1") {
            admission::gateway_queue(&scenario, &first).await;
            lifecycle::links(&scenario).await;
            admission::synthetic_worker(&scenario).await;
            lifecycle::proof_and_restart(&scenario).await;
            lifecycle::mutations(&scenario).await;
        }
    }
}
