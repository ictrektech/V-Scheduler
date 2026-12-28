//! In-process inference gateway. The controller and gateway share one Rust
//! runtime; the old TCP listeners and persisted gateway schema stay compatible.
mod adapters;
mod auto;
#[cfg(test)]
mod auto_tests;
mod auth;
mod api_keys;
#[cfg(test)]
mod api_key_tests;
mod anthropic_bridge;
mod bridge;
mod browser_session;
mod discovery;
mod sharing;
pub(crate) use discovery::ml_model_ids;
mod domains;
mod jobs;
mod lease;
mod manage;
mod ocr;
mod openai_decisions;
mod proxy;
mod provider_runtime;
pub(crate) use provider_runtime::run_bedrock_provider;
mod models_dev;
pub(crate) use models_dev::sync_snapshot;
mod queue;
mod residency;
mod preload;
mod weights;
mod lifecycle;
mod registry;
mod readiness;
#[cfg(test)]
mod tests;
mod usage;
mod voice_catalog;
mod image_catalog;
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use registry::{Model, Registry, Upstream};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tower::ServiceExt;

/// ModelInfer 运行中部署的只读目录项（由控制器定期发现）。
#[derive(Clone, Debug)]
pub(crate) struct ModelinferService {
    pub deployment: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}
pub(crate) use discovery::sync_modelinfer;

