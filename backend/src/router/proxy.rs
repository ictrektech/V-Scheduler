use super::*;
use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use std::{
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};
pub(super) struct Exchange {
    pub g: Arc<Gateway>,
    pub u: Upstream,
    pub id: Identity,
    pub model: String,
    auto_decision: Option<Value>,
    pub native: String,
    pub path: String,
    start: Instant,
    speed_started: Option<Instant>,
    ttft_ms: Option<f64>,
    generation_ms: Option<f64>,
    speed_completed_at: Option<DateTime<Utc>>,
    speed_last_output_at: Option<DateTime<Utc>>,
    pub status: u16,
    stream: bool,
    _slot: Option<tokio::sync::OwnedSemaphorePermit>,
    buffer: Option<tokio::sync::OwnedSemaphorePermit>,
    pub lease: Option<lease::Lease>,
    retained: bool,
    _model_guard: Option<crate::modelhub::InferenceGuard>,
    pub usage: Value,
    bridge_request: Value,
    pub async_job: Option<Value>,
}
impl Exchange {
    fn measure_output(&mut self, decoder: &bridge::Stream) {
        if !(200..300).contains(&self.status) || self.ttft_ms.is_some()
            || !decoder.terminal || decoder.failed || decoder.usage_failed
        { return; }
        if let (Some(start), Some(first), Some(last)) =
            (self.speed_started, decoder.first_output, decoder.last_output)
        {
            let completed = Utc::now();
            self.speed_completed_at = Some(completed);
            self.speed_last_output_at = chrono::TimeDelta::from_std(last.elapsed())
                .ok().and_then(|offset| completed.checked_sub_signed(offset));
            self.ttft_ms = Some(first.duration_since(start).as_secs_f64() * 1000.0);
            let elapsed = last.duration_since(first).as_secs_f64() * 1000.0;
            self.generation_ms = (elapsed > 0.0).then_some(elapsed);
        }
    }
}
impl Drop for Exchange {
    fn drop(&mut self) {
        let mut r = self.g.registry.lock().unwrap();
        if let Some(n) = r.inflight.get_mut(&self.u.id) {
            *n = n.saturating_sub(1);
        }
        drop(r);
        let input = self.usage["prompt_tokens"]
            .as_i64()
            .or(self.usage["input_tokens"].as_i64())
            .unwrap_or(0);
        let output = self.usage["completion_tokens"]
            .as_i64()
            .or(self.usage["output_tokens"].as_i64())
            .unwrap_or(0);
        self.g.usage.lock().unwrap().record(json!({"time":Utc::now(),"user":if self.id.admin{"gateway-admin"}else{&self.id.username},"model":self.model,"native_id":self.native,"speed_origin":usage::speed_origin(&self.u),"upstream_id":self.u.id,"upstream_name":self.u.name,"endpoint":self.path.trim_start_matches('/'),"status":self.status,"latency_ms":self.start.elapsed().as_millis()as u64,"stream":self.stream,"usage_reported":self.usage.is_object(),"input_tokens":input,"output_tokens":output,"total_tokens":self.usage["total_tokens"].as_i64().unwrap_or(input+output),"cached_tokens":self.usage["prompt_tokens_details"]["cached_tokens"].as_i64().or_else(|| self.usage["cached_tokens"].as_i64()).or_else(|| self.usage["prompt_tokens_cached"].as_i64()).unwrap_or(0),"reasoning_tokens":self.usage["completion_tokens_details"]["reasoning_tokens"].as_i64().unwrap_or(0),"auto_routing":self.auto_decision,"ttft_ms":self.ttft_ms,"generation_ms":self.generation_ms,"speed_completed_at":self.speed_completed_at,"speed_last_output_at":self.speed_last_output_at}));
    }
}
fn clean_headers(headers: &HeaderMap) -> HeaderMap {
    let mut out = headers.clone();
    if let Some(connection) = headers.get("connection").and_then(|v| v.to_str().ok()) {
        for name in connection.split(',') {
            out.remove(name.trim());
        }
    }
    for name in [
        "host",
        "authorization",
        "x-api-key",
        "content-length",
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "x-vscheduler-permit-id",
        "x-vscheduler-execution-token",
        "x-vscheduler-executor-id",
        "x-vrouter-upstream",
        "x-vscheduler-upstream-responded",
        "x-vscheduler-queue-wait-seconds",
        "x-vscheduler-priority",
        "x-vscheduler-preemptible",
        "x-vscheduler-allow-preemption",
        "x-vscheduler-force-admission",
        "x-vscheduler-admin-authorization",
        "x-vscheduler-request-id",
        "x-vscheduler-auto-policy",
        "x-vscheduler-auto-local-only",
        "x-vscheduler-auto-capability",
        ocr::OCR_CALLER_HEADER,
        "x-vscheduler-auto-task",
        "x-vscheduler-session-id",
        "x-vscheduler-auto-model",
        "x-vscheduler-auto-decision-id",
        "cookie",
        // Browser origin belongs to this gateway; upstream calls are server-to-server.
        "origin",
        // Bridges parse JSON/SSE and must receive an uncompressed provider body.
        "accept-encoding",
    ] {
        out.remove(name);
    }
    out
}
pub(super) fn outgoing(
    g: &Gateway,
    u: &Upstream,
    method: axum::http::Method,
    url: String,
    headers: &HeaderMap,
    lease: Option<&lease::Lease>,
) -> reqwest::RequestBuilder {
    let mut headers = clean_headers(headers);
    if let Some(lease) = lease {
        headers.insert("x-vscheduler-permit-id", lease.id.parse().unwrap());
        headers.insert("x-vscheduler-execution-token", lease.proof.parse().unwrap());
        headers.insert("x-vscheduler-executor-id", lease.executor.parse().unwrap());
    }
    let has_version = headers.contains_key("anthropic-version");
    let mut builder = g.client.request(method, url).headers(headers);
    match u.effective_auth_mode() {
        Some(registry::UpstreamAuth::XApiKey) => {
            if let Ok(mut value) = axum::http::HeaderValue::from_str(&u.api_key) {
                value.set_sensitive(true);
                builder = builder.header("x-api-key", value);
            } else {
                // Preserve the request builder's invalid-header error.
                builder = builder.header("x-api-key", &u.api_key);
            }
        }
        Some(_) => builder = builder.bearer_auth(&u.api_key),
        None => {}
    }
    if u.protocol == "anthropic" && !has_version {
        builder = builder.header("anthropic-version", "2023-06-01");
    }
    builder
}
// A rebuilt body owns its MIME type and multipart boundary. Keep the original
// headers for input parsing and for byte-preserving request/response forwarding.
pub(super) fn outgoing_rewritten(
    g: &Gateway,
    u: &Upstream,
    method: axum::http::Method,
    url: String,
    headers: &HeaderMap,
    lease: Option<&lease::Lease>,
) -> reqwest::RequestBuilder {
    let mut rewritten = headers.clone();
    rewritten.remove("content-type");
    outgoing(g, u, method, url, &rewritten, lease)
}
pub(super) async fn management(g: &Gateway, request: Request, path: &str) -> Api<Response> {
    forward_model_hub(&g.client, request, path.trim_start_matches("/model-hub")).await
}

pub(crate) async fn start_model_hub_compat() -> anyhow::Result<Option<tokio::task::JoinHandle<std::io::Result<()>>>> {
    let listen = env("SCHEDULER_MODEL_HUB_COMPAT_LISTEN", "");
    if listen.is_empty() {
        return Ok(None);
    }
    let socket = tokio::net::TcpListener::bind(&listen).await?;
    let client = reqwest::Client::builder().no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5)).build()?;
    let app = Router::new().fallback(|State(client): State<reqwest::Client>, request: Request| async move {
        let path = request.uri().path().to_owned();
        match forward_model_hub(&client, request, &path).await {
            Ok(response) => response,
            Err(error) => error.into_response(),
        }
    }).with_state(client);
    Ok(Some(tokio::spawn(async move { axum::serve(socket, app).await })))
}

