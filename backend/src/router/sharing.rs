//! One VOS service per opted-in route. No Console credentials or upstream
//! secrets are forwarded. A service key is process-local and scoped to one row.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Share {
    target: String,
    upstream: String,
    qualified: String,
    name: String,
    client: String,
    uuid: String,
    device: String,
    enabled: bool,
    paths: Vec<String>,
    kind: String,
    protocols: Vec<String>,
    #[serde(skip)]
    secret: String,
    #[serde(skip)]
    status: String,
    #[serde(skip)]
    ready_until: Option<std::time::Instant>,
}
pub(super) type Shares = BTreeMap<String, Share>;
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
fn port() -> u16 {
    env("V_ROUTER_HOST_PORT", "22888").parse().unwrap_or(22888)
}
fn target(m: &Value) -> String {
    let u = text(m, "upstream_id");
    let u = if u.starts_with("registered-modelinfer-") {
        &u[11..]
    } else {
        u
    };
    format!("{u}/{}", text(m, "qualified"))
}
fn contract(m: &Value) -> (Vec<String>, String, Vec<String>) {
    let mut paths = Vec::new();
    let mut protocols = Vec::new();
    let mut kind = "";
    let caps = strings(&m["capabilities"]);
    for endpoint in strings(&m["endpoints"]) {
        let ep = registry::endpoint(&endpoint);
        let (path, ty, protocol) = match ep.as_str() {
            "chat_completions" => ("chat/completions", "chat_text", "openai.chat"),
            "responses/compact" => ("responses/compact", "chat_text", "openai.responses"),
            "responses" => ("responses", "chat_text", "openai.responses"),
            "messages" => ("messages", "chat_text", "anthropic.messages"),
            "embeddings" => ("embeddings", "embedding", "openai.embeddings"),
            "rerank" => ("rerank", "rerank", "rerank"),
            "images/generations" => ("images/generations", "image_generation", "openai.images"),
            "images/edits" => ("images/edits", "image_edit", "openai.images"),
            "videos/generations" => ("videos/generations", "video_generation", "openai.videos"),
            "audio/speech" => ("audio/speech", "audio_speech", "openai.audio"),
            "audio/transcriptions" => (
                "audio/transcriptions",
                "audio_transcription",
                "openai.audio",
            ),
            "realtime" => ("realtime", "realtime", "realtime"),
            "ocr"
            | "ml/predictions"
            | "ml/video/structure"
            | "audio/music/generations"
            | "audio/speakers/identify"
            | "audio/speakers/verify"
            | "moderations"
            | "images/variations"
            | "audio/translations"
            | "completions"
            | "decisions"
            | "systemone"
            | "audio/streaming/transcriptions" => (ep.as_str(), "", ""),
            _ => continue,
        };
        if kind.is_empty() || matches!(ty, "chat_text" | "image_generation") {
            kind = ty;
        }
        if !protocol.is_empty() && !protocols.iter().any(|p| p == protocol) {
            protocols.push(protocol.to_string());
        }
        paths.push(format!("/v1/{path}"));
    }
    if kind == "chat_text" {
        if caps.iter().any(|c| c == "vision") {
            kind = "chat_vision";
        } else if caps.iter().any(|c| c == "audio_input") {
            kind = "chat_audio";
        }
    }
    (paths, kind.into(), protocols)
}
impl Share {
    fn model(&self) -> String {
        let s = &self.qualified;
        if s.len() <= 128
            && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        {
            s.clone()
        } else {
            format!("model-{}", self.client)
        }
    }
    fn resolve(&self, r: &Registry) -> Option<String> {
        if self.qualified == "auto"
            || voice_catalog::is_alias(&self.qualified)
            || image_catalog::parse_alias(&self.qualified).is_some()
        {
            Some(String::new())
        } else {
            r.upstreams
                .values()
                .find(|u| {
                    let target_upstream = if u.is_modelinfer() {
                        u.id.strip_prefix("registered-").unwrap_or(&u.id)
                    } else {
                        &u.id
                    };
                    u.live()
                        && format!("{target_upstream}/{}", self.qualified) == self.target
                        && r.model_by_id(u, &self.qualified, &Identity::default())
                            .is_some_and(|m| {
                                m.visibility.as_deref().unwrap_or(&u.visibility) != "private"
                            })
                })
                .map(|u| u.id.clone())
        }
    }
    fn active(&self) -> bool {
        self.enabled
            && self
                .ready_until
                .is_some_and(|t| t > std::time::Instant::now())
    }
    fn view(&self) -> Value {
        let host = if [&self.device, &self.uuid]
            .iter()
            .any(|id| id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        {
            String::new()
        } else {
            format!("{}.{}.svc.vos.internal", self.uuid, self.device)
        };
        json!({"target":self.target,"name":self.name,"qualified":self.qualified,"enabled":self.enabled,
            "status":if !self.enabled{"removing"}else if self.active(){"active"}else if self.status.is_empty()||self.status=="active"{"pending"}else{&self.status},
            "service_id":if host.is_empty(){String::new()}else{format!("{}:{}",self.device,self.uuid)},
            "console":{"discovery":"/api/services","proxy_field":"proxy-url","proxy_auth":"Proxy-Authorization: Bearer $CONSOLE_PAT","service_auth":"Authorization: Bearer $SERVICE_KEY","key_field":"config.api-key","probe":if host.is_empty(){String::new()}else{format!("http://{host}:{}/vos-model/v1/models",port())}},
            "host":host,"port":port(),"base_url":"/vos-model","model":self.model(),"paths":self.paths,"type":self.kind,"protocols":self.protocols})
    }
    fn config(&self) -> Value {
        let mut c = json!({"base-url":"/vos-model","api-key":self.secret});
        if self.kind.is_empty() {
            c["paths"] = json!(self.paths);
            c["model"] = json!(self.model());
        } else {
            c["models"] = json!([{"id":self.model(),"display-name":self.qualified,"type":self.kind,"protocols":self.protocols,
            "modalities":match self.kind.as_str(){"chat_vision"|"image_edit"=>vec!["text","image"],"chat_audio"|"audio_transcription"=>vec!["audio"],_=>vec!["text"]}}]);
        }
        c
    }
    fn declaration(&self) -> Value {
        json!({"version":"v1.0.0","name":format!("V-Scheduler · {}",self.qualified.chars().take(90).collect::<String>()),
        "config":self.config(),"endpoints":[{"name":"api","protocol":"tcp","port":port(),"target-host":"127.0.0.1"}],"lease":{"ttl-seconds":120}})
    }
}
// Inspect only the authenticated user's binding. Never request the device-wide
// account list, expose the token pool, or trust account names in a PUT body.
fn binding_view(id: &Identity, detail: &Value) -> Value {
    let username = id.username.trim();
    let builtin = username.eq_ignore_ascii_case("admin") || id.owner.eq_ignore_ascii_case("admin");
    let verified = detail["code"] == 0
        && !username.is_empty()
        && (detail["data"]["username"] == username
            || (detail["data"]["username"].is_null() && detail["data"]["user_id"] == id.owner))
        && (detail["data"]["user_id"] == id.owner || id.owner == username);
    let d = &detail["data"];
    let bound = verified && d["bound"] == true;
    let account = if bound {
        ["casdoor_name", "casdoor_email"]
            .iter()
            .map(|k| text(d, k).trim())
            .find(|v| !v.is_empty())
            .unwrap_or("")
    } else {
        ""
    };
    let status = if builtin || (verified && d["username"] == "admin") {
        "builtin_admin"
    } else if !verified {
        "unavailable"
    } else if d["bound"] == false {
        "unbound"
    } else if account.is_empty() {
        "unavailable"
    } else if d["token_state"] == "expired" {
        "expired"
    } else if !matches!(d["token_state"].as_str(), Some("ok" | "degraded")) {
        "unavailable"
    } else if !id.admin {
        "admin_required"
    } else {
        "bound"
    };
    json!({"username":username,"account":account,"status":status,"can_enable":status=="bound" && id.admin && id.vos_user && id.api_key_id.is_none()})
}
pub(super) async fn binding(g: &Gateway, id: &Identity, h: &HeaderMap) -> Value {
    if !id.vos_user || id.api_key_id.is_some() {
        return Value::Null;
    }
    let fallback = binding_view(id, &Value::Null);
    if fallback["status"] == "builtin_admin" {
        return fallback;
    }
    let Some(token) = crate::identity::bearer(h) else {
        return fallback;
    };
    let Some(url) = auth::userinfo()
        .and_then(|s| reqwest::Url::parse(&s).ok())
        .and_then(|u| u.join("/v1000/me/detail").ok())
    else {
        return fallback;
    };
    let Ok(response) = g
        .client
        .get(url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(3))
        .send()
        .await
    else {
        return fallback;
    };
    if !response.status().is_success() {
        return fallback;
    }
    match read_json(response, 1 << 20).await {
        Ok(v) => binding_view(id, &v),
        Err(_) => fallback,
    }
}
pub(super) fn decorate(r: &Registry, rows: &mut [Value]) -> Vec<Value> {
    for row in rows.iter_mut().filter(|m| m["kind"] != "service") {
        let key = target(row);
        row["vos_target"] = json!(key);
        row["vos_shared"] = json!(r.shares.get(&key).is_some_and(|s| s.enabled));
        row["vos_standard"] = json!(!contract(row).1.is_empty());
    }
    r.shares.values().map(Share::view).collect()
}
pub(super) async fn change(
    g: &Arc<Gateway>,
    id: &Identity,
    h: &HeaderMap,
    p: &Value,
) -> Api<Response> {
    if !id.admin || !id.vos_user || id.api_key_id.is_some() {
        return Err(Failure::new(403, "VOS administrator required"));
    }
    let enabled = p["vos_shared"]
        .as_bool()
        .ok_or_else(|| Failure::new(400, "vos_shared must be boolean"))?;
    let key = text(p, "model_id");
    if enabled {
        let b = binding(g, id, h).await;
        if b["can_enable"] != true {
            let reason = text(&b, "status");
            return Err(Failure::new(
                if reason == "unavailable" { 503 } else { 403 },
                format!("VOS sharing blocked: {reason}"),
            ));
        }
    }
    let extra = if enabled {
        let (mut a, b) = tokio::join!(
            voice_catalog::models(g, id, h),
            image_catalog::models(g, id, h)
        );
        a.extend(b);
        a
    } else {
        vec![]
    };
    let mut r = g.registry.lock().unwrap();
    let mut s = r.shares.get(key).cloned().unwrap_or_default();
    if enabled {
        let row = manage::model_views(g, &r, id)
            .into_iter()
            .chain(extra)
            .find(|m| m["kind"] != "service" && target(m) == key)
            .ok_or_else(|| Failure::new(404, "model unavailable"))?;
        if row["effective_visibility"] == "private" {
            return Err(Failure::new(
                403,
                "Make this model public locally before sharing",
            ));
        }
        let (paths, kind, protocols) = contract(&row);
        if paths.is_empty() {
            return Err(Failure::new(400, "No supported model endpoint"));
        }
        s.paths = paths;
        s.protocols = protocols;
        s.kind = kind;
        s.upstream = text(&row, "upstream_id").into();
        s.qualified = text(&row, "qualified").into();
        s.name = text(&row, "upstream_name").into();
        s.target = key.into();
        if s.client.is_empty() {
            s.client = Uuid::new_v4().to_string();
        }
    } else if s.client.is_empty() {
        return Ok(axum::Json(json!({"enabled":false})).into_response());
    }
    s.enabled = enabled;
    s.status.clear();
    s.ready_until = None;
    s.secret.clear();
    let old = r.shares.insert(key.into(), s.clone());
    if r.persist(&g.state_path).is_err() {
        r.shares.remove(key);
        if let Some(old) = old {
            r.shares.insert(key.into(), old);
        }
        return Err(Failure::new(500, "Cannot save model share"));
    }
    WAKE.notify_one();
    Ok(axum::Json(s.view()).into_response())
}

async fn call(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    op: &str,
    body: Value,
) -> Result<Value, i64> {
    let v = client
        .post(format!("{base}/v1000/service/{op}"))
        .bearer_auth(token)
        .json(&body)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| -1i64)?
        .json::<Value>()
        .await
        .map_err(|_| -1i64)?;
    match v["code"].as_i64() {
        Some(0) => Ok(v["data"].clone()),
        n => Err(n.unwrap_or(-1)),
    }
}
async fn reconcile(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    s: &mut Share,
) -> Result<(), i64> {
    if !s.enabled {
        if s.uuid.is_empty() {
            return Ok(());
        }
        return match call(client, base, token, "delete", json!({"uuid":s.uuid})).await {
            Ok(_) | Err(10392) => Ok(()),
            Err(e) => Err(e),
        };
    }
    let refresh = s.secret.is_empty() || s.status != "active";
    if s.secret.is_empty() {
        s.secret = format!(
            "vs-svc-{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
    }
    if s.uuid.is_empty() {
        let mut request = s.declaration();
        request["client-key"] = json!(s.client);
        request["kind"] = json!(if s.kind.is_empty() {
            "com.ictrek.v-scheduler-model"
        } else {
            "com.ictrek.model-inference"
        });
        let data = call(client, base, token, "register", request).await?;
        s.uuid = text(&data, "uuid").into();
        s.device = text(&data, "device-id").into();
        if s.uuid.is_empty() || s.device.is_empty() {
            return Err(-1);
        }
        if data["config"] == s.config()
            && data["status"] == "active"
            && data["endpoints"] == s.declaration()["endpoints"]
        {
            return Ok(());
        }
    }
    let data = call(
        client,
        base,
        token,
        "heartbeat",
        json!({"uuids":[s.uuid],"ttl-seconds":120}),
    )
    .await?;
    let item = &data["items"][0];
    if item["code"] == 10392 {
        s.uuid.clear();
        s.device.clear();
        return Err(10392);
    }
    if item["uuid"] != s.uuid || item["status"] != "active" {
        return Err(item["code"].as_i64().unwrap_or(-1));
    }
    if refresh {
        let mut request = s.declaration();
        request["uuid"] = json!(s.uuid);
        call(client, base, token, "update", request).await?;
    }
    Ok(())
}
pub(super) fn start(g: Arc<Gateway>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let mut shares = g.registry.lock().unwrap().shares.clone();
            {
                let mut r = g.registry.lock().unwrap();
                shares.retain(|key, s| {
                    if s.enabled && s.resolve(&r).is_none() {
                        if let Some(v) = r.shares.get_mut(key) {
                            v.status = "offline".into();
                            v.ready_until = None;
                        }
                        return false;
                    }
                    true
                });
            }
            if !shares.is_empty()
                && let (Some(base), Some(token)) =
                    (crate::identity::base(), crate::modelinfer::context_token())
            {
                use futures_util::{StreamExt, stream};
                stream::iter(shares)
                    .for_each_concurrent(8, |(key, mut s)| {
                        let (g, base, token) = (&g, &base, &token);
                        async move {
                            let old = (s.uuid.clone(), s.secret.clone(), s.enabled);
                            let result = reconcile(&g.client, base, token, &mut s).await;
                            let mut r = g.registry.lock().unwrap();
                            if !r.shares.get(&key).is_some_and(|v| {
                                v.client == s.client && v.enabled == old.2 && v.secret == old.1
                            }) {
                                // A disable may race the first registration. Retain its UUID for deletion.
                                if let Some(v) = r.shares.get_mut(&key)
                                    && v.client == s.client
                                    && !v.enabled
                                    && !s.uuid.is_empty()
                                {
                                    v.uuid = s.uuid;
                                    v.device = s.device;
                                    let _ = r.persist(&g.state_path);
                                    WAKE.notify_one();
                                }
                                return;
                            }
                            let save = old.0 != s.uuid || !s.enabled;
                            if !s.enabled && result.is_ok() {
                                r.shares.remove(&key);
                            } else {
                                match result {
                                    Ok(()) => {
                                        s.status = "active".into();
                                        s.ready_until = Some(
                                            std::time::Instant::now() + Duration::from_secs(115),
                                        );
                                    }
                                    Err(code) => {
                                        s.status = format!("error:{code}");
                                        s.ready_until = None;
                                    }
                                }
                                r.shares.insert(key, s);
                            }
                            if save && r.persist(&g.state_path).is_err() {
                                eprintln!("VOS service state persistence failed");
                            }
                        }
                    })
                    .await;
            }
            tokio::select! {_=WAKE.notified()=>{},_=tokio::time::sleep(Duration::from_secs(35))=>{}}
        }
    })
}