#[derive(Clone, Default)]
struct Identity {
    owner: String,
    username: String,
    email: String,
    admin: bool,
    service_app: String,
    vos_user: bool,
    api_key_id: Option<String>,
    key_models: Option<Vec<String>>,
    auth_failure: Option<u16>,
}
#[derive(Debug)]
struct Failure {
    status: StatusCode,
    message: String,
    code: Option<String>,
    messages: bool,
    trace: Option<String>,
    upstream: Option<String>,
    upstream_responded: bool,
}
impl Failure {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            message: message.into(),
            code: None,
            messages: false,
            trace: None,
            upstream: None,
            upstream_responded: false,
        }
    }
    fn upstream_transport(error: reqwest::Error, upstream: &str) -> Self {
        let (status, code, message) = if error.is_timeout() {
            (504, "UPSTREAM_REQUEST_TIMEOUT", "upstream request timed out")
        } else if error.is_connect() {
            (502, "UPSTREAM_NETWORK_UNREACHABLE", "upstream connection failed")
        } else {
            (502, "UPSTREAM_UNAVAILABLE", "upstream request failed")
        };
        let mut failure = Self::new(status, message);
        failure.code = Some(code.into());
        failure.upstream = Some(upstream.into());
        failure
    }
    fn upstream_http(status: StatusCode, upstream: &str) -> Self {
        let mut failure = Self::new(502, format!("upstream returned HTTP {}", status.as_u16()));
        failure.code = match status.as_u16() {
            401 | 403 => Some("UPSTREAM_AUTH_FAILED".into()),
            408 | 504 => Some("UPSTREAM_REQUEST_TIMEOUT".into()),
            _ => None,
        };
        failure.upstream = Some(upstream.into());
        failure.upstream_responded = true;
        failure
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let code = self
            .code
            .as_deref()
            .unwrap_or(crate::contract::code(self.status));
        let kind = match self.status.as_u16() {
            400 | 422 => "invalid_request_error",
            401 => "authentication_error",
            403 => "permission_error",
            429 => "rate_limit_error",
            _ => "api_error",
        };
        let mut value = crate::contract::envelope(json!({}), code, &self.message);
        value["error"] = json!({"code":code,"message":self.message,"type":kind});
        if self.messages {
            value["type"] = json!("error");
        }
        if let Some(trace) = self.trace.filter(|s| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        }) {
            value["request_id"] = json!(trace);
        }
        let trace = text(&value, "request_id").to_string();
        let mut response = (self.status, axum::Json(value)).into_response();
        response
            .headers_mut()
            .insert("x-request-id", trace.parse().unwrap());
        if let Some(upstream) = self.upstream.and_then(|value| value.parse().ok()) {
            response.headers_mut().insert("x-vrouter-upstream", upstream);
        }
        if self.upstream_responded {
            response.headers_mut().insert("x-vscheduler-upstream-responded", axum::http::HeaderValue::from_static("true"));
        }
        if self.status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert("www-authenticate", "Bearer".parse().unwrap());
        }
        if self.status == StatusCode::TOO_MANY_REQUESTS || code == "MODEL_CATALOG_INITIALIZING" {
            response
                .headers_mut()
                .insert("retry-after", "1".parse().unwrap());
        }
        response
    }
}
type Api<T> = Result<T, Failure>;
static MANAGED_GATEWAY: std::sync::OnceLock<std::sync::Weak<Gateway>> = std::sync::OnceLock::new();
struct Gateway {
    registry: Mutex<Registry>,
    api_keys: Mutex<api_keys::Store>,
    models_dev: models_dev::Store,
    auto_runtime: auto::Runtime,
    queue: Mutex<queue::Queue>,
    residency: residency::Residency,
    preload: preload::Policy,
    state_path: PathBuf,
    controller: RwLock<Router>,
    client: reqwest::Client,
    identities: Mutex<std::collections::HashMap<String, (Identity, std::time::Instant)>>,
    usage: Mutex<usage::Usage>,
    slots: Arc<tokio::sync::Semaphore>,
    v_lens_auto_slots: Arc<tokio::sync::Semaphore>,
    buffered: Arc<tokio::sync::Semaphore>,
    jobs_lock: Mutex<()>,
    ui: Option<PathBuf>,
    initial_discovery: Mutex<std::collections::BTreeSet<String>>,
}
fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.into())
}
fn number(key: &str, default: usize) -> usize {
    env(key, "").parse().unwrap_or(default)
}
fn version() -> String {
    env("VOS_APP_VERSION", env!("CARGO_PKG_VERSION"))
}
fn owner_scope(owner: &str) -> String {
    let mut out = String::new();
    let mut invalid = false;
    for c in owner.trim().chars() {
        if c.is_ascii_alphanumeric() || "_.-".contains(c) {
            out.push(c);
            invalid = false;
        } else if !invalid {
            out.push('-');
            invalid = true;
        }
        if out.len() >= 80 {
            break;
        }
    }
    out
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}
async fn read_limited(mut response: reqwest::Response, limit: usize) -> Api<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(Failure::new(
            502,
            "upstream response exceeds the gateway limit",
        ));
    }
    let mut bytes = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Failure::new(502, "upstream response unavailable"))?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(Failure::new(
                502,
                "upstream response exceeds the gateway limit",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
async fn read_json(response: reqwest::Response, limit: usize) -> Api<Value> {
    serde_json::from_slice(&read_limited(response, limit).await?)
        .map_err(|_| Failure::new(502, "invalid upstream JSON response"))
}
fn safe_secret_eq(a: &str, b: &str) -> bool {
    use sha2::{Digest, Sha256};
    let a = Sha256::digest(a.as_bytes());
    let b = Sha256::digest(b.as_bytes());
    a.iter().zip(b).fold(0u8, |v, (a, b)| v | (a ^ b)) == 0
}
fn private_json(path: &Path, limit: u64) -> anyhow::Result<Value> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(
        meta.is_file() && meta.permissions().mode() & 0o077 == 0 && meta.len() <= limit,
        "private bounded binding required"
    );
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
impl Gateway {
    fn controller(&self) -> Router {
        self.controller.read().unwrap().clone()
    }
}
pub(crate) struct Runtime {
    server: tokio::task::JoinHandle<anyhow::Result<()>>,
    background: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    state: Arc<Gateway>,
    ready: AtomicBool,
}
impl Runtime {
    pub fn abort(self) {
        self.server.abort();
        for task in self.background.into_inner().unwrap() { task.abort(); }
        let state=self.state.clone();
        tokio::spawn(async move {state.residency.abandon().await;});
    }
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }
    pub fn set_controller(&self, router: Router, ready: bool) {
        *self.state.controller.write().unwrap() = router;
        if ready && !self.ready.swap(true, Ordering::AcqRel) {
            self.background
                .lock()
                .unwrap()
                .extend(jobs::resume(self.state.clone()));
        }
    }
}
pub(crate) async fn start(
    controller: Router,
    ui: Option<PathBuf>,
) -> anyhow::Result<Option<Runtime>> {
    let listen = env("V_ROUTER_ADDR", "");
    if listen.is_empty() {
        return Ok(None);
    }
    let listen = if listen.starts_with(':') {
        format!("0.0.0.0{listen}")
    } else {
        listen
    };
    let state_path = PathBuf::from(env("V_ROUTER_STATE_PATH", "/gateway-data/state.json"));
    let state = Arc::new(Gateway {
        registry: Mutex::new(Registry::open(&state_path)?),
        api_keys: Mutex::new(api_keys::Store::open(&state_path)?),
        models_dev: models_dev::Store::open(&state_path),
        auto_runtime: Default::default(),
        queue: Mutex::new(Default::default()),
        residency: residency::Residency::open(&state_path)?,
        preload: preload::Policy::open(&state_path)?,
        usage: Mutex::new(usage::Usage::open(&PathBuf::from(env(
            "V_ROUTER_USAGE_PATH",
            "/gateway-data/usage.jsonl",
        )))?),
        state_path,
        controller: RwLock::new(controller),
        ui,
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()?,
        identities: Mutex::new(Default::default()),
        slots: Arc::new(tokio::sync::Semaphore::new(number(
            "V_ROUTER_MAX_ACTIVE_REQUESTS",
            8,
        ))),
        v_lens_auto_slots: Arc::new(tokio::sync::Semaphore::new(2)),
        buffered: Arc::new(tokio::sync::Semaphore::new(
            number("V_ROUTER_MAX_BUFFERED_INPUT_MIB", 64) * 1024,
        )),
        jobs_lock: Mutex::new(()),
        initial_discovery: Mutex::new(readiness::initial_roles()),
    });
    let _=MANAGED_GATEWAY.set(Arc::downgrade(&state));
    let router = Router::new().fallback(handle).with_state(state.clone());
    let socket = tokio::net::TcpListener::bind(&listen).await?;
    let mut background = discovery::start(state.clone());
    background.push(sharing::start(state.clone()));
    background.push(models_dev::start(state.clone()));
    background.push(residency::start(state.clone()));
    background.extend(preload::start(state.clone()));
    eprintln!("V-Scheduler Rust router listening on {listen}");
    Ok(Some(Runtime {
        server: tokio::spawn(async move {
            axum::serve(socket, router).await?;
            Ok(())
        }),
        background: Mutex::new(background),
        state,
        ready: AtomicBool::new(false),
    }))
}
async fn handle(State(g): State<Arc<Gateway>>, request: Request) -> Response {
    let messages = request.uri().path().starts_with("/v1/messages");
    match dispatch(g, request).await {
        Ok(response) => response,
        Err(mut e) => {
            e.messages = messages;
            e.into_response()
        }
    }
}
fn route(path: &str, method: &str) -> Option<Value> {
    route_specs()
        .iter()
        .filter(|r| text(r, "method") == method && matches_path(text(r, "path"), path))
        .max_by_key(|r| {
            let pattern = text(r, "path");
            (
                if pattern.contains("...") { 0 } else { 1 },
                pattern.chars().filter(|c| *c == '/').count(),
                pattern.len(),
            )
        })
        .cloned()
}
fn route_specs() -> &'static [Value] {
    static ROUTES: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    ROUTES.get_or_init(|| {
        serde_json::from_str(include_str!("../../../api/router-routes.json")).unwrap()
    })
}
fn matches_path(pattern: &str, path: &str) -> bool {
    let mut actual = path.split('/');
    for part in pattern.split('/') {
        if part.starts_with('{') && part.ends_with("...}") {
            return actual.next().is_some();
        }
        let Some(value) = actual.next() else {
            return false;
        };
        if part.starts_with('{') && part.ends_with('}') {
            if value.is_empty() {
                return false;
            }
        } else if part != value {
            return false;
        }
    }
    actual.next().is_none()
}
async fn dispatch(g: Arc<Gateway>, mut request: Request) -> Api<Response> {
    let path = request.uri().path().to_string();
    if path.starts_with("/vos-model/") { return sharing::forward(g,request).await; }
    if path == "/healthz" {
        return Ok((StatusCode::OK, "ok").into_response());
    }
    if path == "/readyz" && request.method() == "GET" {
        return Ok(readiness::response(&g));
    }
    if path.starts_with("/scheduler/") {
        let suffix = request
            .uri()
            .path_and_query()
            .unwrap()
            .as_str()
            .trim_start_matches("/scheduler");
        *request.uri_mut() = suffix
            .parse()
            .map_err(|_| Failure::new(400, "invalid controller path"))?;
        return Ok(g.controller().oneshot(request).await.unwrap());
    }
    if path == "/api/v1/auth-probe" {
        return auth::probe(&g).await;
    }
    if path == browser_session::PATH {
        return browser_session::handle(&g, request).await;
    }
    let spec = if path.starts_with("/model-hub/") {
        None
    } else {
        route(&path, request.method().as_str())
    };
    if spec.is_none() && (path.starts_with("/v1/") || path.starts_with("/api/")) {
        if ["GET", "POST", "PUT", "PATCH", "DELETE"]
            .iter()
            .any(|m| route(&path, m).is_some())
        {
            return Err(Failure::new(405, "method not allowed"));
        }
        return Err(Failure::new(404, "unknown API endpoint"));
    }
    // The UI must load before JavaScript can obtain a VOS token. Only API
    // routes pass through identity verification; static assets are public.
    if spec.is_none() && !path.starts_with("/model-hub/") {
        if let Some(ui) = &g.ui {
            let response = tower_http::services::ServeDir::new(ui)
                .oneshot(request)
                .await
                .unwrap();
            return Ok(response.map(Body::new));
        }
        return Err(Failure::new(404, "not found"));
    }
    let management =
        spec.as_ref().is_some_and(|r| r["auth"] == "manage") || path.starts_with("/model-hub/api/");
    let id = auth::identity(&g, request.headers(), management).await?;
    if id.api_key_id.is_some() && !(spec.as_ref().is_some_and(|r| r["auth"] == "inference")
        || request.method() == "GET" && ["/api/v1/models", "/api/v1/model-domains", "/api/v1/auth/me"].contains(&path.as_str())) {
        return Err(Failure::new(403, "API keys permit inference and model discovery only"));
    }
    if matches!(path.as_str(),
        "/api/v1/voice/compute/placements" | "/api/v1/voice/compute/transcriptions")
    {
        return proxy::voice_compute(&g, &id, request, &path).await;
    }
    if path == "/api/v1/models/access-key" {
        return api_keys::model_access(&g, &id, request).await;
    }
    if path == "/api/v1/api-keys" || path.starts_with("/api/v1/api-keys/") {
        return api_keys::handle(&g, &id, request).await;
    }
    if spec.as_ref().is_some_and(|r| r["group"] == "resource")
        && !request.headers().contains_key("x-vrouter-upstream")
    {
        return Err(Failure::new(
            400,
            "resource APIs require X-VRouter-Upstream",
        ));
    }
    if path.starts_with("/model-hub/") {
        return proxy::management(&g, request, &path).await;
    }
    if path.starts_with("/api/v1/")
        && !path.starts_with("/api/v1/scenes/")
        && !path.contains("video-structure/status")
    {
        return manage::handle(&g, &id, request).await;
    }
    if path.starts_with("/v1/")
        || path.starts_with("/api/v2/")
        || path == "/api/v1/scenes/detect"
        || path == "/api/v1/video-structure/status"
    {
        if !id.service_app.is_empty()
            && !(path == "/v1/models" && request.method() == "GET"
                || request.method() == "POST"
                    && [
                        "/v1/chat/completions",
                        "/v1/embeddings",
                        "/v1/rerank",
                        "/v1/audio/transcriptions",
                    ]
                    .contains(&path.as_str()))
        {
            return Err(Failure::new(
                403,
                "application credential does not permit this endpoint",
            ));
        }
        let auth_failure=id.auth_failure;
        return proxy::handle(g, id, request).await.map_err(|error| {
            if error.status==StatusCode::NOT_FOUND && auth_failure.is_some() {
                Failure::new(auth_failure.unwrap(),"valid credentials are required for private model access")
            }else{error}
        });
    }
    if path.starts_with("/api/") {
        return Err(Failure::new(404, "unknown API endpoint"));
    }
    if let Some(ui) = &g.ui {
        let response = tower_http::services::ServeDir::new(ui)
            .oneshot(request)
            .await
            .unwrap();
        return Ok(response.map(Body::new));
    }
    Err(Failure::new(404, "not found"))
}