async fn forward_model_hub(client: &reqwest::Client, mut request: Request, path: &str) -> Api<Response> {
    let raw = env(
        "V_SCHEDULER_MODEL_MANAGEMENT_URL",
        "http://v-scheduler:6005",
    );
    let base = reqwest::Url::parse(&raw)
        .map_err(|_| Failure::new(503, "Model management endpoint configuration is invalid"))?;
    if !["http", "https"].contains(&base.scheme())
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
        || base.path() != "/"
    {
        return Err(Failure::new(
            503,
            "Model management endpoint configuration is invalid",
        ));
    }
    let target = format!(
        "{}{}{}",
        raw.trim_end_matches('/'),
        path,
        request
            .uri()
            .query()
            .map(|q| format!("?{q}"))
            .unwrap_or_default()
    );
    let headers = clean_headers(request.headers());
    let method = request.method().clone();
    let body = std::mem::replace(request.body_mut(), Body::empty());
    let response = client
        .request(method, target)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await
        .map_err(|_| Failure::new(503, "Model management is unavailable"))?;
    let status = response.status();
    let headers = clean_headers(response.headers());
    let mut out = Response::new(Body::from_stream(response.bytes_stream()));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    Ok(out)
}
pub(super) async fn voice_compute(
    g: &Gateway, identity: &Identity, request: Request, path: &str,
) -> Api<Response> {
    if !identity.vos_user {
        let status = identity.auth_failure.unwrap_or(if identity.api_key_id.is_some() { 403 } else { 401 });
        return Err(Failure::new(status, "VOS user bearer required for V-Voice compute"));
    }
    let authorization = request.headers().get("authorization").cloned()
        .ok_or_else(|| Failure::new(401, "VOS user bearer required for V-Voice compute"))?;
    let slot = g.slots.try_acquire().map_err(|_| Failure::new(429, "gateway request capacity exhausted"))?;
    let (parts, body) = request.into_parts();
    let suffix = path.trim_start_matches("/api/v1/voice");
    let target = format!("http://v-voice-backend:7070/api/v1{suffix}");
    let mut upstream = g.client.request(parts.method.clone(), target)
        .header("authorization", authorization).timeout(Duration::from_secs(190));
    if parts.method == axum::http::Method::POST {
        let content_type = parts.headers.get("content-type")
            .filter(|value| value.as_bytes().starts_with(b"multipart/form-data;"))
            .ok_or_else(|| Failure::new(415, "multipart/form-data required"))?;
        let input = axum::body::to_bytes(body, 20 * 1024 * 1024 + 65536).await
            .map_err(|_| Failure::new(413, "V-Voice compute request is too large"))?;
        upstream = upstream.header("content-type", content_type).body(input);
    }
    let response = upstream.send().await.map_err(|error| {
        Failure::new(if error.is_timeout() { 504 } else { 503 }, "V-Voice compute is unavailable")
    })?;
    let status = response.status();
    let data = read_limited(response, 65536).await?;
    drop(slot);
    Ok((status, [("content-type", "application/json")], data).into_response())
}