#[derive(Clone)]
pub(super) struct Scope {
    pub external: String,
    pub qualified: String,
}
pub(super) async fn forward(g: Arc<Gateway>, mut req: Request) -> Api<Response> {
    let bearer = req
        .headers()
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Failure::new(401, "Service key required"))?;
    let (s, upstream) = {
        let r = g.registry.lock().unwrap();
        let s = r
            .shares
            .values()
            .find(|s| s.active() && s.secret == bearer)
            .ok_or_else(|| Failure::new(401, "Service unavailable"))?;
        let upstream = s
            .resolve(&r)
            .ok_or_else(|| Failure::new(503, "Shared model offline"))?;
        (s.clone(), upstream)
    };
    let path = req
        .uri()
        .path()
        .strip_prefix("/vos-model")
        .unwrap_or("")
        .to_owned();
    if path == "/v1/models" && req.method() == "GET" {
        return Ok(axum::Json(json!({"object":"list","data":[{"id":s.model(),"object":"model","owned_by":"v-scheduler"}]})).into_response());
    }
    if req.method() != "POST" || !s.paths.contains(&path) || req.uri().query().is_some() {
        return Err(Failure::new(403, "Endpoint not shared"));
    }
    *req.uri_mut() = path
        .parse()
        .map_err(|_| Failure::new(400, "Invalid path"))?;
    let mut headers = HeaderMap::new();
    for key in ["content-type", "accept", "anthropic-version"] {
        if let Some(v) = req.headers().get(key) {
            headers.insert(key, v.clone());
        }
    }
    if !upstream.is_empty() {
        headers.insert(
            "x-vrouter-upstream",
            upstream
                .parse()
                .map_err(|_| Failure::new(400, "Invalid upstream"))?,
        );
    }
    *req.headers_mut() = headers;
    req.extensions_mut().insert(Scope {
        external: s.model(),
        qualified: s.qualified.clone(),
    });
    let id = Identity {
        owner: format!("vos-service:{}", s.client),
        api_key_id: Some(s.client),
        ..Default::default()
    };
    proxy::handle(g, id, req).await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bound_non_builtin_administrators_can_share() {
        let mut id = Identity {
            username: "alice".into(),
            owner: "42".into(),
            admin: true,
            vos_user: true,
            ..Default::default()
        };
        let mut d = json!({"code":0,"data":{"user_id":"42","username":"alice","bound":true,"casdoor_name":"console-alice","token_state":"ok","extra":"sensitive"}});
        let v = binding_view(&id, &d);
        assert_eq!(v["can_enable"], true);
        assert_eq!(v["account"], "console-alice");
        assert!(!v.to_string().contains("sensitive"));
        id.admin = false;
        assert_eq!(binding_view(&id, &d)["status"], "admin_required");
        id.admin = true;
        d["data"]["token_state"] = json!("expired");
        assert_eq!(binding_view(&id, &d)["status"], "expired");
        d["data"]["bound"] = json!(false);
        assert_eq!(binding_view(&id, &d)["status"], "unbound");
        assert_eq!(binding_view(&id, &d)["account"], "");
        d["data"]["user_id"] = json!("other");
        assert_eq!(binding_view(&id, &d)["status"], "unavailable");
        id.username = "admin".into();
        assert_eq!(binding_view(&id, &d)["status"], "builtin_admin");
    }
    #[test]
    fn protocol_map_and_isolation() {
        for (path, kind) in [
            ("chat_completions", "chat_text"),
            ("embeddings", "embedding"),
            ("rerank", "rerank"),
            ("images/generations", "image_generation"),
            ("images/edits", "image_edit"),
            ("audio/speech", "audio_speech"),
            ("audio/transcriptions", "audio_transcription"),
            ("videos/generations", "video_generation"),
            ("ocr", ""),
        ] {
            let (paths, ty, _) = contract(&json!({"endpoints":[path]}));
            assert_eq!(ty, kind);
            assert_eq!(paths.len(), 1);
        }
        let s = Share {
            enabled: true,
            secret: "fixture-private".into(),
            qualified: "modelinfer/m".into(),
            ..Default::default()
        };
        assert!(!s.active());
        assert!(!s.view().to_string().contains("fixture-private"));
        assert!(
            !serde_json::to_string(&s)
                .unwrap()
                .contains("fixture-private")
        );
        assert_eq!(
            target(&json!({"upstream_id":"registered-modelinfer-a","qualified":"modelinfer/q"})),
            "modelinfer-a/modelinfer/q"
        );
    }

    #[tokio::test]
    async fn modelinfer_share_survives_registration_and_discovery() {
        use super::super::tests::{gateway, model, temp, upstream};
        let root = temp();
        let g = gateway(&root, axum::Router::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let app = axum::Router::new().route("/v1/chat/completions",
            axum::routing::post(|axum::Json(v): axum::Json<Value>| async move {
                assert_eq!(v["model"], "echo");
                axum::Json(json!({"model":"echo","choices":[]}))
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let key = "modelinfer-d1/modelinfer/echo";
        for (source, id) in [("modelinfer", "modelinfer-d1"), ("registered", "registered-modelinfer-d1"),
                             ("modelinfer", "modelinfer-d1")] {
            {
                let mut r = g.registry.lock().unwrap();
                let mut u = upstream(id);
                u.source = source.into();
                u.base_url = base.clone();
                u.visibility = "public".into();
                let mut m = model("echo");
                m.endpoints = vec!["chat_completions".into()];
                r.put(u, vec![m]);
                let mut rows = manage::model_views(&g, &r, &Identity::default());
                decorate(&r, &mut rows);
                let mut matches = rows.iter().filter(|row| row["vos_target"] == key);
                let row = matches.next().unwrap();
                assert!(matches.next().is_none());
                assert_eq!(row["vos_shared"], !r.shares.is_empty());
                let (paths, kind, protocols) = contract(row);
                r.shares.entry(key.into()).or_insert_with(|| Share {
                    enabled: true, target: key.into(), qualified: "modelinfer/echo".into(),
                    client: "test".into(), secret: "fixture".into(), paths, kind, protocols,
                    ready_until: Some(std::time::Instant::now() + Duration::from_secs(60)),
                    ..Default::default()
                });
            }
            let request = Request::builder().method("POST").uri("/vos-model/v1/chat/completions")
                .header("authorization", "Bearer fixture").header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"model":"modelinfer/echo","messages":[{"role":"user","content":"hi"}]}"#)).unwrap();
            assert_eq!(forward(g.clone(), request).await.unwrap().status(), 200);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn single_model_service_revokes_locally() {
        use super::super::tests::{gateway, model, temp, upstream};
        let root = temp();
        let g = gateway(&root, axum::Router::new());
        let key = "u/manual/m";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut u = upstream("u");
        u.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(
                |h: HeaderMap, axum::Json(v): axum::Json<Value>| async move {
                    assert!(h.get("authorization").is_none());
                    assert_eq!(v["model"], "m");
                    axum::Json(json!({"model":"m","choices":[]}))
                },
            ),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        {
            let mut r = g.registry.lock().unwrap();
            r.put(u, vec![model("m"), model("other")]);
            r.shares.insert(
                key.into(),
                Share {
                    enabled: true,
                    target: key.into(),
                    qualified: "manual/m".into(),
                    client: "test".into(),
                    secret: "fixture".into(),
                    paths: vec!["/v1/chat/completions".into()],
                    ready_until: Some(std::time::Instant::now() + Duration::from_secs(30)),
                    ..Default::default()
                },
            );
        }
        let probe = || {
            Request::builder()
                .uri("/vos-model/v1/models")
                .header("authorization", "Bearer fixture")
                .body(axum::body::Body::empty())
                .unwrap()
        };
        assert_eq!(forward(g.clone(), probe()).await.unwrap().status(), 200);
        let post = Request::builder()
            .method("POST")
            .uri("/vos-model/v1/chat/completions")
            .header("authorization", "Bearer fixture")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                r#"{"model":"manual/other","messages":[]}"#,
            ))
            .unwrap();
        assert_eq!(forward(g.clone(), post).await.unwrap_err().status, 403);
        let valid = Request::builder()
            .method("POST")
            .uri("/vos-model/v1/chat/completions")
            .header("authorization", "Bearer fixture")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                r#"{"model":"manual/m","messages":[{"role":"user","content":"hi"}]}"#,
            ))
            .unwrap();
        let response = forward(g.clone(), valid).await.unwrap();
        assert_eq!(response.status(), 200);
        server.abort();
        let builtin = Identity {
            admin: true,
            vos_user: true,
            username: "admin".into(),
            ..Default::default()
        };
        let forged = json!({"model_id":key,"vos_shared":true,"can_enable":true,"account":"alice"});
        assert_eq!(
            change(&g, &builtin, &HeaderMap::new(), &forged)
                .await
                .unwrap_err()
                .status,
            403
        );
        let off = json!({"model_id":key,"vos_shared":false});
        assert_eq!(
            change(&g, &Identity::default(), &HeaderMap::new(), &off)
                .await
                .unwrap_err()
                .status,
            403
        );
        let admin = Identity {
            admin: true,
            vos_user: true,
            ..Default::default()
        };
        assert_eq!(
            change(&g, &admin, &HeaderMap::new(), &off)
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(forward(g.clone(), probe()).await.unwrap_err().status, 401);
        std::fs::remove_dir_all(root).unwrap();
    }
}