// Model-management native ports remain trusted-container APIs. Restrict this
// bridge to fixed owned Ollama roles; it grants no arbitrary proxy capability.
pub(crate) async fn builtin_model_action(
    role: &str,
    model: &str,
    start: bool,
) -> anyhow::Result<Value> {
    anyhow::ensure!(
        ["qa", "embedding", "rerank"].contains(&role) && !model.is_empty() && model.len() <= 512,
        "invalid built-in model action"
    );
    let g = MANAGED_GATEWAY
        .get()
        .and_then(std::sync::Weak::upgrade)
        .ok_or_else(|| anyhow::anyhow!("gateway is not ready"))?;
    if !start {
        return Ok(residency::stop_idle(&g, role, model).await);
    }
    anyhow::ensure!(
        g.residency.seconds() > 0,
        "enable model idle retention before starting a resident model"
    );
    let qualified = format!("v-scheduler/ollama-{role}/{model}");
    let decision = {
        let r=g.registry.lock().unwrap();
        r.upstreams.get(&format!("v-scheduler/ollama-{role}")).is_some_and(|u|
            r.models.get(&u.id).is_some_and(|rows|rows.iter().any(|m|m.id==model && registry::supports(u,m,"/systemone"))))
    };
    let (suffix, body) = match role {
        _ if decision => ("systemone",json!({"model":qualified,"state":"warmup","questions":{"ready":{"type":"noul","instructions":"Does the state contain the word warmup?"}}})),
        "embedding" => ("embeddings", json!({"model":qualified,"input":"warmup"})),
        "rerank" => (
            "rerank",
            json!({"model":qualified,"query":"warmup","documents":["warmup"]}),
        ),
        _ => (
            "chat/completions",
            json!({"model":qualified,"messages":[{"role":"user","content":"warmup"}],"stream":false,"max_tokens":1,"options":{"num_predict":1}}),
        ),
    };
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/v1/{suffix}"))
        .header("content-type", "application/json")
        .header("x-vscheduler-queue-wait-seconds", "120")
        .header("x-vscheduler-priority", "background")
        .body(Body::from(serde_json::to_vec(&body)?))?;
    let response = proxy::handle(
        g.clone(),
        Identity {
            owner: "model-management".into(),
            username: "model-management".into(),
            ..Default::default()
        },
        request,
    )
    .await
    .map_err(|error| anyhow::anyhow!("{}", error.message))?;
    anyhow::ensure!(
        response.status().is_success(),
        "managed model warmup failed"
    );
    let _ = axum::body::to_bytes(response.into_body(), 1 << 20).await?;
    let state = g.residency.snapshot().await;
    let confirmed = state["residents"].as_array().is_some_and(|rows| rows.iter().any(|r| r["model_id"] == model && r["upstream_id"] == format!("v-scheduler/ollama-{role}")));
    Ok(
        json!({"service_id":format!("v-scheduler-ollama-{role}"),"model":model,"accepted":true,"confirmed":confirmed,"started":confirmed,"target_state":"running","managed":true}),
    )
}