fn json_body(bytes: &[u8]) -> Api<Value> {
    serde_json::from_slice(bytes).map_err(|_| Failure::new(400, "invalid JSON request"))
}
pub(super) struct Part {
    pub name: String,
    pub header: Vec<u8>,
    pub start: usize,
    pub end: usize,
}
pub(super) fn multipart(bytes: &[u8], content_type: &str) -> Api<Vec<Part>> {
    let boundary = content_type
        .split(';')
        .find_map(|s| s.trim().strip_prefix("boundary="))
        .map(|s| s.trim_matches('"'))
        .filter(|s| !s.is_empty() && s.len() <= 200)
        .ok_or_else(|| Failure::new(400, "multipart boundary is required"))?;
    let delimiter = format!("\r\n--{boundary}").into_bytes();
    let mut offset = format!("--{boundary}\r\n").len();
    let mut parts = vec![];
    if !bytes.starts_with(format!("--{boundary}\r\n").as_bytes()) {
        return Err(Failure::new(400, "invalid multipart body"));
    }
    loop {
        let rest = bytes
            .get(offset..)
            .ok_or_else(|| Failure::new(400, "invalid multipart body"))?;
        let head_end = rest
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
            .ok_or_else(|| Failure::new(400, "invalid multipart headers"))?;
        let header = rest[..head_end].to_vec();
        let text = std::str::from_utf8(&header)
            .map_err(|_| Failure::new(400, "invalid multipart headers"))?;
        let name = text
            .lines()
            .find(|s| s.to_ascii_lowercase().starts_with("content-disposition:"))
            .and_then(|s| {
                s.split(';')
                    .find_map(|part| part.trim().strip_prefix("name=\""))
            })
            .and_then(|s| s.split('"').next())
            .unwrap_or("")
            .to_string();
        let start = offset + head_end + 4;
        let end = bytes[start..]
            .windows(delimiter.len())
            .position(|s| s == delimiter)
            .map(|n| start + n)
            .ok_or_else(|| Failure::new(400, "unterminated multipart body"))?;
        parts.push(Part {
            name,
            header,
            start,
            end,
        });
        let after = end + delimiter.len();
        if bytes.get(after..after + 2) == Some(b"--") {
            break;
        }
        if bytes.get(after..after + 2) != Some(b"\r\n") {
            return Err(Failure::new(400, "invalid multipart separator"));
        }
        offset = after + 2;
    }
    Ok(parts)
}
fn rewrite_multipart(bytes: &[u8], parts: &[Part], u: &Upstream, native: &str) -> Api<Vec<u8>> {
    let mut out = bytes.to_vec();
    let mut model_count = 0;
    for part in parts.iter().rev() {
        let replacement = match part.name.as_str() {
            "model" => {
                model_count += 1;
                Some(native.to_owned())
            }
            "speaker_model" if u.source == "v-voice" => {
                let value = std::str::from_utf8(&bytes[part.start..part.end])
                    .map_err(|_| Failure::new(400, "invalid secondary model"))?;
                Some(
                    value
                        .strip_prefix(&format!("{}/", u.prefix()))
                        .unwrap_or(value)
                        .into(),
                )
            }
            _ => None,
        };
        if let Some(v) = replacement {
            out.splice(part.start..part.end, v.bytes());
        }
    }
    if model_count > 1 {
        return Err(Failure::new(400, "duplicate model field"));
    }
    Ok(out)
}
fn check_owner(g: &Gateway, u: &Upstream, path: &str, id: &Identity) -> Api<()> {
    let path = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| Failure::new(400, "invalid resource path"))?;
    if path.split('/').any(|s| s == "." || s == "..") {
        return Err(Failure::new(400, "invalid resource path"));
    }
    let mut segments = path.trim_start_matches("/v1/").split('/');
    let family = segments.next().unwrap_or("");
    let resource = segments.next().unwrap_or("");
    if !resource.is_empty() {
        let r = g.registry.lock().unwrap();
        if r.resources.iter().any(|v| {
            text(v, "upstream") == u.id
                && text(v, "family") == family
                && text(v, "resource_id") == resource
                && !text(v, "owner").is_empty()
                && text(v, "owner") != id.owner
        }) && !id.admin
        {
            return Err(Failure::new(404, "resource not found"));
        }
    }
    Ok(())
}
fn record_owner(exchange: &Exchange, value: &Value) {
    if exchange.id.owner.is_empty() || exchange.status >= 300 {
        return;
    }
    let family = exchange
        .path
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("");
    if ![
        "files",
        "uploads",
        "batches",
        "videos",
        "fine_tuning",
        "vector_stores",
        "containers",
        "assistants",
        "threads",
        "conversations",
        "responses",
        "skills",
    ]
    .contains(&family)
    {
        return;
    }
    let resource = text(value, "id");
    if resource.is_empty() {
        return;
    }
    let mut r = exchange.g.registry.lock().unwrap();
    r.resources.retain(|v| {
        !(v["upstream"] == exchange.u.id && v["family"] == family && v["resource_id"] == resource)
    });
    r.resources.push(json!({"upstream":exchange.u.id,"family":family,"resource_id":resource,"owner":exchange.id.owner,"created_at":Utc::now()}));
    if r.resources.len() > 20000 {
        r.resources.remove(0);
    }
    if r.persist(&exchange.g.state_path).is_err() {
        eprintln!("gateway resource ownership persistence failed");
    }
}
pub(super) async fn handle(g: Arc<Gateway>, id: Identity, request: Request) -> Api<Response> {
    g.registry.lock().unwrap().prune_services(Utc::now());
    handle_inner(g,id,request,false).await
}
// Only auto::jev can use this fixed-target internal call with an already verified
// identity. No request header can opt into this authentication bypass.
pub(super) async fn classifier(g: Arc<Gateway>, id: Identity, request: Request) -> Api<Response> {
    handle_inner(g,id,request,true).await
}
async fn handle_inner(g: Arc<Gateway>, id: Identity, request: Request, classifier: bool) -> Api<Response> {
    let path = request.uri().path().to_string();
    let pinned = request
        .headers()
        .get("x-vrouter-upstream")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if path == "/api/v1/video-structure/status" {
        let r = g.registry.lock().unwrap();
        let detect = r.services.contains_key("video-structure-detect");
        let structure = r.services.contains_key("video-structure-structure");
        return Ok(axum::Json(json!({"available":detect&&structure,"services":{"scene_detect":detect,"structure":structure}})).into_response());
    }
    if path == "/v1/models" && pinned.is_empty() {
        let (voice, image) = tokio::join!(voice_catalog::models(&g, &id, request.headers()),
            image_catalog::models(&g, &id, request.headers()));
        let voice_binding = lease::voice_placement_config(&g);
        let r=g.registry.lock().unwrap();
        let catalog = if image_catalog::deployment_only(&id) { vec![] } else { r.list_models(&id) };
        let mut models = catalog.iter().map(|m| {
            let name = r.catalog_ref(&m.upstream_id, &m.qualified, &id);
            let mut model = json!({"id":name,"name":name,"object":"model","created":0,"owned_by":m.owned_by,"domains":domains::effective(&r,m)});
            if let Some(control) = &m.reasoning_control {
                model["reasoning_control"] = json!(control);
            }
            if let Some(placement) = lease::voice_placement(&r, m, voice_binding.as_ref()) {
                model["execution_placement"] = placement;
            }
            model
        }).collect::<Vec<_>>();
        models.extend(voice.into_iter().chain(image).map(|row| {
            let row = voice_catalog::metadata(&r, &id, row);
            json!({
            "id": row["qualified"], "name": row["qualified"], "object": "model",
            "created": 0, "owned_by": row["model_prefix"], "execution_placement": row["execution_placement"],
            "domains": row["domains"],
        })}));
        if !image_catalog::deployment_only(&id) && auto::advertised(&g,&id) {models.push(json!({"id":"auto","object":"model","created":0,"owned_by":"v-scheduler","domains":r.auto.domains}));}
        return Ok(axum::Json(json!({"object":"list","data":models})).into_response());
    }
    let slot = g
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| Failure::new(429, "gateway request capacity exhausted"))?;
    let mut slot = Some(slot);
    if request.method() == "GET" {
        if let Some(tail) = path.strip_prefix(image_catalog::JOBS) {
            return image_catalog::job(&g, &id, tail, request.uri().query().unwrap_or("")).await;
        }
    }
    let query = request.uri().query().unwrap_or("").to_string();
    let method = request.method().clone();
    let mut headers = request.headers().clone();
    let is_websocket = headers
        .get("upgrade")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.eq_ignore_ascii_case("websocket"));
    let is_query = is_websocket
        || method == "GET"
            && [
                "/v1/audio/voices",
                "/v1/audio/speakers",
                "/v1/audio/streaming/ws",
            ]
            .contains(&path.as_str())
        || path == "/v1/audio/streaming/transcriptions"
        || method == "GET" && path.starts_with("/v1/ml/video/structure/tasks/");
    let business = path.starts_with("/api/v2/") || path.starts_with("/api/v1/scenes/");
    let (request_parts, incoming) = request.into_parts();
    let mut incoming = Some(incoming);
    let (buffer, bytes, parts, mut value, requested) = if is_query {
        (
            None,
            Bytes::new(),
            vec![],
            Value::Null,
            usage::url_query(&query, "model").unwrap_or_default(),
        )
    } else {
        let length = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(32 << 20);
        if length > 32 << 20 {
            return Err(Failure::new(413, "inference upload exceeds 32 MiB"));
        }
        let buffer = g
            .buffered
            .clone()
            .try_acquire_many_owned(length.div_ceil(1024).max(1) as u32)
            .map_err(|_| Failure::new(429, "gateway buffered input capacity exhausted"))?;
        let bytes = axum::body::to_bytes(incoming.take().unwrap(), 32 << 20)
            .await
            .map_err(|_| Failure::new(413, "inference upload exceeds 32 MiB"))?;
        let ct = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if ct.starts_with("multipart/form-data") {
            let parts = multipart(&bytes, ct)?;
            let models = parts
                .iter()
                .filter(|p| p.name == "model")
                .collect::<Vec<_>>();
            if models.len() > 1 {
                return Err(Failure::new(400, "duplicate model field"));
            }
            let model = models
                .first()
                .map(|p| String::from_utf8_lossy(&bytes[p.start..p.end]).into_owned())
                .unwrap_or_default();
            (Some(buffer), bytes, parts, Value::Null, model)
        } else {
            let value = if bytes.is_empty() {
                json!({})
            } else if ct.contains("json") || !business && pinned.is_empty() {
                json_body(&bytes)?
            } else {
                Value::Null
            };
            let model = text(&value, "model").to_string();
            (Some(buffer), bytes, vec![], value, model)
        }
    };
    let requested = if let Some(scope) = request_parts.extensions.get::<sharing::Scope>() {
        if requested != scope.external {
            return Err(Failure::new(403,"Model not shared by this service"));
        }
        if value.is_object() {value["model"] = json!(scope.qualified);}
        scope.qualified.clone()
    } else {requested};
    let image_path = path.strip_prefix("/v1").filter(|path| image_catalog::supports(path));
    let image_deployment = image_catalog::parse_alias(&requested).is_some();
    let voice_deployment = voice_catalog::is_alias(&requested);
    if image_catalog::deployment_only(&id) && !(method == "POST" &&
        (path == "/v1/audio/transcriptions" && voice_deployment || image_path.is_some() && image_deployment))
    {
        return Err(Failure::new(403, "deployment key permits inference on its assigned deployments only"));
    }
    if let Some(endpoint) = image_path.filter(|_| method == "POST" && image_deployment) {
        if !pinned.is_empty() && pinned != image_catalog::UPSTREAM {
            return Err(Failure::new(400, "deployment generation requires the Image Studio upstream"));
        }
        return image_catalog::generate(&g, &id, &headers, &requested, endpoint, &value, &bytes, &parts).await;
    }
    if method == "POST" && path == "/v1/audio/transcriptions" && voice_deployment {
        if !pinned.is_empty() && pinned != "app-v-voice" {
            return Err(Failure::new(400, "deployment transcription requires the V-Voice upstream"));
        }
        return voice_catalog::transcribe(&g, &id, &headers, &requested, &bytes, &parts).await;
    }
    if method == "POST" && matches!(path.as_str(), "/v1/chat/completions" | "/v1/messages") {
        if let Some(include) = value.as_object_mut().and_then(|body| body.remove("include")) {
            bridge::validate_compat_include(&include)?;
        }
    }
    if ["/v1/systemone", "/v1/decisions"].contains(&path.as_str()) && value["stream"] == true {
        return Err(Failure::new(400, "Decision endpoints do not support streaming"));
    }
    let suffix = path.strip_prefix("/v1").unwrap_or(&path).to_string();
    let mut auto_decision = None;
    let mut chat_auto = false;
    let requested = if requested == "auto" {
        api_keys::auto_access(&g, &id)?;
        chat_auto = !classifier && method == "POST"
            && matches!(suffix.as_str(), "/chat/completions" | "/messages");
        let decision = if chat_auto {
            // A nested classifier must be able to acquire a regular inference slot.
            slot.take();
            let decision = auto::resolve_for(&g, &id, &value, &headers, &suffix).await?;
            if decision.resolved_model.is_empty() {
                return Err(Failure::new(503, "no eligible Auto candidate; inspect test routing"));
            }
            slot = Some(g.slots.clone().try_acquire_owned()
                .map_err(|_| Failure::new(429, "gateway request capacity exhausted"))?);
            if value.get("max_tokens").is_none() && value.get("max_completion_tokens").is_none() {
                value["max_tokens"] = json!(1024);
            }
            decision
        } else if !classifier && path.starts_with("/v1/") && auto::supports_capability_endpoint(&suffix, method.as_str()) {
            auto::resolve_capability(&g, &id, &headers, &suffix)?
        } else {
            return Err(Failure::new(400, "Auto is not supported on this endpoint"));
        };
        let resolved = decision.resolved_model.clone();
        auto_decision = Some(decision);
        resolved
    } else {
        requested
    };
    if !pinned.is_empty() && !classifier {
        let listed_inference=method=="POST" && route(&path,method.as_str()).is_some_and(|r|r["auth"]=="inference") && {
            let r=g.registry.lock().unwrap();
            r.upstreams.get(&pinned).is_some_and(|u|r.model_by_id(u,&requested,&id).is_some()
                || r.models.get(&u.id).is_some_and(|rows|rows.iter().any(|m|m.id==requested && m.visible(u,&id))))
        };
        // Selecting a listed model's source does not add management privileges.
        // Legacy arbitrary pinned passthrough still requires verified identity.
        if !listed_inference {auth::identity(&g, &headers, true).await?;}
    }
    let (mut u, native) = if business {
        let service = if path.contains("/scenes/") {
            "video-structure-detect"
        } else {
            "video-structure-structure"
        };
        let base = g
            .registry
            .lock()
            .unwrap()
            .services
            .get(service)
            .cloned()
            .ok_or_else(|| Failure::new(503, "video structure service is not available"))?;
        (
            Upstream {
                id: service.into(),
                name: service.into(),
                kind: "local".into(),
                base_url: base,
                protocol: "video_structure".into(),
                healthy: true,
                ..Default::default()
            },
            String::new(),
        )
    } else {
        if pinned.is_empty() && requested.is_empty() {
            return Err(Failure::new(400, "model is required"));
        }
        let family = suffix
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or("");
        if !pinned.is_empty()
            && ![
                "messages",
                "skills",
                "responses",
                "chat",
                "completions",
                "embeddings",
                "files",
                "uploads",
                "batches",
                "images",
                "audio",
                "videos",
                "fine_tuning",
                "vector_stores",
                "assistants",
                "threads",
                "conversations",
                "realtime",
                "containers",
                "models",
                "moderations",
                "rerank",
                "systemone",
                "decisions",
                "ml",
                "ocr",
            ]
            .contains(&family)
        {
            return Err(Failure::new(404, "unknown provider API family"));
        }
        let routing_path = if suffix == "/audio/voices" {
            "/audio/speech"
        } else if suffix.starts_with("/ml/video/structure/tasks/") {
            "/ml/video/structure/tasks"
        } else {
            &suffix
        };
        g.local_model_readiness(&requested)?;
        let mut registry = g.registry.lock().unwrap();
        if let Some(decision) = &auto_decision {
            if registry.auto.revision != decision.revision {return Err(Failure::new(409,"Auto configuration changed before dispatch; retry"));}
            registry.acquire_from(&requested, routing_path, &pinned, &id, Some(&decision.upstream_id))?
        } else {
            registry.acquire(&requested, routing_path, &pinned, &id)?
        }
    };
    let mut exchange = Exchange {
        g: g.clone(),
        u: u.clone(),
        id: id.clone(),
        model: requested,
        auto_decision: auto_decision.as_ref().map(|d| {let mut value=json!(d);value.as_object_mut().unwrap().remove("candidates");value}),
        native: native.clone(),
        path: suffix.clone(),
        start: Instant::now(),
        speed_started: None,
        ttft_ms: None,
        generation_ms: None,
        speed_completed_at: None,
        speed_last_output_at: None,
        status: 499,
        stream: value["stream"] == true,
        _slot: slot,
        buffer,
        lease: None,
        retained: false,
        _model_guard: None,
        usage: Value::Null,
        bridge_request: Value::Null,
        async_job: None,
    };
    lease::classify_cloud(&mut u).await?;
    exchange.u = u.clone();
    check_owner(&g, &u, &path, &id)?;
    let ocr = if suffix == "/ocr" {
        let image = ocr::Image::parse(&bytes, &parts, &query)?;
        let backend = g.registry.lock().unwrap().models.get(&u.id).into_iter().flatten()
            .find(|model| model.id == native && model.visible(&u, &id))
            .and_then(|model| ocr::backend(&u, model))
            .ok_or_else(|| Failure::new(400, "selected model does not support OCR"))?;
        Some((backend, image))
    } else {
        None
    };
    let managed_ollama_ocr = u.source == "v-scheduler" && u.protocol == "ollama"
        && matches!(&ocr, Some((ocr::Backend::Chat, _)));
    if managed_ollama_ocr {
        if let Some((_, image)) = &ocr {
            value = ocr::chat_request(&native, image);
        }
    }
    let compute_deployment_id = if method == "POST" && suffix == "/images/generations" {
        let mut fields = parts.iter().filter(|part| part.name == "compute_deployment_id");
        let multipart_value = fields.next().map(|part| {
            std::str::from_utf8(&bytes[part.start..part.end])
                .map_err(|_| Failure::new(400, "compute_deployment_id must be UTF-8"))
        }).transpose()?;
        if fields.next().is_some() {
            return Err(Failure::new(400, "duplicate compute_deployment_id field"));
        }
        let target = super::adapters::image_compute_target(&u, &id, &headers, &value, multipart_value)?;
        if let Some(body) = value.as_object_mut() {
            body.remove("compute_deployment_id");
        }
        target
    } else {
        None
    };
    // The built-in application dispatches explicit placements through the
    // approved remote executor. A local gateway permit would reserve the wrong node.
    let approval = if compute_deployment_id.is_some() {
        None
    } else {
        lease::approval(&g, &u, &native, method.as_str(), &suffix, is_websocket)
            .map_err(|mut failure| {
                failure.upstream = Some(u.id.clone());
                if failure.status == StatusCode::SERVICE_UNAVAILABLE {
                    failure.message = format!("{} / {}: {}. Request was not queued or sent to the upstream.",
                        u.id, native, failure.message);
                }
                failure
            })?
    };
    let asynchronous = jobs::creation(&u, &suffix, &value, method.as_str());
    let native_ollama_responses = method == "POST" && suffix == "/responses"
        && u.protocol == "ollama" && u.source == "v-scheduler" && u.role == "generate";
    if native_ollama_responses {
        if !value["store"].is_null() && value["store"] != false
            || !value["background"].is_null() && value["background"] != false
            || !value["previous_response_id"].is_null() || !value["conversation"].is_null()
        {
            return Err(Failure::new(400, "built-in Ollama supports stateless Responses only"));
        }
        value["store"] = json!(false);
    }
    if method == "POST" && u.protocol == "ollama"
        && (suffix == "/chat/completions" || native_ollama_responses)
    {
        if let Some(toggle) = value.as_object_mut().and_then(|body| body.remove("enable_thinking")) {
            let enabled = toggle.as_bool().ok_or_else(|| Failure::new(400, "enable_thinking must be boolean"))?;
            let effort = json!(if enabled { "medium" } else { "none" });
            if native_ollama_responses {
                if value["reasoning"].is_null() {
                    value["reasoning"] = json!({"effort":effort});
                } else if value["reasoning"].is_object() && value["reasoning"]["effort"].is_null() {
                    value["reasoning"]["effort"] = effort;
                }
            } else if value["reasoning_effort"].is_null() {
                value["reasoning_effort"] = effort;
            }
        }
    }
    let conversion = if !native_ollama_responses && u.converts_chat_endpoint(&suffix)
        && (u.chat_only() || (pinned.is_empty() && method == "POST"))
    {
        suffix.trim_start_matches('/')
    } else if u.protocol == "anthropic" && suffix == "/chat/completions" && method == "POST" {
        "chat"
    } else {
        ""
    };
    if conversion == "chat" {
        exchange.bridge_request = json!({"include_usage":value["stream_options"]["include_usage"]});
        value = anthropic_bridge::request(&value)?;
    } else if !conversion.is_empty() {
        let mut reasoning = None;
        if conversion == "responses" {
            reasoning = value.as_object_mut().and_then(|body| body.remove("reasoning"));
        }
        value = bridge::request(&value, conversion)?;
        if let Some(settings) = reasoning.filter(|settings| !settings.is_null()) {
            bridge::fields(&settings, "effort summary")?;
            if !settings["summary"].is_null() && settings["summary"] != "auto" {
                return Err(Failure::new(400, "reasoning summaries require a native Responses upstream"));
            }
            if let Some(effort) = settings.get("effort").filter(|effort| !effort.is_null()) {
                let effort = effort.as_str().ok_or_else(|| Failure::new(400, "reasoning.effort must be text"))?;
                let registry = g.registry.lock().unwrap();
                let control = registry.models.get(&u.id).into_iter().flatten()
                    .find(|model| model.id == native && model.visible(&u, &id))
                    .and_then(|model| model.reasoning_control.as_ref());
                if let Some(control) = control {
                    if let Some(wire) = control.chat_effort(effort)? {
                        value["reasoning_effort"] = json!(wire);
                    }
                } else if !matches!(effort, "none" | "off") {
                    return Err(Failure::new(400, "selected model does not advertise reasoning effort"));
                }
            }
        }
    }
    // Ollama can spend the entire output budget on implicit thinking before writing an answer.
    // Apply the same default after Messages conversion and honor explicit OpenAI/Ollama controls.
    if chat_auto
        && u.protocol == "ollama"
        && ["think", "reasoning", "reasoning_effort"].iter().all(|key| value[*key].is_null())
    {
        value["reasoning_effort"] = json!("none");
    }
    if let Some(approval) = &approval {
        if u.source == "v-scheduler" && !value.is_object() {
            return Err(Failure::new(422, "built-in Ollama inference requires JSON"));
        }
        if approval.policy["completion"] != "synchronous" && !asynchronous {
            return Err(Failure::new(
                503,
                "local permit requires an approved synchronous completion contract",
            ));
        }
        if u.source == "v-voice" {
            if let Some(model) = value["speaker_model"].as_str() {
                let native = model.strip_prefix("v-voice/").unwrap_or(model).to_string();
                value["speaker_model"] = json!(native);
            }
        }
        if !value.is_null() {
            if native_ollama_responses && value["max_output_tokens"].is_null()
                && !approval.policy["limits"]["max_tokens"].is_null()
            {
                value["max_output_tokens"] = approval.policy["limits"]["max_tokens"].clone();
            }
            lease::validate(approval, &u, &mut value, bytes.len())?;
        } else {
            let mut fields = json!({});
            for part in &parts {
                let name = part.name.as_str();
                if !lease::RESOURCE_PARAMETERS.contains(&name)
                    && !["size", "speaker_model"].contains(&name)
                {
                    continue;
                }
                if fields.get(name).is_some() {
                    return Err(Failure::new(422, "duplicate resource parameter"));
                }
                if part.end - part.start > 4096
                    || String::from_utf8_lossy(&part.header).contains("filename=")
                {
                    return Err(Failure::new(
                        422,
                        "resource parameter must be a bounded scalar",
                    ));
                }
                let raw = std::str::from_utf8(&bytes[part.start..part.end])
                    .map_err(|_| Failure::new(422, "invalid resource parameter"))?;
                let raw = if name == "speaker_model" && u.source == "v-voice" {
                    raw.strip_prefix("v-voice/").unwrap_or(raw)
                } else {
                    raw
                };
                fields[name] = json!(raw);
            }
            lease::validate(approval, &u, &mut fields, bytes.len())?;
        }
        if let Some(reference) = usage::url_query(&query, "speaker_model") {
            let native = if u.source == "v-voice" {
                reference.strip_prefix("v-voice/").unwrap_or(&reference)
            } else {
                &reference
            };
            if !strings(&approval.policy["secondary_models"])
                .iter()
                .any(|s| s == native)
            {
                return Err(Failure::new(
                    422,
                    "secondary model resource budget not approved",
                ));
            }
        }
        if residency::native_origin(&u).is_some() {
            exchange._model_guard=crate::modelhub::inference_guard(&native).await.map_err(|e|Failure::new(409,e.to_string()))?;
            value["keep_alive"]=json!(if classifier || managed_ollama_ocr {0} else {g.residency.seconds()});
        }
        let scheduling = queue::scheduling(&headers, &id)?;
        if scheduling.preemptible || scheduling.allow_preemption || scheduling.force_admission { value["keep_alive"] = json!(0); }
        exchange.retained = u.source=="v-scheduler" && value["keep_alive"].as_u64().unwrap_or(0)>0;
        // Retained owned models must hand off their exclusive reservation to
        // concurrent existing clients as well. Only verified identities get
        // bounded automatic waiting; explicit zero keeps immediate admission.
        if exchange.retained && residency::native_origin(&u).is_some()
            && !id.owner.is_empty() && approval.policy["mode"] != "delegated"
            && !headers.contains_key("x-vscheduler-queue-wait-seconds") {
            headers.insert("x-vscheduler-queue-wait-seconds", "30".parse().unwrap());
        }
        // Waiting bodies stay bounded by the input buffer, but do not consume
        // an execution slot: queued background callers must not prevent a new
        // interactive caller from entering the priority queue.
        let queued=headers.get("x-vscheduler-queue-wait-seconds").and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).is_some_and(|v|v>0)
            && !(approval.policy["mode"]=="delegated" && headers.get("x-vscheduler-task-id").and_then(|v|v.to_str().ok()).is_some_and(|v|!v.is_empty()));
        if queued {exchange._slot.take();}
        exchange.lease = Some(
            lease::acquire(
                g.clone(),
                approval,
                &u,
                &native,
                &headers,
                &id,
                asynchronous,
            )
            .await?,
        );
        if let Some(slot)=exchange.lease.as_mut().and_then(|lease|lease.request_slot.take()) {exchange._slot=Some(slot);}
        if u.source == "ollama-node" {
            lease::check_remote_loaded(&g, &u, &native, approval).await?;
        }
    }
    if let Some((backend, image)) = ocr {
        // V-Lens dispatches concrete OCR calls back through the gateway.
        // Limit cascades separately and free the outer inference slot.
        let _cascade = if super::ocr::v_lens_auto(&exchange.u, &exchange.native) {
            let permit = g.v_lens_auto_slots.clone().try_acquire_owned()
                .map_err(|_| Failure::new(429, "V-Lens Auto OCR capacity exhausted"))?;
            exchange._slot.take();
            Some(permit)
        } else {
            None
        };
        let mut response = super::ocr::forward(exchange, &headers, backend, image, managed_ollama_ocr.then_some(value)).await?;
        auto_response_headers(response.headers_mut(), auto_decision.as_ref());
        return Ok(response);
    }
    if conversion != "chat" {
        exchange.bridge_request = bridge::context(&value);
    }
    let adapt_decisions = u.protocol == "openai_decisions" && suffix == "/systemone";
    let actual_suffix = if adapt_decisions {
        "/decisions"
    } else if conversion == "chat" {
        "/messages"
    } else if conversion.is_empty() {
        suffix.as_str()
    } else {
        "/chat/completions"
    };
    if matches!(actual_suffix,"/images/generations"|"/images/edits") && provider_runtime::token_images::supports(&u) {
        if method != axum::http::Method::POST { return Err(Failure::new(405,"POST required")); }
        if let Some(lease)=exchange.lease.as_ref(){lease.begin();}
        exchange.speed_started = Some(Instant::now());
        let response=lease::guard(exchange.lease.as_ref(),provider_runtime::token_images::call(&g,&u,&native,actual_suffix=="/images/edits",value,&bytes,&parts)).await?;
        exchange.status=response.status().as_u16();
        g.registry.lock().unwrap().result(&u.id,response.status().is_success());
        return finish_response(exchange,response,conversion).await;
    }
    let mut rewritten = bytes.to_vec();
    if !parts.is_empty() {
        rewritten = rewrite_multipart(&bytes, &parts, &u, &native)?;
    } else if value.is_object() && (!bytes.is_empty() || !native.is_empty()) {
        if !native.is_empty() {
            value["model"] = json!(native);
        }
        if adapt_decisions {
            value = super::openai_decisions::request(&value)?;
        }
        // Deployed OpenAI servers normally omit usage in SSE unless requested.
        if (u.source == "modelinfer" || u.id.starts_with("registered-modelinfer-"))
            && matches!(actual_suffix, "/chat/completions" | "/completions")
            && value["stream"] == true
            && (value["stream_options"].is_null() || value["stream_options"].is_object())
            && value["stream_options"]["include_usage"].is_null()
        {
            value["stream_options"]["include_usage"] = json!(true);
        }
        rewritten = serde_json::to_vec(&value).unwrap();
    }
    let mut url = format!("{}{}", u.base_url.trim_end_matches('/'), actual_suffix);
    if !query.is_empty() {
        let mut target = reqwest::Url::parse(&format!("{url}?{query}"))
            .map_err(|_| Failure::new(400, "invalid request query"))?;
        if is_query {
            let entries = target
                .query_pairs()
                .map(|(k, v)| {
                    (
                        k.clone().into_owned(),
                        if k == "model" {
                            native.clone()
                        } else if k == "speaker_model" && u.source == "v-voice" {
                            v.strip_prefix("v-voice/").unwrap_or(&v).to_string()
                        } else {
                            v.into_owned()
                        },
                    )
                })
                .collect::<Vec<_>>();
            target.query_pairs_mut().clear().extend_pairs(entries);
        }
        url = target.to_string();
    }
    if is_websocket {
        let mut response = websocket(g, exchange, url, headers, approval, request_parts).await?;
        auto_response_headers(response.headers_mut(), auto_decision.as_ref());
        return Ok(response);
    }
    if ["offline_asr", "image_studio", "async_task", "ml_server"].contains(&u.protocol.as_str()) {
        let mut response = super::adapters::forward(g, exchange, method, headers, suffix, rewritten, value, compute_deployment_id).await?;
        auto_response_headers(response.headers_mut(), auto_decision.as_ref());
        return Ok(response);
    }
    if u.protocol == "pi" {
        if method != axum::http::Method::POST || actual_suffix != "/chat/completions" {
            return Err(Failure::new(400,"native provider supports Chat Completions, Responses and Messages only"));
        }
        if let Some(lease)=exchange.lease.as_ref(){lease.begin();}
        exchange.speed_started = Some(Instant::now());
        let response=lease::guard(exchange.lease.as_ref(),provider_runtime::response(&g,&u,"chat",value)).await?;
        exchange.status=response.status().as_u16();
        g.registry.lock().unwrap().result(&u.id,response.status().is_success());
        if chat_auto && response.status().is_success(){if let Some(decision)=&auto_decision {auto::remember(&g,&id,&headers,decision);}}
        return finish_response(exchange,response,conversion).await;
    }
    if asynchronous {
        exchange.async_job = jobs::prepare(&exchange, url.clone(), &headers)?;
    }
    if method == axum::http::Method::GET {
        if let Some(response) = jobs::cached(&g, &id, &u, &url)? {
            exchange.status = response.status().as_u16();
            return Ok(response);
        }
    }
    let measure_speed = method == axum::http::Method::POST && !asynchronous;
    let mut builder = outgoing(&g, &u, method, url, &headers, exchange.lease.as_ref());
    if is_query {
        // Query-routed audio and business requests retain streaming uploads.
        let remaining = approval
            .as_ref()
            .and_then(|a| a.policy["max_input_bytes"].as_u64())
            .unwrap_or(u64::MAX);
        builder = builder.body(reqwest::Body::wrap_stream(BudgetUpload {
            inner: Box::pin(incoming.take().unwrap().into_data_stream()),
            remaining,
        }));
    } else {
        builder = builder.body(rewritten);
    }
    if let Some(lease) = exchange.lease.as_ref() {
        lease.begin();
    }
    if measure_speed { exchange.speed_started = Some(Instant::now()); }
    let response = match lease::guard(exchange.lease.as_ref(), async {
        builder
            .send()
            .await
            .map_err(|error| Failure::upstream_transport(error, &u.id))
    })
    .await
    {
        Ok(r) => {
            g.registry.lock().unwrap().result(&u.id, true);
            r
        }
        Err(error) => {
            if matches!(error.status, StatusCode::BAD_GATEWAY | StatusCode::GATEWAY_TIMEOUT) {
                g.registry.lock().unwrap().result(&u.id, false);
            }
            exchange.status = error.status.as_u16();
            return Err(error);
        }
    };
    if chat_auto && response.status().is_success() { if let Some(decision)=&auto_decision {auto::remember(&g,&id,&headers,decision);} }
    if adapt_decisions && response.status().is_success() {
        exchange.status = response.status().as_u16();
        let result = lease::guard(exchange.lease.as_ref(), async {
            let value = read_json(response, 64 << 10).await?;
            super::openai_decisions::systemone_response(value)
        }).await;
        if let Err(error) = &result {
            exchange.status = error.status.as_u16();
        }
        complete_lease(&mut exchange, "synchronous_response_completed").await;
        let result = result?;
        exchange.usage = result["usage"].clone();
        let mut out = axum::Json(result).into_response();
        if let Ok(value) = u.id.parse() {
            out.headers_mut().insert("x-vrouter-upstream", value);
        }
        return Ok(out);
    }
    finish_response(exchange, response, conversion).await
}
fn auto_response_headers(headers: &mut HeaderMap, decision: Option<&auto::Decision>) {
    if let Some(decision) = decision {
        headers.insert("x-vrouter-routing", "auto".parse().unwrap());
        if let Ok(value) = decision.resolved_model.parse() {
            headers.insert("x-vscheduler-auto-model", value);
        }
        if let Ok(value) = decision.id.parse() {
            headers.insert("x-vscheduler-auto-decision-id", value);
        }
    }
}