/// Existing applications may acquire permits directly instead of traversing the
/// gateway. Yield only idle owned models; active requests are never interrupted.
pub(crate) async fn yield_idle_model() {
    if let Some(g) = MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade) {
        residency::yield_idle(&g).await;
    }
}

pub(crate) fn voice_deployment_direct(model: &str, deployment: &str) -> bool {
    let alias = voice_catalog::alias(model, deployment);
    MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade).is_some_and(|gateway| {
        gateway.registry.lock().unwrap().model_routing.get(&alias).is_some_and(|policy| policy.direct)
    })
}

pub(crate) fn remote_ollama_inflight(prefix: &str) -> bool {
    MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade).is_some_and(|gateway| {
        gateway.registry.lock().unwrap().inflight.iter().any(|(upstream, count)| upstream.starts_with(prefix) && *count > 0)
    })
}

pub(crate) fn remote_ollama_reachable(node_id: &str, role: &str) -> bool {
    let id = format!("ollama-node-{node_id}-{role}");
    MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade).is_some_and(|gateway| {
        gateway.registry.lock().unwrap().upstreams.get(&id).is_some_and(|u| u.healthy)
    })
}

pub(crate) async fn refresh_remote_ollama() {
    if let Some(gateway)=MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade) {
        discovery::remote_ollama(&gateway).await;
    }
}

pub(crate) use proxy::start_model_hub_compat;
pub(crate) use weights::{forget_builtin_model, prepare_model_change};

#[cfg(test)]
mod documentation_tests;

pub(crate) fn gateway_speed_snapshot() -> Option<Value> {
    MANAGED_GATEWAY.get()?.upgrade().map(|g|g.usage.lock().unwrap().speed_snapshot())
}

// Validate both files together while the restore still has its rollback copies.
pub(crate) fn restored_gateway() -> anyhow::Result<impl FnOnce()> {
    let gateway = MANAGED_GATEWAY.get().and_then(std::sync::Weak::upgrade);
    let path = gateway.as_ref().map(|g| g.state_path.clone()).unwrap_or_else(|| "/gateway-data/state.json".into());
    let registry = Registry::open(&path)?;
    let keys = api_keys::Store::open(&path)?;
    let archive = path.with_file_name("speed-history.json");
    let mut history = usage::Usage::default();
    if archive.try_exists()? {
        history.merge_speed(&serde_json::from_slice(&std::fs::read(archive)?)?)?;
    }
    let snapshot = history.speed_snapshot();
    Ok(move || {
        if let Some(g) = gateway {
            *g.registry.lock().unwrap() = registry;
            *g.api_keys.lock().unwrap() = keys;
            g.usage.lock().unwrap().merge_speed(&snapshot).expect("validated speed snapshot");
        }
    })
}