pub(super) async fn finish_response(
    mut exchange: Exchange,
    response: reqwest::Response,
    conversion: &str,
) -> Api<Response> {
    exchange.status = response.status().as_u16();
    let mut headers = clean_headers(response.headers());
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if exchange.u.protocol == "video_structure" {
        headers.insert(
            "x-vrouter-service",
            exchange
                .u
                .id
                .parse()
                .map_err(|_| Failure::new(502, "invalid service identifier"))?,
        );
    }
    headers.insert(
        "x-vrouter-upstream",
        exchange
            .u
            .id
            .parse()
            .map_err(|_| Failure::new(502, "invalid upstream identifier"))?,
    );
    headers.insert("x-vrouter-routing", "least-inflight".parse().unwrap());
    headers.insert("x-vscheduler-upstream-responded", axum::http::HeaderValue::from_static("true"));
    if let Some(decision)=&exchange.auto_decision {
        headers.insert("x-vrouter-routing","auto".parse().unwrap());
        if let Ok(value)=text(decision,"resolved_model").parse() {headers.insert("x-vscheduler-auto-model",value);}
        if let Ok(value)=text(decision,"id").parse() {headers.insert("x-vscheduler-auto-decision-id",value);}
    }
    if content_type.contains("text/event-stream") {
        exchange.stream = true;
        exchange.buffer.take();
        let decoder = bridge::Stream::new(
            if status.is_success() { conversion } else { "" },
            &exchange.native,
        )
        .with_request(exchange.bridge_request.clone());
        let renewal = renewal_watch(&exchange);
        let stream = ResponseStream {
            completion: None,
            finished: false,
            renewal,
            inner: Box::pin(response.bytes_stream()),
            exchange: Some(exchange),
            decoder,
            sse: true,
        };
        let mut out = Response::new(Body::from_stream(stream));
        *out.status_mut() = status;
        *out.headers_mut() = headers;
        return Ok(out);
    }
    if !conversion.is_empty() && status.is_success() {
        let bytes = lease::guard(exchange.lease.as_ref(), read_limited(response, 32 << 20)).await?;
        if bytes.len() > 32 << 20 {
            return Err(Failure::new(502, "upstream response exceeds 32 MiB"));
        }
        complete_lease(&mut exchange,"synchronous_response_completed").await;
        let mut chat: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Failure::new(502, "upstream returned invalid chat JSON"))?;
        if conversion == "chat" {
            let chat = anthropic_bridge::response(&chat, &exchange.native)?;
            exchange.usage = chat["usage"].clone();
            let mut out = axum::Json(chat).into_response();
            out.headers_mut().extend(headers);
            return Ok(out);
        }
        bridge::validate_response(&chat)?;
        chat["model"] = json!(exchange.native);
        exchange.usage = chat["usage"].clone();
        let mut out = axum::Json(bridge::response(
            &chat,
            conversion,
            &exchange.bridge_request,
        ))
        .into_response();
        out.headers_mut().extend(headers);
        return Ok(out);
    }
    if content_type.contains("json") {
        let bytes = lease::guard(exchange.lease.as_ref(), read_limited(response, 32 << 20)).await?;
        if bytes.len() > 32 << 20 {
            return Err(Failure::new(502, "upstream response exceeds 32 MiB"));
        }
        let asynchronous = exchange.async_job.is_some();
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            exchange.usage = value["usage"].clone();
            record_owner(&exchange, &value);
            if status.is_success() {
                let job = exchange.async_job.take();
                jobs::receipt(&mut exchange, job, &value).await?;
            }
        } else if asynchronous && status.is_success() {
            return Err(Failure::new(503, "async receipt is invalid"));
        }
        if !asynchronous {
            complete_lease(&mut exchange,"synchronous_response_completed").await;
        }
        let mut out = Response::new(Body::from(bytes));
        *out.status_mut() = status;
        *out.headers_mut() = headers;
        return Ok(out);
    }
    exchange.buffer.take();
    let decoder = bridge::Stream::new("", &exchange.native);
    let renewal = renewal_watch(&exchange);
    let stream = ResponseStream {
        completion: None,
        finished: false,
        renewal,
        inner: Box::pin(response.bytes_stream()),
        exchange: Some(exchange),
        decoder,
        sse: false,
    };
    let mut out = Response::new(Body::from_stream(stream));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    Ok(out)
}
pub(super) async fn complete_lease(exchange: &mut Exchange, evidence: &'static str) {
    if let Some(lease) = exchange.lease.take() {
        residency::complete(
            exchange.g.clone(),
            exchange.u.clone(),
            exchange.native.clone(),
            exchange.status,
            exchange.retained,
            lease,
            evidence,
        )
        .await;
    }
}
fn renewal_watch(
    exchange: &Exchange,
) -> Option<Pin<Box<dyn std::future::Future<Output = ()> + Send>>> {
    exchange.lease.as_ref().map(|lease| {
        let mut failed = lease.failed.clone();
        Box::pin(async move {
            loop {
                let current = *failed.borrow();
                if current {
                    break;
                }
                if failed.changed().await.is_err() {
                    break;
                }
            }
        }) as Pin<Box<dyn std::future::Future<Output = ()> + Send>>
    })
}
struct ResponseStream {
    completion: Option<Pin<Box<dyn std::future::Future<Output = Bytes> + Send>>>,
    finished: bool,
    renewal: Option<Pin<Box<dyn std::future::Future<Output = ()> + Send>>>,
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    exchange: Option<Exchange>,
    decoder: bridge::Stream,
    sse: bool,
}
impl Stream for ResponseStream {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(completion) = self.completion.as_mut() {
            match completion.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(bytes) => {
                    self.completion = None;
                    if !bytes.is_empty() {
                        return Poll::Ready(Some(Ok(bytes)));
                    }
                }
            }
        }
        if self.finished {
            return Poll::Ready(None);
        }
        if self.decoder.failed {
            self.exchange.take();
            return Poll::Ready(None);
        }
        if self
            .renewal
            .as_mut()
            .is_some_and(|future| future.as_mut().poll(cx).is_ready())
        {
            self.renewal = None;
            self.exchange.take();
            return Poll::Ready(Some(Err(std::io::Error::other(
                "scheduler lease renewal failed",
            ))));
        }
        if let Some(lease) = self.exchange.as_ref().and_then(|e| e.lease.as_ref()) {
            if *lease.failed.borrow() {
                self.exchange.take();
                return Poll::Ready(Some(Err(std::io::Error::other(
                    "scheduler lease renewal failed",
                ))));
            }
        }
        loop {
            match self.inner.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    if !self.sse {
                        return Poll::Ready(Some(Ok(bytes)));
                    }
                    let output = match self.decoder.feed(&bytes) {
                        Ok(v) => v,
                        Err(_) => {
                            self.exchange.take();
                            return Poll::Ready(Some(Err(std::io::Error::other(
                                "invalid upstream SSE frame",
                            ))));
                        }
                    };
                    let terminal = self.decoder.terminal;
                    let usage = self.decoder.usage.clone();
                    if let Some(mut exchange) = self.exchange.take() {
                        exchange.measure_output(&self.decoder);
                        self.exchange = Some(exchange);
                    }
                    if terminal {
                        self.renewal = None;
                    }
                    if let Some(exchange) = self.exchange.as_mut() {
                        exchange.usage = usage;
                        if terminal {
                            if let Some(lease) = exchange.lease.take() {
                                let (g,u,model,status,retained)=(exchange.g.clone(),exchange.u.clone(),exchange.native.clone(),exchange.status,exchange.retained);
                                self.completion = Some(Box::pin(async move {
                                    residency::complete(g,u,model,status,retained,lease,"upstream_sse_terminal_received").await;
                                    Bytes::from(output)
                                }));
                                return self.poll_next(cx);
                            }
                        }
                    }
                    if !output.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(output))));
                    }
                }
                Poll::Ready(Some(Err(_))) => {
                    self.exchange.take();
                    return Poll::Ready(Some(Err(std::io::Error::other("upstream stream failed"))));
                }
                Poll::Ready(None) => {
                    self.renewal = None;
                    let sse = self.sse;
                    let final_events = if sse { self.decoder.eof() } else { vec![] };
                    let terminal = self.decoder.terminal;
                    if let Some(mut exchange) = self.exchange.take() {
                        if sse {
                            exchange.usage = self.decoder.usage.clone();
                            exchange.measure_output(&self.decoder);
                        }
                        if !sse || terminal {
                            if let Some(lease) = exchange.lease.take() {
                                self.finished = true;
                                self.completion = Some(Box::pin(async move {
                                    residency::complete(exchange.g.clone(),exchange.u.clone(),exchange.native.clone(),exchange.status,exchange.retained,lease,"synchronous_response_completed").await;
                                    Bytes::from(final_events)
                                }));
                                return self.poll_next(cx);
                            }
                        }
                    }
                    if !final_events.is_empty() {
                        return Poll::Ready(Some(Ok(Bytes::from(final_events))));
                    }
                    return Poll::Ready(None);
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}
async fn websocket(
    g: Arc<Gateway>,
    mut exchange: Exchange,
    url: String,
    headers: HeaderMap,
    approval: Option<lease::Approval>,
    mut parts: axum::http::request::Parts,
) -> Api<Response> {
    use axum::extract::{
        FromRequestParts,
        ws::{Message as DownMessage, WebSocketUpgrade},
    };
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::{Message as UpMessage, client::IntoClientRequest};
    if approval
        .as_ref()
        .is_some_and(|a| a.policy["websocket_completion"] != "server_close")
    {
        return Err(Failure::new(
            503,
            "WebSocket requires an approved server-close completion contract",
        ));
    }
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .map_err(|_| Failure::new(400, "invalid WebSocket upgrade request"))?;
    let url = url
        .replacen("http://", "ws://", 1)
        .replacen("https://", "wss://", 1);
    let mut outgoing = url
        .into_client_request()
        .map_err(|_| Failure::new(400, "invalid WebSocket upstream URL"))?;
    for (name, value) in clean_headers(&headers) {
        if let Some(name) = name {
            if !name.as_str().starts_with("sec-websocket-")
                || name.as_str() == "sec-websocket-protocol"
            {
                outgoing.headers_mut().insert(name, value);
            }
        }
    }
    if !exchange.u.api_key.is_empty() {
        outgoing.headers_mut().insert(
            "authorization",
            format!("Bearer {}", exchange.u.api_key).parse().unwrap(),
        );
    }
    if let Some(lease) = exchange.lease.as_ref() {
        outgoing
            .headers_mut()
            .insert("x-vscheduler-permit-id", lease.id.parse().unwrap());
        outgoing
            .headers_mut()
            .insert("x-vscheduler-execution-token", lease.proof.parse().unwrap());
        outgoing
            .headers_mut()
            .insert("x-vscheduler-executor-id", lease.executor.parse().unwrap());
    }
    if let Some(lease) = exchange.lease.as_ref() {
        lease.begin();
    }
    let (upstream, handshake) = match lease::guard(exchange.lease.as_ref(), async {
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio_tungstenite::connect_async(outgoing),
        )
        .await
        .map_err(|_| Failure::new(502, "upstream WebSocket upgrade timed out"))?
        .map_err(|_| Failure::new(502, "upstream WebSocket upgrade failed"))
    })
    .await
    {
        Ok(value) => value,
        Err(error) => {
            if error.status == StatusCode::BAD_GATEWAY {
                g.registry.lock().unwrap().result(&exchange.u.id, false);
            }
            return Err(error);
        }
    };
    let upgrade = if let Some(selected) = handshake
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
    {
        upgrade.protocols([selected.to_owned()])
    } else {
        upgrade
    };
    exchange.status = 101;
    exchange.buffer.take();
    g.registry.lock().unwrap().result(&exchange.u.id, true);
    let maximum = approval
        .as_ref()
        .and_then(|a| a.policy["max_input_bytes"].as_u64())
        .unwrap_or(u64::MAX);
    Ok(upgrade.on_upgrade(move|mut downstream|async move{
        let(mut upstream_tx,mut upstream_rx)=upstream.split();let mut uploaded=0u64;let mut closing=false;let mut close_deadline=std::pin::pin!(tokio::time::sleep(Duration::from_secs(5)));
        loop{if exchange.lease.as_ref().is_some_and(|lease|*lease.failed.borrow()){break;}tokio::select!{
            frame=downstream.recv(),if !closing=>{
                let Some(Ok(frame))=frame else{break;};
                let frame=match frame{DownMessage::Text(t)=>{uploaded+=t.len()as u64;UpMessage::Text(t.as_str().into())},DownMessage::Binary(b)=>{uploaded+=b.len()as u64;UpMessage::Binary(b)},DownMessage::Ping(b)=>UpMessage::Ping(b),DownMessage::Pong(b)=>UpMessage::Pong(b),DownMessage::Close(c)=>{closing=true;close_deadline.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(5));UpMessage::Close(c.map(|c|tokio_tungstenite::tungstenite::protocol::CloseFrame{code:c.code.into(),reason:c.reason.as_str().into()}))}};
                if uploaded>maximum{let _=downstream.send(DownMessage::Close(Some(axum::extract::ws::CloseFrame{code:4422,reason:"input exceeds approved byte budget".into()}))).await;break;}if upstream_tx.send(frame).await.is_err(){break;}
            },
            frame=upstream_rx.next()=>{
                let Some(Ok(frame))=frame else{break;};
                let frame=match frame{UpMessage::Text(t)=>DownMessage::Text(t.as_str().into()),UpMessage::Binary(b)=>DownMessage::Binary(b),UpMessage::Ping(b)=>DownMessage::Ping(b),UpMessage::Pong(b)=>DownMessage::Pong(b),UpMessage::Close(c)=>{if let Some(lease)=exchange.lease.as_mut(){lease.complete("websocket_server_close_received");lease.release_confirmed("websocket_server_close_received").await;}let _=downstream.send(DownMessage::Close(c.map(|c|axum::extract::ws::CloseFrame{code:c.code.into(),reason:c.reason.as_str().into()}))).await;break;},UpMessage::Frame(_)=>continue};
                if downstream.send(frame).await.is_err(){break;}
            },
            _=&mut close_deadline,if closing=>break,
            _=tokio::time::sleep(Duration::from_secs(1))=>{if exchange.lease.as_ref().is_some_and(|l|*l.failed.borrow()){break;}},
        }}
        drop(exchange);
    }))
}

struct BudgetUpload {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, axum::Error>> + Send>>,
    remaining: u64,
}
impl Stream for BudgetUpload {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                if chunk.len() as u64 > self.remaining {
                    self.remaining = 0;
                    Poll::Ready(Some(Err(std::io::Error::other(
                        "approved model input budget exceeded",
                    ))))
                } else {
                    self.remaining -= chunk.len() as u64;
                    Poll::Ready(Some(Ok(chunk)))
                }
            }
            Poll::Ready(Some(Err(_))) => {
                Poll::Ready(Some(Err(std::io::Error::other("input upload failed"))))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}
