use super::*;
use axum::body::Bytes;
use axum::{Json, routing::post};
use futures_util::StreamExt;
use std::collections::BTreeMap;
#[tokio::test]
async fn vos_gateway_administrator_requires_server_verified_enabled_role() {
    for (status, value, expected) in [
        (200, json!({"code":0,"data":{"id":"admin-id","role_code":"system_admin","enable":1,"delete":0}}), true),
        (200, json!({"code":0,"data":{"id":"user-id","role_code":"user","enable":1,"delete":0}}), false),
        (200, json!({"code":0,"data":{"id":"admin-id","role_code":"system_admin","enable":0,"delete":0}}), false),
        (200, json!({"code":0,"data":{"id":"admin-id","role_code":"system_admin","enable":1,"delete":1}}), false),
        (200, json!({"code":10001,"data":{"id":"admin-id","role_code":"system_admin","enable":1,"delete":0}}), false),
        (401, json!({"code":10001}), false),
    ] {
        let server = Router::new().route("/v1000/user/check", axum::routing::get(move |headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-token");
            (StatusCode::from_u16(status).unwrap(), Json(value))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap(); });
        assert_eq!(auth::administrator(&reqwest::Client::new(), &format!("http://{address}/v1000/oauth2/userinfo"), "fixture-token").await, expected);
        task.abort();
    }
}
pub(super) fn principal(name: &str) -> Identity {
    Identity {
        owner: name.into(),
        username: name.into(),
        ..Default::default()
    }
}
pub(super) fn upstream(id: &str) -> Upstream {
    Upstream {
        id: id.into(),
        name: id.into(),
        kind: "manual".into(),
        source: "api".into(),
        base_url: "http://fixture/v1".into(),
        protocol: "chat_completions".into(),
        model_prefix: "manual".into(),
        healthy: true,
        ..Default::default()
    }
}
pub(super) fn model(id: &str) -> Model {
    Model {
        id: id.into(),
        kind: "chat".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn voice_catalog_exposes_the_bound_node_without_credentials() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp();
    let g = gateway(&root, Router::new());
    let mut voice = upstream("app-v-voice");
    voice.source = "v-voice".into();
    voice.base_url = "http://v-voice-backend:7070/v1".into();
    voice.model_prefix = "v-voice".into();
    g.registry.lock().unwrap().put(voice.clone(), vec![model("bound"), model("unbound")]);
    let path = root.join("voice-scheduler.local.json");
    std::fs::write(&path, json!({
        "token": "fixture-private-gateway-identity-should-not-be-returned",
        "models": {"app-v-voice/bound": {
            "mode": "permit",
            "executor_id": "v-scheduler.voice.fixture.infer",
            "node_id": "registered-orin"
        }}
    }).to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    for uri in ["/v1/models", "/api/v1/models"] {
        let identity = principal("caller");
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = if uri == "/v1/models" {
            proxy::handle(g.clone(), identity, request).await.unwrap()
        } else {
            manage::handle(&g, &identity, request).await.unwrap()
        };
        let bytes = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        let models = result[if uri == "/v1/models" { "data" } else { "models" }].as_array().unwrap();
        let placements: Vec<_> = models.iter().filter_map(|item| item.get("execution_placement")).collect();
        assert_eq!(placements, vec![&json!({
            "node_id": "registered-orin",
            "executor_id": "v-scheduler.voice.fixture.infer",
            "backend_id": "app-v-voice"
        })]);
        assert!(!result.to_string().contains("fixture-private-gateway-identity"));
    }
    let mut registry = g.registry.lock().unwrap();
    registry.upstreams.get_mut(&voice.id).unwrap().base_url = "http://unbound/v1".into();
    let binding = lease::voice_placement_config(&g);
    assert!(registry.models[&voice.id].iter().all(|m| lease::voice_placement(&registry, m, binding.as_ref()).is_none()));
    std::fs::remove_dir_all(&root).unwrap();
}

#[tokio::test]
async fn registered_model_metadata_survives_rediscovery_and_can_be_reset() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let alice = principal("alice");
    let bob = principal("bob");
    let mut u = upstream("registered-fixture");
    u.source = "registered".into();
    u.owner = alice.owner.clone();
    let original = model("echo");
    g.registry.lock().unwrap().put(u.clone(), vec![original.clone()]);
    let patch = |metadata: Value| {
        let mut body = json!({"model":"manual/echo","upstream_id":"registered-fixture"});
        body.as_object_mut().unwrap().extend(metadata.as_object().unwrap().clone());
        Request::builder()
            .method("PATCH")
            .uri("/api/v1/models")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let capabilities = json!({"capabilities":["vision","tools"],"endpoints":["chat_completions"]});
    let denied = manage::handle(&g, &bob, patch(capabilities.clone())).await.err().unwrap();
    assert_eq!(denied.status, 403);
    manage::handle(&g, &alice, patch(capabilities)).await.unwrap();
    let mut refreshed = original;
    refreshed.capabilities = vec!["thinking".into()];
    g.registry.lock().unwrap().put(u.clone(), vec![refreshed.clone()]);
    assert_eq!(g.registry.lock().unwrap().models[&u.id][0].capabilities, ["chat", "completion", "tools", "vision"]);
    let mut restarted = Registry::open(&g.state_path).unwrap();
    restarted.put(u.clone(), vec![refreshed]);
    assert!(restarted.models[&u.id][0].metadata_override);
    assert_eq!(restarted.models[&u.id][0].capabilities, ["chat", "completion", "tools", "vision"]);
    *g.registry.lock().unwrap() = restarted;
    manage::handle(&g, &alice, patch(json!({"metadata_override":false}))).await.unwrap();
    assert_eq!(g.registry.lock().unwrap().models[&u.id][0].capabilities, ["chat", "completion", "thinking"]);
    assert!(Registry::open(&g.state_path).unwrap().registered_metadata.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn model_visibility_changes_are_independent_and_survive_refresh() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let alice = principal("alice");
    let bob = principal("bob");
    let mut u = upstream("fixture");
    u.owner = alice.owner.clone();
    u.visibility = "private".into();
    g.registry.lock().unwrap().put(u.clone(), vec![model("flash"), model("sibling")]);
    let change = |visibility: Value| Request::builder().method("PATCH").uri("/api/v1/models")
        .header("content-type", "application/json")
        .body(Body::from(json!({"model":"manual/flash","upstream_id":"fixture","visibility":visibility}).to_string()))
        .unwrap();
    assert!(manage::handle(&g, &bob, change(json!("public"))).await.is_err());
    manage::handle(&g, &alice, change(json!("public"))).await.unwrap();
    {
        let mut r = g.registry.lock().unwrap();
        r.put(u.clone(), vec![model("flash"), model("sibling")]);
        assert_eq!(r.list_models(&bob).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["flash"]);
        assert!(r.acquire("manual/flash", "/messages", "", &bob).is_ok());
        assert!(r.acquire("manual/sibling", "/chat/completions", "", &bob).is_err());
        assert!(r.acquire("flash", "/chat/completions", "fixture", &bob).is_ok());
    }
    manage::handle(&g, &alice, change(json!("private"))).await.unwrap();
    {
        let mut r = g.registry.lock().unwrap();
        u.visibility = "public".into();
        r.put(u, vec![model("flash"), model("sibling")]);
        assert_eq!(r.list_models(&bob).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["sibling"]);
        assert!(r.acquire("manual/flash", "/chat/completions", "", &bob).is_err());
        assert!(r.acquire("manual/flash", "/chat/completions", "", &alice).is_ok());
        assert!(r.acquire("flash", "/chat/completions", "fixture", &bob).is_err());
    }
    manage::handle(&g, &alice, change(Value::Null)).await.unwrap();
    assert_eq!(g.registry.lock().unwrap().list_models(&bob).len(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn model_catalog_names_keep_legacy_ids_routable() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let user = principal("alice");
    let entries = [
        ("domain", "https://api.example.com/v1", "com.example.api", "api.example.com"),
        ("ipv4", "http://192.0.2.20:8000/v1", "20.2.0.192", "192.0.2.20"),
    ];
    for (id, url, prefix, _) in entries {
        let mut u = upstream(id);
        u.kind = "cloud".into();
        u.base_url = url.into();
        u.model_prefix = prefix.into();
        g.registry.lock().unwrap().put(u, vec![model("echo")]);
    }
    let get = |path| Request::builder().uri(path).body(Body::empty()).unwrap();
    let openai = proxy::handle(g.clone(), user.clone(), get("/v1/models")).await.unwrap();
    let management = manage::handle(&g, &user, get("/api/v1/models")).await.unwrap();
    let openai: Value = serde_json::from_slice(&axum::body::to_bytes(openai.into_body(), 1<<20).await.unwrap()).unwrap();
    let management: Value = serde_json::from_slice(&axum::body::to_bytes(management.into_body(), 1<<20).await.unwrap()).unwrap();
    for (id, _, prefix, host) in entries {
        let qualified = format!("{prefix}/echo");
        let display = format!("{host}/echo");
        let wire = openai["data"].as_array().unwrap().iter().find(|row| row["id"] == display).unwrap();
        let row = management["models"].as_array().unwrap().iter().find(|row| row["upstream_id"] == id).unwrap();
        assert_eq!(wire["name"], display);
        assert_eq!(row["name"], display);
        assert_eq!(row["qualified"], display);
        assert!(!openai["data"].as_array().unwrap().iter().any(|row| row["id"] == qualified));
        let (canonical_upstream, canonical_native) = g.registry.lock().unwrap().acquire(&display, "/chat/completions", "", &user).unwrap();
        assert_eq!((canonical_upstream.id.as_str(), canonical_native.as_str()), (id, "echo"));
        let (upstream, native) = g.registry.lock().unwrap().acquire(&qualified, "/chat/completions", "", &user).unwrap();
        assert_eq!((upstream.id.as_str(), native.as_str()), (id, "echo"));
    }
    let mut admin = user.clone();
    admin.admin = true;
    for (revision, model) in [(0, "com.example.api/echo"), (1, "api.example.com/echo")] {
        let saved = auto::configure(&g, &admin, json!({"revision":revision,"candidates":[{"model":model,"upstream_id":"domain"}]})).unwrap();
        assert_eq!(saved["candidates"][0]["model"], "api.example.com/echo");
        assert_eq!(g.registry.lock().unwrap().auto.candidates[0].model, "api.example.com/echo");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn provider_metadata_defaults_are_conservative_and_persisted() {
    let root = temp();
    let mut r = Registry::default();
    r.put(upstream("chat"), vec![Model {id:"unknown".into(),kind:"unknown".into(),..Default::default()}]);
    let row = &r.models["chat"][0];
    assert_eq!(row.endpoints, ["chat_completions"]);
    assert!(row.capabilities.contains(&"chat".into()));
    assert!(!row.capabilities.contains(&"tools".into()));
    assert!(!row.capabilities.contains(&"vision".into()));
    let mut decision = upstream("jev"); decision.protocol="typesafe".into();
    r.put(decision.clone(), vec![model("jev-latest")]);
    let row=&r.models["jev"][0];
    assert_eq!(row.endpoints,["systemone"]);
    assert_eq!(row.capabilities,["decision"]);
    assert!(registry::supports(&decision,row,"/systemone"));
    assert!(!registry::supports(&decision,row,"/chat/completions"));
    let mut local=upstream("local-decision");local.protocol="ollama".into();
    r.put(local,vec![Model{id:"tev1:0.8b".into(),kind:"chat".into(),capabilities:vec!["decision".into(),"vision".into()],endpoints:vec!["chat_completions".into()],..Default::default()}]);
    assert_eq!(r.models["local-decision"][0].endpoints,["systemone"]);
    assert!(r.models["local-decision"][0].capabilities.contains(&"vision".into()));
    for cap in ["embedding","rerank","image_generation","asr","decision"] {
        let mut row=Model{id:cap.into(),kind:"unknown".into(),capabilities:vec![cap.into()],..Default::default()};
        registry::normalize_upstream_model(&mut row,&upstream("specialized"));
        assert!(!row.capabilities.contains(&"chat".into()),"{cap}");
        assert_ne!(row.endpoints,["chat_completions"]);
    }
    r.persist(&root.join("state.json")).unwrap();
    // Simulate a model saved by older versions with no discoverable metadata.
    let mut disk:Value=serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap();
    disk["models"]["chat"][0]["kind"]=json!("unknown");
    disk["models"]["chat"][0]["endpoints"]=json!([]);
    disk["models"]["chat"][0]["capabilities"]=json!([]);
    std::fs::write(root.join("state.json"),serde_json::to_vec(&disk).unwrap()).unwrap();
    let restored=Registry::open(&root.join("state.json")).unwrap();
    assert_eq!(restored.models["chat"][0].endpoints,["chat_completions"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn typesafe_native_catalog_and_proxy_preserve_typed_contract_and_credentials() {
    let root=temp();
    let server=Router::new()
        .route("/v1/models",axum::routing::get(|headers:HeaderMap|async move {
            assert_eq!(headers["authorization"],"Bearer fixture-typesafe-key");
            Json(json!({"models":[{"name":"jev-latest","description":"System One","release_date":"2026-09-15"}]}))
        }))
        .route("/v1/systemone",post(|headers:HeaderMap,Json(body):Json<Value>|async move {
            assert_eq!(headers["authorization"],"Bearer fixture-typesafe-key");
            assert_eq!(headers["typesafe-danger-zone-images"],"true");
            assert_eq!(body["model"],"jev-latest");
            assert_eq!(body["state"],json!({"ticket":"charged twice"}));
            assert_eq!(body["questions"]["billing"]["type"],"noul");
            assert!(body.get("messages").is_none());
            Json(json!({"model":"jev-latest","answers":{"billing":{"type":"noul","noul":0.98}},"usage":{"input_tokens":12,"output_tokens":3}}))
        }));
    let listener=tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let address=listener.local_addr().unwrap();
    let task=tokio::spawn(async move {axum::serve(listener,server).await.unwrap();});
    let g=gateway(&root,Router::new());
    let mut u=manage::normalize(&json!({"name":"TypeSafe","kind":"cloud","protocol":"typesafe","base_url":format!("http://{address}/v1"),"api_key":"fixture-typesafe-key","visibility":"private"})).unwrap();
    u.id="typesafe".into();u.model_prefix="ai.typesafe.api".into();u.owner="alice".into();u.healthy=true;u.source="api".into();
    let rows=manage::models(&g,&u).await.unwrap();
    assert_eq!(rows[0].id,"jev-latest");assert_eq!(rows[0].endpoints,["systemone"]);
    g.registry.lock().unwrap().put(u,rows);
    let request=||axum::http::Request::builder().method("POST").uri("/v1/systemone").header("content-type","application/json").header("authorization","Bearer caller-secret").header("typesafe-danger-zone-images","true")
        .body(Body::from(json!({"model":"ai.typesafe.api/jev-latest","state":{"ticket":"charged twice"},"questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}).to_string())).unwrap();
    let response=proxy::handle(g.clone(),principal("alice"),request()).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let body=axum::body::to_bytes(response.into_body(),65536).await.unwrap();
    let result:Value=serde_json::from_slice(&body).unwrap();
    assert_eq!(result["answers"]["billing"]["noul"],0.98);
    assert_eq!(result["usage"]["input_tokens"],12);
    assert!(!String::from_utf8_lossy(&body).contains("fixture-typesafe-key"));
    assert!(proxy::handle(g,principal("bob"),request()).await.is_err());
    task.abort();std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ollama_capabilities_are_discovered_from_server_and_manual_overrides_survive_refresh() {
    let root=temp();
    let server=Router::new()
        .route("/v1/models",axum::routing::get(||async {Json(json!({"data":[{"id":"plain-name"},{"id":"not-obviously-an-embedding"},{"id":"old-vision"},{"id":"native-decision"},{"id":"transient-show-error"}]}))}))
        .route("/api/version",axum::routing::get(||async {Json(json!({"version":"fixture"}))}))
        .route("/api/show",post(|headers:HeaderMap,Json(body):Json<Value>|async move {
            assert_eq!(headers["authorization"],"Bearer fixture-ollama-key");
            if body["model"] == "transient-show-error" {
                return (StatusCode::BAD_GATEWAY, Json(json!({"error":"temporary"})));
            }
            (StatusCode::OK, Json(match body["model"].as_str().unwrap() {
                "plain-name"=>json!({"capabilities":["completion","vision","tools","thinking"]}),
                "not-obviously-an-embedding"=>json!({"capabilities":["embedding"]}),
                "old-vision"=>json!({"projector_info":{"general.architecture":"clip"}}),
                "native-decision"=>json!({"capabilities":["decision"]}),
                _=>panic!("unexpected model"),
            }))
        }));
    let server = server.route("/v1/systemone",post(|Json(body):Json<Value>|async move {
        assert_eq!(body["model"],"native-decision");
        assert_eq!(body["questions"]["ready"]["type"],"noul");
        Json(json!({"answers":{"ready":{"type":"noul","noul":0.9}}}))
    }));
    let listener=tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let address=listener.local_addr().unwrap();
    let task=tokio::spawn(async move {axum::serve(listener,server).await.unwrap();});
    let g=gateway(&root,Router::new());
    let mut u=upstream("ollama");u.base_url=format!("http://{address}/v1");u.owner="alice".into();u.api_key="fixture-ollama-key".into();
    g.registry.lock().unwrap().put(u.clone(), vec![Model {
        id:"transient-show-error".into(),capabilities:vec!["vision".into()],..Default::default()
    }]);
    // Existing OpenAI-compatible entries are recognized without re-creating them.
    let rows=manage::models(&g,&u).await.unwrap();
    assert!(rows[0].capabilities.iter().any(|c|c=="vision"));
    assert!(rows[0].capabilities.iter().any(|c|c=="tools"));
    assert!(rows[0].capabilities.iter().any(|c|c=="thinking"));
    assert_eq!(rows[1].endpoints,["embeddings"]);
    assert!(!rows[1].capabilities.iter().any(|c|c=="chat"));
    assert!(rows[2].capabilities.iter().any(|c|c=="vision"));
    assert!(rows[4].capabilities.contains(&"vision".into()), "temporary metadata errors must preserve prior capabilities");
    assert_eq!(rows[3].endpoints,["systemone"]);
    assert!(registry::supports(&u,&rows[3],"/systemone"));
    assert!(!registry::supports(&u,&rows[3],"/chat/completions"));
    g.registry.lock().unwrap().put(u,rows);
    let inference = axum::http::Request::builder().method("POST").uri("/v1/systemone")
        .header("content-type","application/json")
        .body(Body::from(json!({"model":"manual/native-decision","state":"Ready","questions":{"ready":{"type":"noul","instructions":"Ready?"}}}).to_string())).unwrap();
    let response = proxy::handle(g.clone(),principal("alice"),inference).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let result:Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(),65536).await.unwrap()).unwrap();
    assert_eq!(result["answers"]["ready"]["noul"],0.9);
    let req=|method:&str,path:&str,value:Value|axum::http::Request::builder().method(method).uri(path).header("content-type","application/json").body(Body::from(value.to_string())).unwrap();
    let _=manage::handle(&g,&principal("alice"),req("PATCH","/api/v1/models",json!({"model":"manual/plain-name","upstream_id":"ollama","capabilities":["completion"],"endpoints":["chat_completions"]}))).await.unwrap();
    let _=manage::handle(&g,&principal("alice"),req("POST","/api/v1/upstreams/ollama/refresh",json!({}))).await.unwrap();
    assert!(!g.registry.lock().unwrap().models["ollama"][0].capabilities.iter().any(|c|c=="vision"));
    let _=manage::handle(&g,&principal("alice"),req("PATCH","/api/v1/models",json!({"model":"manual/plain-name","upstream_id":"ollama","metadata_override":false}))).await.unwrap();
    let _=manage::handle(&g,&principal("alice"),req("POST","/api/v1/upstreams/ollama/refresh",json!({}))).await.unwrap();
    assert!(g.registry.lock().unwrap().models["ollama"][0].capabilities.iter().any(|c|c=="vision"));
    // Explicit Ollama protocol has the same discovery result and chat bridges.
    let mut u=g.registry.lock().unwrap().upstreams["ollama"].clone();u.protocol="ollama".into();
    let rows=manage::models(&g,&u).await.unwrap();assert!(registry::supports(&u,&rows[0],"/responses"));
    let registration = json!({"service_id":"auto-ollama","protocol":"ollama","capabilities":[],"endpoints":[],"base_url":format!("http://{address}/v1"),"api_key":"fixture-ollama-key","models":[{"id":"plain-name"},{"id":"not-obviously-an-embedding"}],"ttl_seconds":90});
    let _ = manage::handle(&g,&principal("alice"),req("POST","/api/v1/registrations",registration.clone())).await.unwrap();
    {
        let r=g.registry.lock().unwrap();
        let rows=&r.models["registered-auto-ollama"];
        assert!(rows[0].capabilities.contains(&"vision".into()));
        assert!(rows[0].capabilities.contains(&"thinking".into()));
        assert_eq!(rows[1].endpoints,["embeddings"]);
    }
    let mut corrected=registration;
    corrected["model_capabilities"]=json!({"plain-name":["rerank"]});
    let _ = manage::handle(&g,&principal("alice"),req("POST","/api/v1/registrations",corrected)).await.unwrap();
    {
        let r=g.registry.lock().unwrap();
        let rows=&r.models["registered-auto-ollama"];
        assert_eq!(rows[0].endpoints,["rerank"]);
        assert!(!rows[0].capabilities.contains(&"chat".into()));
        assert_eq!(rows[1].endpoints,["embeddings"]);
    }
    task.abort();std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn registration_api_infers_chat_and_specialized_native_contracts() {
    let root = temp();
    let g = gateway(&root, Router::new());
    for (service, protocol, caps, endpoint) in [
        ("chat", "chat_completions", vec![], "chat_completions"),
        ("rerank", "openai", vec!["rerank"], "rerank"),
        ("jev", "typesafe", vec![], "systemone"),
    ] {
        let body = json!({"service_id":service,"protocol":protocol,"base_url":"http://fixture/v1","model":"sample","capabilities":caps,"visibility":"private"});
        let request = axum::http::Request::builder().method("POST").uri("/api/v1/registrations")
            .header("content-type","application/json").body(Body::from(body.to_string())).unwrap();
        let _ = manage::handle(&g,&principal("alice"),request).await.unwrap();
        let r = g.registry.lock().unwrap();
        let row = &r.models[&format!("registered-{service}")][0];
        assert_eq!(row.endpoints,[endpoint]);
        assert_eq!(row.capabilities.contains(&"chat".into()),service=="chat");
        assert!(!row.capabilities.contains(&"vision".into()));
        assert!(!row.capabilities.contains(&"tools".into()));
        assert!(!r.upstreams[&format!("registered-{service}")].visible(&principal("bob")));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "requires SCHEDULER_TEST_OLLAMA_URL for a real Ollama service; reads metadata only"]
async fn live_ollama_metadata_matches_server_capabilities() {
    let root = temp();
    let base = std::env::var("SCHEDULER_TEST_OLLAMA_URL").unwrap();
    let base = base.trim_end_matches('/');
    let g = gateway(&root, Router::new());
    let mut u = upstream("live-ollama");
    u.protocol = "ollama".into();
    u.base_url = format!("{base}/v1");
    let rows = manage::models(&g, &u).await.unwrap();
    assert!(!rows.is_empty(), "live service must have installed models");
    for row in rows {
        let value: Value = g.client.post(format!("{base}/api/show"))
            .json(&json!({"model":row.id})).send().await.unwrap().json().await.unwrap();
        for cap in strings(&value["capabilities"]) {
            assert!(row.capabilities.contains(&cap), "{} lost {cap}", row.id);
        }
        if value["capabilities"].as_array().is_some_and(|caps| caps.contains(&json!("embedding"))) {
            assert!(row.endpoints.contains(&"embeddings".into()));
            assert!(!row.capabilities.contains(&"chat".into()));
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

pub(super) fn temp() -> PathBuf {
    let path = std::env::temp_dir().join(format!("v-scheduler-router-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).unwrap();
    path
}
pub(super) fn gateway(root: &Path, controller: Router) -> Arc<Gateway> {
    Arc::new(Gateway {
        registry: Mutex::new(Registry::default()),
        api_keys: Mutex::new(api_keys::Store::open(&root.join("state.json")).unwrap()),
        models_dev: Default::default(),
        auto_runtime: Default::default(),
        queue: Mutex::new(Default::default()),
        residency: residency::Residency::disabled(),
        preload: preload::Policy::open(&root.join("state.json")).unwrap(),
        state_path: root.join("state.json"),
        controller: RwLock::new(controller),
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        identities: Mutex::new(Default::default()),
        usage: Mutex::new(usage::Usage::open(&root.join("usage.jsonl")).unwrap()),
        slots: Arc::new(tokio::sync::Semaphore::new(8)),
        v_lens_auto_slots: Arc::new(tokio::sync::Semaphore::new(2)),
        buffered: Arc::new(tokio::sync::Semaphore::new(65536)),
        jobs_lock: Mutex::new(()),
        ui: None,
        initial_discovery: Mutex::new(Default::default()),
    })
}
#[test]
fn private_models_and_pinned_calls_respect_owner() {
    let mut r = Registry::default();
    let mut private = upstream("secret");
    private.owner = "alice".into();
    private.visibility = "private".into();
    r.put(private, vec![model("echo")]);
    assert!(r.list_models(&principal("bob")).is_empty());
    assert_eq!(r.list_models(&principal("alice")).len(), 1);
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &principal("bob"))
            .err()
            .unwrap()
            .status,
        404
    );
    assert_eq!(
        r.acquire("echo", "/chat/completions", "secret", &principal("bob"))
            .err()
            .unwrap()
            .status,
        404
    );
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &principal("alice"))
            .unwrap()
            .0
            .id,
        "secret"
    );
}
#[test]
fn weighted_routing_reserves_capacity_and_never_uses_an_unhealthy_replica() {
    let mut r = Registry::default();
    for id in ["a", "b"] {
        r.put(upstream(id), vec![model("echo")]);
    }
    r.routing.insert(
        "a".into(),
        registry::Routing {
            weight: 3,
            max_inflight: 1,
            disabled: false,
            direct: false,
        },
    );
    r.routing.insert(
        "b".into(),
        registry::Routing {
            weight: 1,
            max_inflight: 1,
            disabled: false,
            direct: false,
        },
    );
    let id = principal("alice");
    let mut tally = BTreeMap::<String, usize>::new();
    for _ in 0..40 {
        let chosen = r
            .acquire("manual/echo", "/chat/completions", "", &id)
            .unwrap()
            .0
            .id;
        *tally.entry(chosen.clone()).or_default() += 1;
        *r.inflight.get_mut(&chosen).unwrap() -= 1;
    }
    assert_eq!(tally["a"], 30);
    assert_eq!(tally["b"], 10);
    let a = r
        .acquire("manual/echo", "/chat/completions", "", &id)
        .unwrap()
        .0
        .id;
    let b = r
        .acquire("manual/echo", "/chat/completions", "", &id)
        .unwrap()
        .0
        .id;
    assert_ne!(a, b);
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &id)
            .err()
            .unwrap()
            .status,
        429
    );
    r.inflight.clear();
    r.upstreams.get_mut("a").unwrap().healthy = false;
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &id)
            .unwrap()
            .0
            .id,
        "b"
    );
}
#[test]
fn circuit_breaker_recovers_after_cooldown_instead_of_permanently_rejecting() {
    let mut r = Registry::default();
    r.put(upstream("a"), vec![model("echo")]);
    for _ in 0..3 {
        r.result("a", false);
    }
    assert_eq!(r.status(&r.upstreams["a"])["state"], "circuit_open");
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &principal("u"))
            .err()
            .unwrap()
            .status,
        503
    );
    r.breaker.get_mut("a").unwrap().1 = Utc::now() - chrono::Duration::seconds(1);
    assert!(
        r.acquire("manual/echo", "/chat/completions", "", &principal("u"))
            .is_ok()
    );
    r.result("a", true);
    assert_eq!(r.status(&r.upstreams["a"])["state"], "healthy");
}
#[test]
fn direct_routing_bypasses_capacity_and_circuit_breaker_but_respects_pause() {
    let mut r = Registry::default();
    r.put(upstream("direct"), vec![model("echo")]);
    r.put(upstream("scheduled"), vec![model("echo")]);
    r.routing.insert(
        "direct".into(),
        registry::Routing {
            weight: 1,
            max_inflight: 1,
            disabled: false,
            direct: true,
        },
    );
    r.routing.insert(
        "scheduled".into(),
        registry::Routing {
            weight: 1,
            max_inflight: 1,
            disabled: false,
            direct: false,
        },
    );
    for _ in 0..3 {
        r.result("direct", false);
        r.result("scheduled", false);
    }
    assert_eq!(r.status(&r.upstreams["direct"])["state"], "healthy");
    assert_eq!(r.status(&r.upstreams["scheduled"])["state"], "circuit_open");
    r.inflight.insert("direct".into(), 9);
    let id = principal("alice");
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &id)
            .unwrap()
            .0
            .id,
        "direct"
    );
    r.routing.get_mut("direct").unwrap().disabled = true;
    r.breaker.remove("scheduled");
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &id)
            .unwrap()
            .0
            .id,
        "scheduled"
    );
    r.inflight.clear();
    r.routing.get_mut("direct").unwrap().disabled = false;
    assert_eq!(
        r.acquire("manual/echo", "/chat/completions", "", &id)
            .unwrap()
            .0
            .id,
        "direct"
    );
}
#[test]
fn direct_flag_defaults_off_for_existing_routing_state() {
    let routing: registry::Routing =
        serde_json::from_value(json!({"weight":2,"max_inflight":4})).unwrap();
    assert!(!routing.direct);
    assert!(!routing.disabled);
}
#[test]
fn selected_models_keep_probe_metadata_and_allow_empty_selection() {
    let probed = vec![
        Model {
            id: "a".into(),
            kind: "chat".into(),
            capabilities: vec!["tools".into()],
            endpoints: vec!["chat_completions".into()],
            ..Default::default()
        },
        Model {
            id: "b".into(),
            kind: "unknown".into(),
            ..Default::default()
        },
    ];
    let picked = manage::select_models(&json!({"models": ["a"]}), probed.clone()).unwrap();
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].id, "a");
    assert_eq!(picked[0].capabilities, ["tools"]);
    assert_eq!(
        manage::select_models(&json!({}), probed.clone())
            .unwrap()
            .len(),
        2
    );
    assert!(
        manage::select_models(&json!({"models": []}), probed)
            .unwrap()
            .is_empty()
    );
    let declared = manage::select_models(
        &json!({"models": [{"id":"c","kind":"embedding"}]}),
        vec![],
    )
    .unwrap();
    assert_eq!(declared[0].kind, "embedding");
}
#[test]
fn old_state_roundtrips_credentials_routing_models_and_resource_ownership() {
    let root = temp();
    let path = root.join("state.json");
    let mut r = Registry::default();
    let mut u = upstream("old");
    u.owner = "alice".into();
    u.api_key = "private-provider-key".into();
    r.put(u, vec![model("echo")]);
    r.routing.insert(
        "old".into(),
        registry::Routing {
            weight: 9,
            ..Default::default()
        },
    );
    r.resources.push(json!({"upstream":"old","family":"files","resource_id":"file-1","owner":"alice","created_at":Utc::now()}));
    r.persist(&path).unwrap();
    let restored = Registry::open(&path).unwrap();
    assert_eq!(restored.upstreams["old"].api_key, "private-provider-key");
    assert_eq!(restored.routing["old"].weight, 9);
    assert_eq!(restored.models["old"][0].qualified, "manual/echo");
    assert_eq!(restored.resources[0]["resource_id"], "file-1");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn go_zero_times_and_null_collections_remain_permanent_and_readable() {
    let root = temp();
    let path = root.join("state.json");
    std::fs::write(&path,serde_json::to_vec(&json!({"version":2,"upstreams":[{"id":"old","source":"api","kind":"manual","base_url":"http://fixture/v1","healthy":true,"created_at":"0001-01-01T00:00:00Z","expires_at":"0001-01-01T00:00:00Z"}],"models":{"old":[{"id":"echo","qualified":"manual/echo","upstream_id":"old","capabilities":null,"endpoints":null}]},"resources":null,"routing":null})).unwrap()).unwrap();
    let registry = Registry::open(&path).unwrap();
    assert!(registry.upstreams["old"].live());
    assert_eq!(registry.list_models(&principal("u")).len(), 1);
    std::fs::write(
        &path,
        b"{\"version\":2,\"upstreams\":null,\"models\":{},\"routing\":{}}",
    )
    .unwrap();
    assert!(Registry::open(&path).unwrap().upstreams.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn terminal_tool_events_keep_output_indexes_and_ids_consistent() {
    let stream = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":4,\"id\":\"call-1\",\"function\":{\"name\":\"weather\",\"arguments\":\"{\\\"city\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":4,\"function\":{\"arguments\":\"\\\"Paris\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n"
    );
    let mut decoder = bridge::Stream::new("responses", "native");
    let bytes = decoder.feed(stream.as_bytes()).unwrap();
    let output = String::from_utf8(bytes).unwrap();
    let events = output
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    let added = events
        .iter()
        .find(|v| v["type"] == "response.output_item.added")
        .unwrap();
    let done = events
        .iter()
        .find(|v| v["type"] == "response.output_item.done")
        .unwrap();
    let completed = events
        .iter()
        .find(|v| v["type"] == "response.completed")
        .unwrap();
    assert_eq!(added["output_index"], 0);
    assert_eq!(done["output_index"], 0);
    assert_eq!(added["item"]["id"], done["item"]["id"]);
    assert_eq!(completed["response"]["output"][0]["id"], done["item"]["id"]);
    assert_eq!(completed["response"]["usage"]["input_tokens"], 5);
    assert_eq!(
        completed["response"]["output"][0]["arguments"],
        "{\"city\":\"Paris\"}"
    );
    assert!(decoder.terminal);
    let mut broken = bridge::Stream::new("messages", "native");
    let output = String::from_utf8(broken.feed(b"data: {invalid}\n\n").unwrap()).unwrap();
    assert!(output.contains("event: error"));
    assert!(!output.contains("message_stop"));
    assert!(broken.failed);
}
#[test]
fn valid_finish_without_done_completes_but_truncated_conversion_never_reports_success() {
    for protocol in ["messages", "responses"] {
        let mut decoder = bridge::Stream::new(protocol, "native");
        decoder.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n").unwrap();
        let output = String::from_utf8(decoder.eof()).unwrap();
        assert!(decoder.terminal);
        assert!(output.contains(if protocol == "messages" {
            "message_stop"
        } else {
            "response.completed"
        }));
        let mut truncated = bridge::Stream::new(protocol, "native");
        truncated
            .feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n")
            .unwrap();
        let output = String::from_utf8(truncated.eof()).unwrap();
        assert!(output.contains("event: error"));
        assert!(!output.contains("message_stop"));
        assert!(!output.contains("response.completed"));
    }
}
#[test]
fn legacy_usage_history_is_preserved_and_new_records_survive_restart() {
    let root = temp();
    let path = root.join("history");
    let original=b"{\"time\":\"2026-10-15T10:00:00Z\",\"user\":\"alice\",\"model\":\"manual/echo\",\"native_id\":\"echo\",\"upstream_id\":\"u\",\"status\":200}\n";
    std::fs::write(&path, original).unwrap();
    let mut log = usage::Usage::open(&path).unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        std::fs::read(root.join("history.d/legacy.jsonl")).unwrap(),
        original
    );
    log.record(json!({"time":Utc::now(),"user":"bob","model":"manual/echo","native_id":"echo","upstream_id":"u","status":503}));
    drop(log);
    let restored = usage::Usage::open(&path).unwrap();
    let summary = restored.snapshot("period=all");
    assert_eq!(summary["totals"]["requests"], 2);
    assert_eq!(summary["totals"]["errors"], 1);
    assert_eq!(summary["per_user"]["alice"]["requests"], 1);
    assert_eq!(summary["per_user"]["bob"]["requests"], 1);
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn business_services_are_visible_in_management_without_becoming_models() {
    let root = temp();
    let g = gateway(&root, Router::new());
    {
        let mut registry = g.registry.lock().unwrap();
        registry
            .services
            .insert("video-structure-detect".into(), "http://detect".into());
        registry.services.insert(
            "video-structure-structure".into(),
            "http://structure".into(),
        );
    }
    for (path, field, count) in [
        ("/api/v1/upstreams", "upstreams", 2),
        ("/api/v1/models", "models", 10),
    ] {
        let request = axum::http::Request::builder()
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let response = manage::handle(&g, &principal("alice"), request)
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value[field].as_array().unwrap().len(), count);
    }
    assert!(
        g.registry
            .lock()
            .unwrap()
            .list_models(&principal("alice"))
            .is_empty()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn backend_roles_and_declared_endpoints_are_authoritative() {
    let mut u = upstream("local");
    u.source = "v-scheduler".into();
    u.role = "embedding".into();
    let m = Model {
        kind: "embedding".into(),
        capabilities: vec!["embedding".into()],
        ..model("e")
    };
    assert!(registry::supports(&u, &m, "/embeddings"));
    assert!(!registry::supports(&u, &m, "/chat/completions"));
    assert!(!registry::supports(&u, &m, "/rerank"));
    u.role = "rerank".into();
    assert!(!registry::supports(&u, &m, "/rerank"));
    assert!(!registry::supports(&u, &m, "/embeddings"));
    let rerank = Model {
        capabilities: vec!["rerank".into()],
        ..model("r")
    };
    assert!(registry::supports(&u, &rerank, "/rerank"));
    u = upstream("api");
    let m = Model {
        endpoints: vec!["chat_completions".into()],
        ..model("chat")
    };
    assert!(registry::supports(&u, &m, "/responses"));
    assert!(!registry::supports(&u, &m, "/audio/speech"));
}
#[test]
fn multipart_model_rewrite_preserves_binary_and_repeated_fields() {
    let original=b"--b\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nmanual/native\r\n--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\r\n\0\xffbinary\r\n--b\r\nContent-Disposition: form-data; name=\"hotwords_set\"\r\n\r\none\r\n--b\r\nContent-Disposition: form-data; name=\"hotwords_set\"\r\n\r\ntwo\r\n--b--\r\n";
    let parts = proxy::multipart(original, "multipart/form-data; boundary=b").unwrap();
    assert_eq!(parts.len(), 4);
    assert_eq!(&original[parts[1].start..parts[1].end], b"\0\xffbinary");
    assert_eq!(parts.iter().filter(|p| p.name == "hotwords_set").count(), 2);
}
#[test]
fn responses_and_messages_convert_tools_and_images_without_silently_discarding_features() {
    let response = json!({"model":"a","instructions":"system","input":[{"role":"user","content":[{"type":"input_text","text":"hello"},{"type":"input_image","image_url":"https://fixture/image.png"}]},{"type":"function_call","call_id":"call-1","name":"search","arguments":"{}"},{"type":"function_call_output","call_id":"call-1","output":"result"}],"tools":[{"type":"function","name":"search","parameters":{"type":"object"}}],"max_output_tokens":8,"store":false});
    let converted = bridge::request(&response, "responses").unwrap();
    assert_eq!(converted["messages"][0]["role"], "system");
    assert_eq!(
        converted["messages"][1]["content"][1]["image_url"]["url"],
        "https://fixture/image.png"
    );
    assert_eq!(converted["messages"][3]["tool_call_id"], "call-1");
    assert_eq!(converted["max_tokens"], 8);
    for include in [json!(null), json!([]), json!(["reasoning.encrypted_content"])] {
        let mut request = response.clone();
        request["include"] = include;
        assert_eq!(bridge::request(&request, "responses").unwrap(), converted);
    }
    for (key, value) in [
        ("include", json!("reasoning.encrypted_content")),
        ("include", json!([1])),
        ("include", json!(["reasoning.encrypted_content", "message.output_text.logprobs"])),
        ("input", json!([{"type":"reasoning","encrypted_content":"opaque"}])),
        ("store", json!(true)),
        ("previous_response_id", json!("previous")),
        ("background", json!(true)),
        ("unknown_feature", json!(1)),
    ] {
        let mut bad = response.clone();
        bad[key] = value;
        assert_eq!(
            bridge::request(&bad, "responses").err().unwrap().status,
            400
        );
    }
    let messages = json!({"model":"a","max_tokens":8,"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"search","input":{"q":"hello"}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"found"}]}]});
    let converted = bridge::request(&messages, "messages").unwrap();
    assert_eq!(converted["messages"][0]["tool_calls"][0]["id"], "t1");
    assert_eq!(converted["messages"][1]["tool_call_id"], "t1");
}
#[test]
fn sse_parser_handles_split_utf8_and_distinguishes_eof_from_terminal() {
    let payload="data: {\"choices\":[{\"delta\":{\"content\":\"你好\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".as_bytes();
    for protocol in ["", "messages", "responses"] {
        let mut stream = bridge::Stream::new(protocol, "native");
        let mut result = vec![];
        for b in payload {
            result.extend(stream.feed(&[*b]).unwrap());
        }
        assert!(stream.terminal);
        let result = String::from_utf8(result).unwrap();
        assert!(result.contains("你好"));
        if protocol == "messages" {
            assert!(result.contains("message_stop"));
        }
        if protocol == "responses" {
            assert!(result.contains("response.completed"));
        }
    }
    let mut truncated = bridge::Stream::new("", "a");
    truncated
        .feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n")
        .unwrap();
    assert!(!truncated.terminal);
}
#[test]
fn model_limits_reject_unapproved_parameters_dimensions_and_secondary_models() {
    let approval = lease::Approval {
        config: json!({}),
        policy: json!({"max_input_bytes":4096,"limits":{"max_tokens":8,"width":512,"height":512},"secondary_models":["speaker-a"]}),
    };
    let u = upstream("m");
    for mut input in [
        json!({"max_tokens":9}),
        json!({"max_tokens":-1}),
        json!({"n":2}),
        json!({"size":"1024x512"}),
        json!({"speaker_model":"speaker-b"}),
        json!({"max_tokens":"NaN"}),
    ] {
        assert_eq!(
            lease::validate(&approval, &u, &mut input, 20)
                .err()
                .unwrap()
                .status,
            422
        );
    }
    assert!(
        lease::validate(
            &approval,
            &u,
            &mut json!({"max_tokens":8,"size":"512x512","speaker_model":"speaker-a"}),
            20
        )
        .is_ok()
    );
    assert_eq!(
        lease::validate(&approval, &u, &mut json!({}), 5000)
            .err()
            .unwrap()
            .status,
        413
    );
}
#[tokio::test]
async fn reasoning_requests_use_native_ollama_or_the_declared_chat_effort() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/responses", post(|Json(body): Json<Value>| async move {
            assert_eq!(body["reasoning"], json!({"effort":"medium","summary":"auto"}));
            assert_eq!(body["store"], false);
            Json(json!({"object":"response","output":[{"type":"message","content":[{"type":"output_text","text":"native answer"}]}]}))
        }))
        .route("/v1/chat/completions", post(|Json(body): Json<Value>| async move {
            assert_eq!(body["reasoning_effort"], "xhigh");
            Json(json!({"id":"fixture","model":body["model"],"choices":[{"message":{"content":"converted answer"},"finish_reason":"stop"}]}))
        }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut ollama = upstream("builtin");
    ollama.source = "v-scheduler".into();
    ollama.model_prefix = "v-scheduler/ollama-qa".into();
    ollama.role = "generate".into();
    ollama.protocol = "ollama".into();
    ollama.base_url = format!("http://{address}/v1");
    let mut chat = upstream("compatible");
    chat.protocol = "chat_completions".into();
    chat.base_url = ollama.base_url.clone();
    let mut declared = model("reasoner");
    declared.reasoning_control = registry::ReasoningControl::parse(&json!({"format":"openai","efforts":{"medium":"xhigh"}}));
    {
        let mut registry = g.registry.lock().unwrap();
        registry.routing.insert(ollama.id.clone(), registry::Routing { direct: true, ..Default::default() });
        registry.put(ollama, vec![model("local")]);
        registry.put(chat, vec![declared]);
    }
    for (name, response_text) in [("v-scheduler/ollama-qa/local", "native answer"), ("manual/reasoner", "converted answer")] {
        let request = axum::http::Request::builder().method("POST").uri("/v1/responses")
            .header("content-type", "application/json")
            .body(Body::from(json!({"model":name,"input":"hello","reasoning":{"effort":"medium","summary":"auto"}}).to_string()))
            .unwrap();
        let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains(response_text));
    }
    server.abort();
}

#[test]
fn ollama_thinking_metadata_distinguishes_switches_from_depths() {
    let toggle = registry::ReasoningControl::from_ollama(&json!({"values":[false,true],"default":true})).unwrap();
    assert_eq!(json!(toggle), json!({"format":"openai","efforts":{"off":"none","on":"medium"},"default":"on"}));
    let depths = registry::ReasoningControl::from_ollama(&json!({"values":["low","medium","high"],"default":"medium"})).unwrap();
    assert_eq!(json!(depths), json!({"format":"openai","efforts":{"low":"low","medium":"medium","high":"high"},"default":"medium"}));
    assert!(registry::ReasoningControl::from_ollama(&json!({"values":[false],"default":false})).is_none());
    assert!(registry::ReasoningControl::from_ollama(&Value::Null).is_none());
}

#[tokio::test]
async fn rust_gateway_handles_native_chat_conversion_and_sse_against_a_real_http_upstream() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app=Router::new().route("/v1/chat/completions",post(|Json(v):Json<Value>|async move{
        assert!(v.get("include").is_none());
        if v["stream"]==true{(StatusCode::OK,[("content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"rust echo\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").into_response()}
        else{Json(json!({"id":"fixture","created":0,"model":v["model"],"choices":[{"message":{"role":"assistant","content":"rust echo"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}})).into_response()}
    }));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("fixture");
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    for (path, requested_model, protocol) in [
        ("/v1/chat/completions", "manual/echo", "chat_completions"),
        ("/v1/responses", "manual/echo", "chat_completions"),
        ("/v1/messages", "manual/echo", "chat_completions"),
        ("/v1/messages", "manual/echo", "openai"),
        ("/v1/messages", "auto", "chat_completions"),
        ("/v1/messages", "auto", "openai"),
    ] {
        g.registry.lock().unwrap().upstreams.get_mut("fixture").unwrap().protocol = protocol.into();
        for (stream, with_include) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut body = if path.ends_with("responses") {
                json!({"model":"manual/echo","input":"hello","stream":stream})
            } else {
                json!({"model":requested_model,"messages":[{"role":"user","content":"hello"}],"max_tokens":8,"stream":stream})
            };
            if with_include {
                body["include"] = json!(["reasoning.encrypted_content"]);
            }
            let request = axum::http::Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap();
            let response = proxy::handle(g.clone(), principal("alice"), request)
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            if requested_model == "auto" {
                assert_eq!(response.headers()["x-vscheduler-auto-model"], "manual/echo");
            }
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains("rust echo"));
            if requested_model == "auto" {
                if stream {
                    let events = String::from_utf8_lossy(&bytes);
                    for event in ["message_start", "content_block_delta", "message_stop"] {
                        assert!(events.contains(&format!("event: {event}")));
                    }
                } else {
                    let message: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(message["type"], "message");
                    assert_eq!(message["content"][0]["text"], "rust echo");
                }
            }
        }
    }
    for (path, body) in [
        ("/v1/chat/completions", json!({"model":"manual/echo","messages":[{"role":"user","content":"hello"}],"include":["message.output_text.logprobs"]})),
        ("/v1/messages", json!({"model":"manual/echo","messages":[{"role":"user","content":"hello"}],"max_tokens":8,"include":[1]})),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = proxy::handle(g.clone(), principal("alice"), request).await;
        assert_eq!(response.err().unwrap().status, 400);
    }
    assert_eq!(g.registry.lock().unwrap().inflight["fixture"], 0);
    assert_eq!(g.usage.lock().unwrap().len(), 24);
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_ollama_reserves_output_for_answers_unless_client_requests_thinking() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/v1/chat/completions", post(|Json(body): Json<Value>| async move {
        let effort = body["reasoning_effort"].as_str();
        let content = match effort {
            Some("none") => "visible answer",
            Some("high") => "explicit thinking preserved",
            _ if body["think"] == true => "explicit native thinking preserved",
            _ if body["reasoning"]["effort"] == "high" => "explicit nested thinking preserved",
            _ if body["model"] == "echo" => "",
            _ => "other model",
        };
        assert_eq!(body["max_tokens"], 64);
        let stop = if content.is_empty() { "length" } else { "stop" };
        if body["stream"] == true {
            let event = json!({"choices":[{"delta":{"content":content},"finish_reason":stop}]});
            return ([("content-type","text/event-stream")],format!("data: {event}\n\ndata: [DONE]\n\n")).into_response();
        }
        Json(json!({"id":"fixture","choices":[{"message":{"role":"assistant","content":content},
            "finish_reason":stop}],"usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}})).into_response()
    }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("fixture");
    u.protocol = "ollama".into();
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    for (path, options, expected) in [
        ("/v1/chat/completions", json!({}), "visible answer"),
        ("/v1/messages", json!({}), "visible answer"),
        ("/v1/chat/completions", json!({"reasoning_effort":"high"}), "explicit thinking preserved"),
        ("/v1/chat/completions", json!({"think":true}), "explicit native thinking preserved"),
        ("/v1/chat/completions", json!({"reasoning":{"effort":"high"}}), "explicit nested thinking preserved"),
    ] {
        for stream in [false, true] {
            let mut body = json!({"model":"auto","messages":[{"role":"user","content":"Hello!"}],"max_tokens":64,"stream":stream});
            body.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
            let request = axum::http::Request::builder().method("POST").uri(path)
                .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
            let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
            assert_eq!(response.status(), 200);
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains(expected), "{path} stream={stream}");
        }
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn native_anthropic_upstream_serves_chat_completions_for_named_models_and_auto() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/v1/messages", post(|headers: HeaderMap, Json(body): Json<Value>| async move {
        assert_eq!(headers["anthropic-version"], "2023-06-01");
        assert_eq!(body["model"], "echo");
        assert_eq!(body["max_tokens"], 8);
        assert!(body.get("stream_options").is_none());
        if body["stream"] != true {
            return Json(json!({"type":"message","id":"msg_fixture","content":[{"type":"text","text":"native answer"}],
                "stop_reason":"end_turn","usage":{"input_tokens":2,"output_tokens":3}})).into_response();
        }
        let events = [
            json!({"type":"message_start","message":{"id":"msg_fixture","usage":{"input_tokens":2}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"native answer"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}),
            json!({"type":"message_stop"}),
        ];
        let body = events.iter().map(|event| format!("data: {event}\n\n")).collect::<String>();
        ([( "content-type", "text/event-stream")], body).into_response()
    }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("fixture");
    u.protocol = "anthropic".into();
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    let mut entry = model("echo");
    entry.endpoints = vec!["messages".into()];
    g.registry.lock().unwrap().put(u, vec![entry]);
    for model in ["manual/echo", "auto"] {
        for stream in [false, true] {
            let mut body = json!({"model":model,"messages":[{"role":"user","content":"hello"}],"max_tokens":8,"stream":stream});
            if stream {
                body["stream_options"] = json!({"include_usage":true});
            }
            let request = axum::http::Request::builder().method("POST").uri("/v1/chat/completions")
                .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
            let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
            assert_eq!(response.status(), 200);
            if model == "auto" {
                assert_eq!(response.headers()["x-vscheduler-auto-model"], "manual/echo");
            }
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
            if stream {
                let events = std::str::from_utf8(&bytes).unwrap();
                assert!(events.contains("native answer") && events.contains("chat.completion.chunk"));
                assert!(events.contains("\"finish_reason\":\"stop\"") && events.contains("\"total_tokens\":5"));
                assert!(events.ends_with("data: [DONE]\n\n"));
            } else {
                let result: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(result["choices"][0]["message"]["content"], "native answer");
                assert_eq!(result["choices"][0]["finish_reason"], "stop");
                assert_eq!(result["usage"]["total_tokens"], 5);
            }
        }
    }
    let usage = g.usage.lock().unwrap();
    let history = usage.speed("fixture", "echo", |_| true);
    let points = history["points"].as_array().unwrap();
    assert_eq!(points.len(), 2);
    assert!(points.iter().all(|p| p["ttft_ms"].is_number() && p["output_tokens"] == 3 && p["tokens_per_second"].is_null()));
    assert_eq!(usage.speed("auto", "auto", |_| true)["points"], json!([points[1]]));
    assert_eq!(usage.speed("auto", "auto", |_| false)["points"], json!([]));
    drop(usage);
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn permits_are_released_on_terminal_sse_but_not_on_truncation_or_client_cancel() {
    let releases = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = releases.clone();
    let controller = Router::new()
        .route(
            "/api/v1/permits",
            post(|| async { Json(json!({"data":{"permit_id":uuid::Uuid::new_v4()}})) }),
        )
        .route(
            "/api/v1/permits/{id}/release",
            post(move |Json(v): Json<Value>| {
                let recorded = recorded.clone();
                async move {
                    recorded.lock().unwrap().push(v);
                    Json(json!({"data":{}}))
                }
            }),
        );
    let upstream_headers = Arc::new(Mutex::new(Vec::<HeaderMap>::new()));
    let captured = upstream_headers.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        axum::serve(listener,Router::new().route("/v1/chat/completions",post(move|headers:HeaderMap,Json(v):Json<Value>|{let captured=captured.clone();async move{
        captured.lock().unwrap().push(headers);
        let mode=text(&v,"mode");let payload=if mode=="terminal"{"data: {\"choices\":[{\"delta\":{\"content\":\"answer\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"}else{"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n"};
        let first=futures_util::stream::iter([Ok::<_,std::io::Error>(Bytes::from(payload))]);let body=if mode=="truncated"{Body::from_stream(first)}else{Body::from_stream(first.chain(futures_util::stream::pending()))};
        let mut response=Response::new(body);response.headers_mut().insert("content-type","text/event-stream".parse().unwrap());response
    }}))).await.unwrap();
    });
    let root = temp();
    let g = gateway(&root, controller);
    let mut u = upstream("fixture");
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    let cfg = json!({"url":"http://v-scheduler:38120/api/v1","token":"private-scoped-submitter-credential-1234567890","require_model_policy":true,"upstreams":{"fixture":{"mode":"permit","executor_id":"fake-approved-executor","completion":"synchronous","max_input_bytes":4096}}});
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    for (mode, expected) in [
        ("terminal", true),
        ("truncated", false),
        ("cancelled", false),
    ] {
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("content-type", "application/json")
            .header("x-vscheduler-permit-id", "client-forged-permit")
            .header("x-vscheduler-execution-token", "client-forged-proof")
            .body(Body::from(
                serde_json::to_vec(&json!({"model":"manual/echo","stream":true,"mode":mode}))
                    .unwrap(),
            ))
            .unwrap();
        let response = proxy::handle(g.clone(), principal("alice"), request)
            .await
            .unwrap();
        let mut stream = response.into_body().into_data_stream();
        assert!(stream.next().await.unwrap().is_ok());
        if mode == "terminal" {
            for _ in 0..30 {
                if releases.lock().unwrap().len() >= 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(
                releases.lock().unwrap().len(),
                1,
                "terminal must release before the upstream closes its connection"
            );
        }
        if mode == "truncated" {
            assert!(stream.next().await.is_none());
        }
        drop(stream);
        let expected_count = match mode {
            "terminal" => 1,
            "truncated" => 2,
            _ => 3,
        };
        for _ in 0..50 {
            if releases.lock().unwrap().len() >= expected_count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            releases.lock().unwrap().last().unwrap()["stopped"],
            expected
        );
        assert_eq!(g.registry.lock().unwrap().inflight["fixture"], 0);
    }
    for headers in upstream_headers.lock().unwrap().iter() {
        assert_ne!(headers["x-vscheduler-permit-id"], "client-forged-permit");
        assert_ne!(
            headers["x-vscheduler-execution-token"],
            "client-forged-proof"
        );
        assert_eq!(
            headers["x-vscheduler-executor-id"],
            "fake-approved-executor"
        );
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn websocket_frames_close_codes_and_server_stop_evidence_survive_the_rust_gateway() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::{
        Message,
        protocol::{CloseFrame, frame::coding::CloseCode},
    };
    let releases = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = releases.clone();
    let controller = Router::new()
        .route(
            "/api/v1/permits",
            post(|| async { Json(json!({"data":{"permit_id":uuid::Uuid::new_v4()}})) }),
        )
        .route(
            "/api/v1/permits/{id}/release",
            post(move |Json(v): Json<Value>| {
                let recorded = recorded.clone();
                async move {
                    recorded.lock().unwrap().push(v);
                    Json(json!({"data":{}}))
                }
            }),
        );
    let native = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_port = native.local_addr().unwrap().port();
    let native_server = tokio::spawn(async move {
        let (stream, _) = native.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::Binary(Bytes::from_static(b"audio"))
        );
        socket
            .send(Message::Text("native final".into()))
            .await
            .unwrap();
        socket
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::from(4422),
                reason: "native close detail".into(),
            })))
            .await
            .unwrap();
    });
    let root = temp();
    let g = gateway(&root, controller);
    let mut u = upstream("ws");
    u.protocol = "openai".into();
    u.base_url = format!("http://127.0.0.1:{native_port}/v1");
    g.registry.lock().unwrap().put(
        u,
        vec![Model {
            endpoints: vec!["audio/streaming/ws".into()],
            ..model("asr")
        }],
    );
    let config = json!({"url":"http://v-scheduler:38120/api/v1","token":"scoped-websocket-submitter-credential-1234567890","require_model_policy":true,"models":{"ws/asr":{"mode":"permit","executor_id":"approved-ws-executor","completion":"synchronous","websocket_completion":"server_close","max_input_bytes":1024}}});
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().fallback(super::handle).with_state(g.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let (mut client, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/v1/audio/streaming/ws?model=manual%2Fasr"
    ))
    .await
    .unwrap();
    client
        .send(Message::Binary(Bytes::from_static(b"audio")))
        .await
        .unwrap();
    assert_eq!(
        client.next().await.unwrap().unwrap(),
        Message::Text("native final".into())
    );
    let Message::Close(Some(close)) = client.next().await.unwrap().unwrap() else {
        panic!("upstream close frame missing")
    };
    assert_eq!(u16::from(close.code), 4422);
    assert_eq!(close.reason, "native close detail");
    for _ in 0..50 {
        if !releases.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(releases.lock().unwrap()[0]["stopped"], true);
    assert_eq!(g.registry.lock().unwrap().inflight["ws"], 0);
    native_server.await.unwrap();
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn async_receipts_hold_admission_and_cache_consumable_results_across_restart() {
    let releases = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = releases.clone();
    let controller = Router::new()
        .route(
            "/api/v1/permits",
            post(|| async { Json(json!({"data":{"permit_id":uuid::Uuid::new_v4()}})) }),
        )
        .route(
            "/api/v1/permits/{id}/release",
            post(move |Json(v): Json<Value>| {
                let recorded = recorded.clone();
                async move {
                    recorded.lock().unwrap().push(v);
                    Json(json!({"data":{}}))
                }
            }),
        );
    let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let captured = polls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let native = Router::new()
        .route(
            "/api/v1/video/structure",
            post(|| async {
                (
                    StatusCode::ACCEPTED,
                    Json(json!({"data":{"task_id":"task-1","status":"queued"}})),
                )
            }),
        )
        .route(
            "/api/v1/video/structure/tasks/task-1",
            axum::routing::get(move || {
                let captured = captured.clone();
                async move {
                    assert_eq!(
                        captured.fetch_add(1, Ordering::SeqCst),
                        0,
                        "native task result is consumable only once"
                    );
                    Json(json!({"data":{"task_id":"task-1","status":"succeeded","result":"kept"}}))
                }
            }),
        );
    let server = tokio::spawn(async move {
        axum::serve(listener, native).await.unwrap();
    });
    let root = temp();
    let g = gateway(&root, controller);
    let mut u = upstream("ml");
    u.protocol = "ml_server".into();
    u.base_url = format!("http://127.0.0.1:{port}");
    g.registry.lock().unwrap().put(
        u.clone(),
        vec![Model {
            endpoints: vec!["ml/video/structure".into()],
            ..model("video")
        }],
    );
    let config = json!({"url":"http://v-scheduler:38120/api/v1","token":"scoped-async-submitter-credential-1234567890","require_model_policy":true,"models":{"ml/video":{"mode":"permit","executor_id":"approved-video-executor","completion":"asynchronous","max_input_bytes":4096}}});
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/ml/video/structure")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(
                &json!({"model":"manual/video","video_url":"https://fixture/video.mp4"}),
            )
            .unwrap(),
        ))
        .unwrap();
    let response = proxy::handle(g.clone(), principal("alice"), request)
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
    axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    assert!(
        releases.lock().unwrap().is_empty(),
        "HTTP 202 does not prove native computation stopped"
    );
    for _ in 0..80 {
        if !releases.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(releases.lock().unwrap()[0]["stopped"], true);
    assert_eq!(polls.load(Ordering::SeqCst), 1);
    let restored = gateway(&root, Router::new());
    let url = format!("http://127.0.0.1:{port}/api/v1/video/structure/tasks/task-1");
    assert_eq!(
        jobs::cached(&restored, &principal("bob"), &u, &url)
            .err()
            .unwrap()
            .status,
        404
    );
    let cached = jobs::cached(&restored, &principal("alice"), &u, &url)
        .unwrap()
        .unwrap();
    let raw = axum::body::to_bytes(cached.into_body(), 1 << 20)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&raw).contains("kept"));
    assert_eq!(
        jobs::cached(&restored, &principal("alice"), &u, &url)
            .err()
            .unwrap()
            .status,
        404
    );
    assert_eq!(polls.load(Ordering::SeqCst), 1);
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn static_ui_loads_before_authentication_while_apis_stay_protected() {
    let root = temp();
    std::fs::write(root.join("index.html"), "<title>V-Scheduler</title>").unwrap();
    let mut g = gateway(&root, Router::new());
    Arc::get_mut(&mut g).unwrap().ui = Some(root.clone());
    let request = axum::http::Request::builder()
        .uri("/")
        .header("authorization", "Bearer expired")
        .body(Body::empty())
        .unwrap();
    let response = dispatch(g.clone(), request).await.unwrap();
    assert_eq!(response.status(), 200);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("V-Scheduler"));
    let request = axum::http::Request::builder()
        .uri("/api/v1/status")
        .body(Body::empty())
        .unwrap();
    assert_eq!(dispatch(g, request).await.err().unwrap().status, 401);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn browser_origin_and_compression_headers_do_not_reach_the_native_provider() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let native=Router::new().route("/v1/chat/completions",post(|headers:HeaderMap,Json(v):Json<Value>|async move{
        // Ollama rejects browser origins outside its own CORS allowlist. The
        // browser belongs to this gateway, so this is a server-to-server hop.
        if headers.contains_key("origin"){return StatusCode::FORBIDDEN.into_response();}
        assert!(!headers.contains_key("accept-encoding"),"protocol bridges must receive uncompressed bodies");
        if v["stream"]==true{([( "content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"browser reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").into_response()}
        else{Json(json!({"choices":[{"message":{"role":"assistant","content":"browser reply"},"finish_reason":"stop"}]})).into_response()}
    }));
    let server = tokio::spawn(async move {
        axum::serve(listener, native).await.unwrap();
    });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("browser");
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    for stream in [false, true] {
        let request=axum::http::Request::builder().method("POST").uri("/v1/chat/completions").header("content-type","application/json").header("origin","https://vos.example.test").header("accept-encoding","gzip, br").body(Body::from(serde_json::to_vec(&json!({"model":"manual/echo","messages":[{"role":"user","content":"hello"}],"stream":stream})).unwrap())).unwrap();
        let response = proxy::handle(g.clone(), principal("alice"), request)
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            200,
            "browser headers must not cause a provider CORS rejection"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("browser reply"));
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn admission_waits_for_native_stop_confirmation_before_sending_new_inference() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = attempts.clone();
    let controller = Router::new().route(
        "/api/v1/permits",
        post(move || {
            let attempt = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                if attempt < 2 {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"code":"WAIT_STOP_CONFIRMATION"})),
                    )
                } else {
                    (
                        StatusCode::OK,
                        Json(json!({"code":"OK","data":{"permit_id":"confirmed-permit"}})),
                    )
                }
            }
        }),
    );
    let root = temp();
    let g = gateway(&root, controller);
    let approval = lease::Approval {
        config: json!({"token":"fixture-private-token"}),
        policy: json!({"mode":"permit","executor_id":"fixture"}),
    };
    let result = lease::acquire(
        g,
        &approval,
        &upstream("fixture"),
        "echo",
        &HeaderMap::new(),
        &principal("alice"),
        false,
    )
    .await;
    assert!(
        result.is_ok(),
        "a confirmed stop should recover within the same request"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    drop(result);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn admission_does_not_retry_capacity_denial_or_release_an_unknown_stop() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    for code in ["WAIT_RESOURCE", "WAIT_STOP_CONFIRMATION"] {
        let attempts = Arc::new(AtomicUsize::new(0));
        let seen = attempts.clone();
        let controller = Router::new().route(
            "/api/v1/permits",
            post(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                async move { (StatusCode::TOO_MANY_REQUESTS, Json(json!({"code":code}))) }
            }),
        );
        let root = temp();
        let g = gateway(&root, controller);
        let error = lease::admit(
            &g,
            "fixture",
            "/permits",
            json!({}),
            Duration::from_millis(30),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code.as_deref(), Some(code));
        if code == "WAIT_RESOURCE" {
            assert_eq!(attempts.load(Ordering::SeqCst), 1);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn synchronous_response_waits_for_controller_release_before_next_request() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let held = Arc::new(AtomicBool::new(false));
    let acquiring = held.clone();
    let releasing = held.clone();
    let controller = Router::new()
        .route("/api/v1/permits", post(move || {
            let busy = acquiring.swap(true, Ordering::SeqCst);
            async move {
                if busy {
                    (StatusCode::TOO_MANY_REQUESTS, Json(json!({"code":"WAIT_RESOURCE"})))
                } else {
                    (StatusCode::OK, Json(json!({"data":{"permit_id":"serial-permit"}})))
                }
            }
        }))
        .route("/api/v1/permits/{id}/release", post(move |Json(body): Json<Value>| {
            let releasing = releasing.clone();
            async move {
                assert_eq!(body["stopped"], true);
                tokio::time::sleep(Duration::from_millis(100)).await;
                releasing.store(false, Ordering::SeqCst);
                Json(json!({"data":{"state":"released"}}))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/v1/chat/completions", post(|Json(request):Json<Value>| async move {
            if request["stream"] == true {
                let mut response = Response::new(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"));
                response.headers_mut().insert("content-type","text/event-stream".parse().unwrap());
                response
            } else {
                Json(json!({"model":"echo","choices":[{"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}]})).into_response()
            }
        }))).await.unwrap();
    });
    let root = temp();
    let g = gateway(&root, controller);
    let mut u = upstream("serial");
    u.base_url = format!("http://127.0.0.1:{port}/v1");
    let cfg = json!({"url":"http://v-scheduler:38120/api/v1","token":"private-scoped-submitter-credential-1234567890","require_model_policy":true,"models":{"serial/echo":{"mode":"permit","executor_id":"fake-approved-executor","completion":"synchronous","max_input_bytes":4096}}});
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    for stream in [false,true,false] {
        let request = axum::http::Request::builder().method("POST")
            .uri("/v1/chat/completions").header("content-type","application/json")
            .body(Body::from(serde_json::to_vec(&json!({"model":"manual/echo","stream":stream,"messages":[{"role":"user","content":"hello"}]})).unwrap())).unwrap();
        let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("hello"));
        assert!(!held.load(Ordering::SeqCst), "response escaped before controller released its permit");
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn calibrated_ollama_defaults_are_enforced_before_native_execution() {
    let mut u = upstream("v-scheduler/ollama-qa");
    u.source = "v-scheduler".into();
    u.role = "generate".into();
    let approval = lease::Approval {
        config: json!({}),
        policy: json!({"executor_id":"builtin-ollama-calibrated-fixture","max_input_bytes":4096,"limits":{"max_tokens":128,"options.num_ctx":512,"options.num_thread":4,"options.num_gpu":0,"options.num_batch":128,"options.num_predict":128}}),
    };
    let mut request = json!({"messages":[{"role":"user","content":"hello"}]});
    lease::validate(&approval, &u, &mut request, 100).unwrap();
    assert_eq!(request["options"], json!({"num_ctx":512,"num_thread":4,"num_gpu":0,"num_batch":128,"num_predict":128}));
    assert_eq!(request["max_tokens"],128);
    let mut bounded = json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":8});
    lease::validate(&approval, &u, &mut bounded, 100).unwrap();
    assert_eq!(bounded["options"]["num_predict"], 8, "the requested output must not expand to the calibrated maximum");
    let mut openai = json!({"max_completion_tokens":8});
    lease::validate(&approval, &u, &mut openai, 100).unwrap();
    assert_eq!(openai["max_tokens"], 8);
    assert_eq!(openai["options"]["num_predict"], 8);
    assert!(openai.get("max_completion_tokens").is_none());
    for mut invalid in [
        json!({"max_completion_tokens":129}),
        json!({"max_completion_tokens":8,"max_tokens":9}),
        json!({"max_completion_tokens":8,"max_output_tokens":9}),
    ] {
        assert!(lease::validate(&approval, &u, &mut invalid, 100).is_err());
    }
    for (key, value) in [("num_ctx",513),("num_thread",5),("num_gpu",1),("num_batch",129),("num_predict",129)] {
        let mut oversized = request.clone();
        oversized["options"][key]=json!(value);
        assert!(lease::validate(&approval,&u,&mut oversized,100).is_err(),"{key} bypassed the calibrated bound");
    }
    for key in ["num_ctx", "num_thread", "num_batch"] {
        let mut automatic = request.clone();
        automatic["options"][key] = json!(0);
        assert!(lease::validate(&approval,&u,&mut automatic,100).is_err(),"{key}=0 enabled unmeasured native defaults");
    }
    assert!(lease::validate(&approval,&u,&mut request,4097).is_err());
}

#[tokio::test]
async fn startup_catalog_is_retryable_instead_of_empty_or_missing() {
    let root = temp();
    let g = gateway(&root, Router::new());
    g.initial_discovery.lock().unwrap().insert("qa".into());
    let request = Request::builder().uri("/v1/models").body(Body::empty()).unwrap();
    let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
    let value: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(value["data"][0]["id"], "auto", "the virtual model is discoverable while real models initialize");
    let request = Request::builder().method("POST").uri("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"model":"v-scheduler/ollama-qa/starting","messages":[{"role":"user","content":"hello"}]}"#)).unwrap();
    let error = proxy::handle(g.clone(), principal("alice"), request).await.err().unwrap();
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE,
        "a model not yet discovered during startup must not be reported as missing");
    assert_eq!(error.code.as_deref(), Some("MODEL_CATALOG_INITIALIZING"));
    let response = error.into_response();
    assert_eq!(response.headers()["retry-after"], "1");
    g.initial_discovery.lock().unwrap().clear();
    let request = Request::builder().uri("/v1/models").body(Body::empty()).unwrap();
    assert_eq!(proxy::handle(g, principal("alice"), request).await.unwrap().status(), 200);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn local_startup_does_not_hide_discovered_cloud_models() {
    let root = temp();
    let g = gateway(&root, Router::new());
    g.initial_discovery.lock().unwrap().insert("qa".into());
    g.registry.lock().unwrap().put(upstream("cloud"), vec![model("echo")]);
    let request = Request::builder().uri("/v1/models").body(Body::empty()).unwrap();
    let response = proxy::handle(g.clone(), principal("alice"), request).await.unwrap();
    assert_eq!(response.status(), 200);
    let value: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(value["data"].as_array().unwrap().len(), 2);
    assert_eq!(readiness::response(&g).status(), 503);
    assert!(g.local_model_readiness("manual/echo").is_ok());
    g.initial_discovery.lock().unwrap().clear();
    assert_eq!(readiness::response(&g).status(), 200);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn failed_builtin_discovery_is_unavailable_but_unknown_healthy_model_is_not_found() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("v-scheduler/ollama-qa");
    u.healthy = false;
    g.registry.lock().unwrap().put(u.clone(), vec![]);
    assert_eq!(g.local_model_readiness("v-scheduler/ollama-qa/missing").unwrap_err().status, 503);
    u.healthy = true;
    g.registry.lock().unwrap().put(u, vec![]);
    assert!(g.local_model_readiness("v-scheduler/ollama-qa/missing").is_ok());
    assert_eq!(g.registry.lock().unwrap().acquire("v-scheduler/ollama-qa/missing", "/chat/completions", "", &principal("alice")).err().unwrap().status, 404);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn admission_deadline_covers_stalled_response_body() {
    let root = temp();
    let controller = Router::new().route("/api/v1/permits", post(|| async {
        Body::from_stream(futures_util::stream::pending::<Result<Bytes, std::io::Error>>())
    }));
    let g = gateway(&root, controller);
    let error = tokio::time::timeout(Duration::from_secs(4),
        lease::call(&g, "fixture", "/permits", json!({}), true)).await
        .expect("admission must not hang after response headers").unwrap_err();
    assert_eq!(error.code.as_deref(), Some("SCHEDULER_ADMISSION_TIMEOUT"));
    assert_eq!(error.status, 503);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn queued_admission_prioritizes_interaction_and_cancels_without_execution() {
    use std::sync::atomic::AtomicBool;
    let busy = Arc::new(AtomicBool::new(true));
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let acquiring = busy.clone();
    let acquired = order.clone();
    let releasing = busy.clone();
    let controller = Router::new()
        .route(
            "/api/v1/inference-waiters",
            post(|| async { Json(json!({"data":{"updated":true}})) }),
        )
        .route(
            "/api/v1/permits",
            post(move |Json(body): Json<Value>| {
                let busy = acquiring.clone();
                let order = acquired.clone();
                async move {
                    if busy.swap(true, Ordering::SeqCst) {
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            Json(json!({"code":"WAIT_RESOURCE"})),
                        )
                    } else {
                        order.lock().unwrap().push(text(&body, "model_id").into());
                        (
                            StatusCode::OK,
                            Json(json!({"data":{"permit_id":uuid::Uuid::new_v4().to_string()}})),
                        )
                    }
                }
            }),
        )
        .route(
            "/api/v1/permits/{id}/release",
            post(move || {
                let busy = releasing.clone();
                async move {
                    busy.store(false, Ordering::SeqCst);
                    Json(json!({"data":{"state":"released"}}))
                }
            }),
        );
    let root = temp();
    let g = gateway(&root, controller);
    let approval = lease::Approval {
        config: json!({"token":"private-admission-test-credential-123456789"}),
        policy: json!({"mode":"permit","executor_id":"test"}),
    };
    let spawn = |name: &'static str, priority: &'static str, wait: &'static str| {
        let g = g.clone();
        let approval = approval.clone();
        tokio::spawn(async move {
            let mut headers = HeaderMap::new();
            headers.insert("x-vscheduler-queue-wait-seconds", wait.parse().unwrap());
            headers.insert("x-vscheduler-priority", priority.parse().unwrap());
            headers.insert("x-vscheduler-request-id", name.parse().unwrap());
            lease::acquire(
                g,
                &approval,
                &upstream("test"),
                name,
                &headers,
                &principal("alice"),
                false,
            )
            .await
        })
    };
    let background = spawn("background", "background", "5");
    tokio::time::sleep(Duration::from_millis(40)).await;
    let interactive = spawn("interactive", "interactive", "5");
    let cancelled = spawn("cancelled", "background", "5");
    tokio::time::sleep(Duration::from_millis(40)).await;
    let snapshot = g.queue.lock().unwrap().snapshot(&principal("alice"));
    assert_eq!(snapshot["items"][0]["request_id"], "interactive");
    assert!(
        g.queue.lock().unwrap().snapshot(&principal("bob"))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    g.queue
        .lock()
        .unwrap()
        .cancel(&principal("alice"), "cancelled")
        .unwrap();
    assert_eq!(
        cancelled.await.unwrap().err().unwrap().code.as_deref(),
        Some("QUEUE_CANCELLED")
    );
    assert!(order.lock().unwrap().is_empty());
    busy.store(false, Ordering::SeqCst);
    let mut first = interactive.await.unwrap().unwrap();
    assert_eq!(*order.lock().unwrap(), vec!["interactive"]);
    first
        .release_confirmed("inference_request_not_started")
        .await;
    let mut second = background.await.unwrap().unwrap();
    second
        .release_confirmed("inference_request_not_started")
        .await;
    assert_eq!(*order.lock().unwrap(), vec!["interactive", "background"]);
    assert!(
        g.queue.lock().unwrap().snapshot(&principal("alice"))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    busy.store(true, Ordering::SeqCst);
    let expired = spawn("timeout", "interactive", "1")
        .await
        .unwrap()
        .err()
        .unwrap();
    assert_eq!(expired.code.as_deref(), Some("QUEUE_TIMEOUT"));
    assert_eq!(
        order.lock().unwrap().len(),
        2,
        "timeout or cancellation started execution"
    );
    // A stop click may arrive before the inference POST has been authenticated.
    g.queue
        .lock()
        .unwrap()
        .cancel(&principal("alice"), "early-stop")
        .unwrap();
    let late = spawn("early-stop", "interactive", "5")
        .await
        .unwrap()
        .err()
        .unwrap();
    assert_eq!(late.code.as_deref(), Some("QUEUE_CANCELLED"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn api_model_metadata_is_editable_by_owner_and_persisted() {
    let root = temp();
    let g = gateway(&root, Router::new());
    {
        let mut registry = g.registry.lock().unwrap();
        let mut u = upstream("vendor");
        u.owner = "alice".into();
        registry.put(u, vec![model("echo")]);
    }
    let patch = |body: Value| {
        axum::http::Request::builder()
            .method("PATCH")
            .uri("/api/v1/models")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let response = manage::handle(
        &g,
        &principal("alice"),
        patch(json!({
            "model": "manual/echo",
            "upstream_id": "vendor",
            "kind": "embedding",
            "capabilities": ["embedding"],
            "endpoints": ["embeddings"]
        })),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["model"]["kind"], "embedding");
    assert_eq!(value["model"]["endpoints"], json!(["embeddings"]));
    assert_eq!(value["model"]["capabilities"], json!(["embedding"]));
    let disk: Value =
        serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap();
    assert_eq!(disk["models"]["vendor"][0]["kind"], "embedding");

    let denied = manage::handle(
        &g,
        &principal("bob"),
        patch(json!({"model": "manual/echo", "upstream_id": "vendor", "kind": "chat"})),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn direct_upstream_bypasses_admission_for_all_models() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let u = {
        let mut registry = g.registry.lock().unwrap();
        let u = upstream("vendor");
        registry.put(u.clone(), vec![model("echo"), model("embed")]);
        registry.routing.insert(
            "vendor".into(),
            registry::Routing {
                direct: true,
                weight: 1,
                max_inflight: 0,
                disabled: false,
            },
        );
        u
    };
    for model in ["echo", "embed"] {
        assert!(lease::approval(&g, &u, model, "POST", "/chat/completions", false)
            .unwrap()
            .is_none());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn editing_upstream_probe_reuses_saved_key_without_exposing_it() {
    let root = temp();
    let server = Router::new().route("/v1/models", axum::routing::get(|headers: HeaderMap| async move {
        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer fixture-saved-key") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        Json(json!({"data":[{"id":"echo"}]})).into_response()
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap(); });
    let g = gateway(&root, Router::new());
    let base = format!("http://{address}/v1");
    let mut u = upstream("saved");
    u.owner = "alice".into(); u.base_url = base.clone(); u.api_key = "fixture-saved-key".into();
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    let payload = json!({"upstream_id":"saved","name":"Edited","base_url":base,"api_key":"","protocol":"chat_completions"});
    let req = |path: &str, method: &str, value: Value| axum::http::Request::builder()
        .method(method).uri(path).header("content-type","application/json")
        .body(Body::from(value.to_string())).unwrap();
    let result = manage::handle(&g, &principal("alice"), req("/api/v1/upstreams/probe","POST",payload.clone())).await.unwrap();
    let body = axum::body::to_bytes(result.into_body(), 65536).await.unwrap();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["ok"], true, "editing probe must use the saved key");
    assert!(!String::from_utf8_lossy(&body).contains("fixture-saved-key"));
    let forbidden = manage::handle(&g, &principal("bob"), req("/api/v1/upstreams/probe","POST",payload.clone())).await.err().unwrap();
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let mut changed = payload.clone(); changed["base_url"] = json!("http://other.invalid/v1");
    assert_eq!(manage::handle(&g, &principal("alice"), req("/api/v1/upstreams/probe","POST",changed)).await.err().unwrap().status, StatusCode::BAD_REQUEST);
    let saved = manage::handle(&g, &principal("alice"), req("/api/v1/upstreams/saved","PUT",payload)).await.unwrap();
    let view: Value = serde_json::from_slice(&axum::body::to_bytes(saved.into_body(),65536).await.unwrap()).unwrap();
    assert_eq!(view["api_key"], ""); assert_eq!(view["has_key"], true);
    assert_eq!(Registry::open(&root.join("state.json")).unwrap().upstreams["saved"].api_key, "fixture-saved-key");
    task.abort(); std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn per_model_direct_routing_accepts_slashes_in_upstream_and_native_ids() {
    let root = temp();
    let g = gateway(&root, Router::new());
    {
        let mut registry = g.registry.lock().unwrap();
        registry.put(upstream("v-scheduler/ollama-qa"), vec![model("qwen3.5:2b"), model("vendor/model:latest")]);
        registry.put(upstream("v-scheduler"), vec![model("unrelated")]);
    }
    let mut admin = principal("root");
    admin.admin = true;
    for native in ["qwen3.5:2b", "vendor/model:latest"] {
        let model_id = format!("v-scheduler/ollama-qa/{native}");
        for direct in [true, false] {
            let request = axum::http::Request::builder()
                .method("PUT").uri("/api/v1/model-routing")
                .header("content-type", "application/json")
                .body(Body::from(json!({"model_id":model_id,"direct":direct}).to_string())).unwrap();
            let response = manage::handle(&g, &admin, request).await;
            assert!(response.is_ok(), "qualified model ID must resolve: {model_id}");
            assert_eq!(g.registry.lock().unwrap().model_routing.contains_key(&model_id), direct);
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn voice_deployment_routing_requires_vos_admin_and_cancels_only_the_selected_alias() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let alias = "v-voice/sensevoice-int8@deployment-00112233445566778899aabbccddeeff";
    let sibling = "v-voice/sensevoice-int8@deployment-00112233445566778899aabbccddee00";
    let request = |direct| axum::http::Request::builder()
        .method("PUT").uri("/api/v1/model-routing")
        .header("content-type", "application/json")
        .body(Body::from(json!({"model_id":alias,"direct":direct}).to_string())).unwrap();
    {
        let mut registry = g.registry.lock().unwrap();
        for id in [alias, sibling, "app-v-voice/sensevoice-int8"] {
            registry.model_routing.insert(id.into(), registry::ModelRouting { direct: true });
        }
    }
    let mut admin = principal("root");
    admin.admin = true;
    assert_eq!(manage::handle(&g, &admin, request(false)).await.err().unwrap().status, StatusCode::FORBIDDEN);
    admin.vos_user = true;
    assert_eq!(manage::handle(&g, &admin, request(true)).await.err().unwrap().status, StatusCode::NOT_FOUND);
    assert_eq!(manage::handle(&g, &admin, request(false)).await.unwrap().status(), StatusCode::OK);
    let persisted = Registry::open(&root.join("state.json")).unwrap();
    assert!(!persisted.model_routing.contains_key(alias));
    assert!(persisted.model_routing[sibling].direct);
    assert!(persisted.model_routing["app-v-voice/sensevoice-int8"].direct);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn per_model_direct_routing_bypasses_only_that_model() {
    let root = temp();
    let config = json!({
        "url": "http://v-scheduler:38120/api/v1",
        "token": "k".repeat(32),
        "models": {
            "vendor/echo": {"mode":"permit","executor_id":"manual-vendor","upstream_url":"http://fixture/v1"},
            "vendor/embed": {"mode":"permit","executor_id":"manual-vendor","upstream_url":"http://fixture/v1"}
        }
    });
    std::fs::write(root.join("scheduler.local.json"), config.to_string()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            root.join("scheduler.local.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    let g = gateway(&root, Router::new());
    let u = {
        let mut registry = g.registry.lock().unwrap();
        registry.put(upstream("vendor"), vec![model("echo"), model("embed")]);
        registry.upstreams["vendor"].clone()
    };
    assert!(lease::approval(&g, &u, "echo", "POST", "/chat/completions", false)
        .unwrap()
        .is_some());
    let put = |model_id: &str, direct: bool| {
        axum::http::Request::builder()
            .method("PUT")
            .uri("/api/v1/model-routing")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"model_id": model_id, "direct": direct}).to_string(),
            ))
            .unwrap()
    };
    let denied = manage::handle(&g, &principal("alice"), put("vendor/echo", true))
        .await
        .err()
        .unwrap();
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let mut root_user = principal("root");
    root_user.admin = true;
    assert_eq!(
        manage::handle(&g, &root_user, put("vendor/missing", true))
            .await
            .err()
            .unwrap()
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        manage::handle(&g, &root_user, put("vendor/echo", true))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(lease::approval(&g, &u, "echo", "POST", "/chat/completions", false)
        .unwrap()
        .is_none());
    assert!(lease::approval(&g, &u, "embed", "POST", "/chat/completions", false)
        .unwrap()
        .is_some());
    let disk: Value =
        serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap();
    assert_eq!(disk["model_routing"]["vendor/echo"]["direct"], true);
    let models = manage::handle(
        &g,
        &root_user,
        axum::http::Request::builder()
            .uri("/api/v1/models")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    let bytes = axum::body::to_bytes(models.into_body(), 1 << 20)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let echo = value["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["qualified"] == "manual/echo")
        .unwrap();
    assert_eq!(echo["direct"], true);
    assert_eq!(echo["upstream_url"], "http://fixture/v1");
    manage::handle(&g, &root_user, put("vendor/echo", false))
        .await
        .unwrap();
    assert!(lease::approval(&g, &u, "echo", "POST", "/chat/completions", false)
        .unwrap()
        .is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn managed_upstream_direct_routing_requires_an_administrator() {
    let root = temp();
    let g = gateway(&root, Router::new());
    {
        let mut registry = g.registry.lock().unwrap();
        let mut u = upstream("v-scheduler/ollama-qa");
        u.source = "v-scheduler".into();
        registry.put(u, vec![model("echo")]);
    }
    let put = |direct: bool| {
        axum::http::Request::builder()
            .method("PUT")
            .uri("/api/v1/upstreams/v-scheduler%2Follama-qa/routing")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"weight":1,"max_inflight":0,"disabled":false,"direct":direct}).to_string(),
            ))
            .unwrap()
    };
    let denied = manage::handle(&g, &principal("alice"), put(true))
        .await
        .err()
        .unwrap();
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let mut root_user = principal("root");
    root_user.admin = true;
    let response = manage::handle(&g, &root_user, put(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let disk: Value =
        serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap();
    assert_eq!(disk["routing"]["v-scheduler/ollama-qa"]["direct"], true);

    // Once an administrator enabled it, owners may still save other fields.
    let response = manage::handle(&g, &principal("alice"), put(true))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    std::fs::remove_dir_all(root).unwrap();
}

fn issue_one_multipart(model: &str, field: &str) -> Vec<u8> {
    let mut bytes=format!("--client-boundary-issue1\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nmanual/{model}\r\n--client-boundary-issue1\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\ntest image\r\n--client-boundary-issue1\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"input.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    bytes.extend_from_slice(b"\0\xffimage\r\nbytes");bytes.extend_from_slice(b"\r\n--client-boundary-issue1--\r\n");bytes
}
fn issue_one_mime(headers: &HeaderMap) -> &str {
    assert_eq!(headers.get_all("content-type").iter().count(),1,"upstream must receive exactly one MIME header");
    headers["content-type"].to_str().unwrap()
}
#[tokio::test]
async fn rebuilt_adapters_replace_client_mime_and_preserve_binary_parts() {
    use std::sync::atomic::AtomicUsize;
    let seen=Arc::new(AtomicUsize::new(0));let count=seen.clone();
    let native=Router::new().route("/predict",post(move|h:HeaderMap,bytes:Bytes|{let count=count.clone();async move{
        let mime=issue_one_mime(&h);assert!(mime.starts_with("multipart/form-data; boundary=v-scheduler-"));
        let parts=proxy::multipart(&bytes,mime).unwrap();let entries=parts.iter().find(|p|p.name=="entries").unwrap();let entries:Value=serde_json::from_slice(&bytes[entries.start..entries.end]).unwrap();assert!(entries["clip"].is_object());
        if let Some(image)=parts.iter().find(|p|p.name=="image"){assert_eq!(&bytes[image.start..image.end],b"\0\xffimage\r\nbytes");}else{let text=parts.iter().find(|p|p.name=="text").unwrap();assert_eq!(&bytes[text.start..text.end],b"hello");}
        count.fetch_add(1,Ordering::SeqCst);Json(json!({"clip":serde_json::to_string(&vec![0.25;768]).unwrap()}))
    }})).route("/transcribe",post(|h:HeaderMap,bytes:Bytes|async move{assert_eq!(issue_one_mime(&h),"application/octet-stream");assert_eq!(&bytes[..],b"\0\xffimage\r\nbytes");Json(json!({"text":"audio ok"}))}))
    .route("/api/v1/inputs",post(|h:HeaderMap,bytes:Bytes|async move{let mime=issue_one_mime(&h);let parts=proxy::multipart(&bytes,mime).unwrap();let file=parts.iter().find(|p|p.name=="file").unwrap();assert_eq!(&bytes[file.start..file.end],b"\0\xffimage\r\nbytes");Json(json!({"input_id":"input-1"}))}))
    .route("/api/v1/generate",post(|h:HeaderMap,Json(v):Json<Value>|async move{assert_eq!(issue_one_mime(&h),"application/json");assert_eq!(v["init_input_id"],"input-1");assert_eq!(v["prompt"],"test image");Json(json!({"job_id":"job-1","status":"succeeded"}))}));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let server=tokio::spawn(async move{axum::serve(listener,native).await.unwrap()});let root=temp();let g=gateway(&root,Router::new());
    for (id,protocol,endpoints) in [("ViT-fixture","ml_server",vec!["embeddings","ml/predictions"]),("offline","offline_asr",vec!["audio/transcriptions"]),("image","image_studio",vec!["images/generations"])] {
        let mut u=upstream(id);u.protocol=protocol.into();u.kind="cloud".into();u.base_url=format!("http://{address}");g.registry.lock().unwrap().put(u,vec![Model{endpoints:endpoints.into_iter().map(String::from).collect(),..model(id)}]);
    }
    let request=axum::http::Request::builder().method("POST").uri("/v1/embeddings").header("content-type","application/json").body(Body::from(json!({"model":"manual/ViT-fixture","input":"hello"}).to_string())).unwrap();
    let response=proxy::handle(g.clone(),principal("alice"),request).await.unwrap();let value:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1<<20).await.unwrap()).unwrap();assert_eq!(value["data"][0]["embedding"].as_array().unwrap().len(),768);
    for (id,field,path,status) in [("ViT-fixture","image","/v1/ml/predictions",200),("offline","file","/v1/audio/transcriptions",200),("image","image","/v1/images/generations",202)] {
        let request=axum::http::Request::builder().method("POST").uri(path).header("content-type","multipart/form-data; boundary=client-boundary-issue1").body(Body::from(issue_one_multipart(id,field))).unwrap();let response=proxy::handle(g.clone(),principal("alice"),request).await.unwrap();assert_eq!(response.status().as_u16(),status);axum::body::to_bytes(response.into_body(),1<<20).await.unwrap();
    }
    assert_eq!(seen.load(Ordering::SeqCst),2);server.abort();std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn image_generation_routes_explicit_remote_deployment_to_builtin_image_studio() {
    use std::sync::atomic::AtomicUsize;
    let deployment = "0123456789abcdef0123456789abcdef";
    let unregistered = "1123456789abcdef0123456789abcdef";
    let calls = Arc::new(AtomicUsize::new(0));
    let received = calls.clone();
    // The loopback fixture is an HTTP proxy for the fixed Image Studio origin.
    let studio = Router::new().route("/api/v1/generate", post(move |headers: HeaderMap, Json(body): Json<Value>| {
        let received = received.clone();
        async move {
            received.fetch_add(1, Ordering::SeqCst);
            assert_eq!(headers["authorization"], "Bearer fixture-vos-user");
            assert_eq!(body["model_key"], "sd-turbo");
            assert_eq!(body["prompt"], "test image");
            if body["compute_deployment_id"] == unregistered {
                return (StatusCode::CONFLICT, Json(json!({"detail":"COMPUTE_MODEL_NOT_REGISTERED"})));
            }
            assert_eq!(body["compute_deployment_id"], deployment);
            (StatusCode::ACCEPTED, Json(json!({
                "job_id":"remote-job",
                "status":"pending",
                "metadata":{"scheduler_task_id":"remote-task","compute_deployment_id":deployment},
            })))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, studio).await.unwrap() });
    let root = temp();
    let mut g = gateway(&root, Router::new());
    Arc::get_mut(&mut g).unwrap().client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
        .build().unwrap();
    let mut built_in = upstream("app-image-studio");
    built_in.protocol = "image_studio".into();
    built_in.source = "image-studio".into();
    built_in.kind = "local".into();
    built_in.base_url = "http://image-studio-backend:5000".into();
    built_in.model_prefix = "image-studio".into();
    let image = Model {endpoints: vec!["images/generations".into()], ..model("sd-turbo")};
    g.registry.lock().unwrap().put(built_in, vec![image.clone()]);
    let external = upstream("external");
    g.registry.lock().unwrap().put(external, vec![image]);
    let request = |model, target: Value| Request::builder().method("POST")
        .uri("/v1/images/generations")
        .header("content-type", "application/json")
        .header("authorization", "Bearer fixture-vos-user")
        .body(Body::from(json!({"model":model,"prompt":"test image","compute_deployment_id":target}).to_string()))
        .unwrap();
    let vos = Identity { vos_user: true, ..principal("alice") };
    let response = proxy::handle(g.clone(), vos.clone(),
        request("image-studio/sd-turbo", json!(deployment))).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let response: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(response["image_studio_job"]["metadata"]["scheduler_task_id"], "remote-task");
    for (chosen, target, identity, status) in [
        ("image-studio/sd-turbo", json!(unregistered), vos.clone(), 409),
        ("image-studio/sd-turbo", json!("ABC"), vos.clone(), 400),
        ("image-studio/sd-turbo", json!(deployment), principal("api-key-user"), 401),
        ("manual/sd-turbo", json!(deployment), vos.clone(), 400),
    ] {
        let error = proxy::handle(g.clone(), identity, request(chosen, target)).await.err().unwrap();
        assert_eq!(error.status, status);
        if status == 409 {
            assert_eq!(error.code.as_deref(), Some("COMPUTE_MODEL_NOT_REGISTERED"));
        }
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ordinary_multipart_and_binary_response_keep_their_original_mime() {
    let native=Router::new().route("/v1/audio/transcriptions",post(|h:HeaderMap,bytes:Bytes|async move{
        assert_eq!(issue_one_mime(&h),"multipart/form-data; boundary=client-boundary-issue1");let parts=proxy::multipart(&bytes,issue_one_mime(&h)).unwrap();let file=parts.iter().find(|p|p.name=="file").unwrap();assert_eq!(&bytes[file.start..file.end],b"\0\xffimage\r\nbytes");
        ([("content-type","application/octet-stream")],vec![0u8,255,3])
    }));let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let server=tokio::spawn(async move{axum::serve(listener,native).await.unwrap()});let root=temp();let g=gateway(&root,Router::new());let mut u=upstream("pass");u.kind="cloud".into();u.base_url=format!("http://{address}/v1");g.registry.lock().unwrap().put(u,vec![Model{endpoints:vec!["audio/transcriptions".into()],..model("pass")}]);
    let request=axum::http::Request::builder().method("POST").uri("/v1/audio/transcriptions").header("content-type","multipart/form-data; boundary=client-boundary-issue1").body(Body::from(issue_one_multipart("pass","file"))).unwrap();let response=proxy::handle(g,principal("alice"),request).await.unwrap();assert_eq!(response.headers()["content-type"],"application/octet-stream");assert_eq!(&axum::body::to_bytes(response.into_body(),1<<20).await.unwrap()[..],&[0u8,255,3]);server.abort();std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_provider_configuration_is_validated_and_credentials_are_scoped() {
    let good=json!({"name":"Native","base_url":"https://api.deepseek.com","protocol":"pi","provider":"deepseek","provider_credentials":{"type":"api_key","key":"private-fixture"}});
    let mut u=manage::normalize(&good).unwrap();
    assert!(u.chat_only());
    let mut row=model("model");registry::normalize_upstream_model(&mut row,&u);
    assert!(registry::supports(&u,&row,"/responses"));
    for (key,value) in [("provider",json!("unknown-provider")),("provider_credentials",json!("invalid")),("provider_credentials",json!({"type":"oauth","access":"x"}))] {
        let mut bad=good.clone();bad[key]=value;assert!(manage::normalize(&bad).is_err());
    }
    u.owner="alice".into();u.id="native".into();u.source="api".into();
    let root=temp();let mut registry=Registry::default();registry.put(u,vec![row]);
    registry.persist(&root.join("state.json")).unwrap();
    let restored=Registry::open(&root.join("state.json")).unwrap();
    assert_eq!(restored.upstreams["native"].provider_credentials["key"],"private-fixture");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(root.join("state.json")).unwrap().permissions().mode()&0o777,0o600);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn native_deepseek_end_to_end_preserves_gateway_conversion_and_privacy() {
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address=listener.local_addr().unwrap();
    let server=tokio::spawn(async move {
        axum::serve(listener,Router::new().route("/v1/chat/completions",post(|headers:HeaderMap,Json(body):Json<Value>|async move {
            assert_eq!(headers["authorization"],"Bearer fixture-private-native-key");
            assert!(!text(&body,"model").contains("manual/"));
            (StatusCode::OK,[("content-type","text/event-stream")],"data: {\"id\":\"test\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"native rust bridge\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":3,\"total_tokens\":5}}\n\ndata: [DONE]\n\n")
        }))).await.unwrap();
    });
    let root=temp();let g=gateway(&root,Router::new());
    let mut u=upstream("native");u.protocol="pi".into();u.provider="deepseek".into();u.owner="alice".into();u.visibility="private".into();u.api_key="fixture-private-native-key".into();u.base_url=format!("http://{address}/v1");
    let models=provider_runtime::models(&g,&u).await.unwrap();assert!(!models.is_empty());
    let native=models[0].id.clone();g.registry.lock().unwrap().put(u,models);
    for path in ["/v1/chat/completions","/v1/responses","/v1/messages"] {
        for stream in [false,true] {
            let body=if path.ends_with("responses"){json!({"model":format!("manual/{native}"),"input":"hello","stream":stream})}else{json!({"model":format!("manual/{native}"),"messages":[{"role":"user","content":"hello"}],"max_tokens":8,"stream":stream})};
            let request=axum::http::Request::builder().method("POST").uri(path).header("content-type","application/json").body(Body::from(serde_json::to_vec(&body).unwrap())).unwrap();
            let response=proxy::handle(g.clone(),principal("alice"),request).await.unwrap();assert_eq!(response.status(),200);
            let bytes=axum::body::to_bytes(response.into_body(),1<<20).await.unwrap();let text=String::from_utf8_lossy(&bytes);
            assert!(text.contains("native rust bridge"),"{text}");assert!(!text.contains("fixture-private-native-key"));
        }
    }
    let request=axum::http::Request::builder().uri("/api/v1/upstreams").body(Body::empty()).unwrap();
    let response=manage::handle(&g,&principal("alice"),request).await.unwrap();let bytes=axum::body::to_bytes(response.into_body(),1<<20).await.unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("fixture-private-native-key"));
    assert!(g.registry.lock().unwrap().list_models(&principal("bob")).is_empty());
    let request=axum::http::Request::builder().method("PUT").uri("/api/v1/upstreams/native").header("content-type","application/json").body(Body::from(json!({"name":"changed","base_url":"https://changed.example","kind":"cloud","protocol":"pi","provider":"deepseek"}).to_string())).unwrap();
    let rejected=manage::handle(&g,&principal("alice"),request).await.err().unwrap();assert_eq!(rejected.status,400);
    assert_eq!(g.registry.lock().unwrap().upstreams["native"].base_url,format!("http://{address}/v1"));
    assert_eq!(g.usage.lock().unwrap().len(),6);assert_eq!(g.registry.lock().unwrap().inflight["native"],0);
    let mut missing=upstream("missing-native-key");missing.protocol="pi".into();missing.provider="deepseek".into();
    let auth_error=provider_runtime::models(&g,&missing).await.err().unwrap();assert_eq!(auth_error.status,401);assert_eq!(auth_error.code.as_deref(),Some("PROVIDER_AUTH_REQUIRED"));
    server.abort();std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_services_leave_catalog_but_preserve_inflight_policy_and_manual_config() {
    let mut r=Registry::default();let now=Utc::now();
    for (id,source,healthy,deadline) in [("registered-a","registered",true,Some(now-chrono::Duration::seconds(1))),("vsub","v-sub",true,Some(now-chrono::Duration::seconds(1))),("discovered","image-studio",false,None),("manual","api",false,Some(now-chrono::Duration::seconds(1)))] {
        let mut u=upstream(id);u.source=source.into();u.healthy=healthy;u.expires_at=deadline;
        r.put(u,vec![model("echo")]);
    }
    r.inflight.insert("registered-a".into(),1);
    r.routing.insert("registered-a".into(),registry::Routing{weight:7,..Default::default()});
    r.resources.push(json!({"id":"active-reservation","state":"running"}));
    r.prune_services(now);
    for id in ["registered-a","vsub","discovered"] {assert!(!r.upstreams.contains_key(id));assert!(!r.models.contains_key(id));}
    assert!(r.upstreams.contains_key("manual"));assert_eq!(r.inflight["registered-a"],1);assert_eq!(r.routing["registered-a"].weight,7);assert_eq!(r.resources[0]["state"],"running");
    let mut manual=upstream("persistent");manual.expires_at=Some(now-chrono::Duration::days(1));assert!(manual.live(),"manually saved providers do not expire");
}

#[tokio::test]
async fn service_heartbeat_removes_offline_entries_and_full_snapshot_restores_without_expiry_error() {
    let root=temp();let g=gateway(&root,Router::new());let alice=principal("alice");
    let snapshot=json!({"service_id":"heartbeat-fixture","base_url":"http://fixture/v1","protocol":"chat_completions","model":"echo","heartbeat_timeout_seconds":90,"visibility":"private"});
    let req=|path:&str,value:Value|Request::builder().method("POST").uri(path).header("content-type","application/json").body(Body::from(value.to_string())).unwrap();
    let _=manage::handle(&g,&alice,req("/api/v1/registrations",snapshot.clone())).await.unwrap();
    let path="/api/v1/registrations/registered-heartbeat-fixture/heartbeat";
    let response=manage::handle(&g,&alice,req(path,json!({"heartbeat_timeout_seconds":120}))).await.unwrap();
    let value:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),65536).await.unwrap()).unwrap();assert_eq!(value["heartbeat_after_seconds"],40);
    assert!(manage::handle(&g,&principal("bob"),req(path,json!({"healthy":false}))).await.is_err());
    {g.registry.lock().unwrap().upstreams.get_mut("registered-heartbeat-fixture").unwrap().expires_at=Some(Utc::now()-chrono::Duration::seconds(1));}
    let cleaner=discovery::heartbeats(g.clone());
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!g.registry.lock().unwrap().upstreams.contains_key("registered-heartbeat-fixture"));cleaner.abort();
    assert!(manage::handle(&g,&principal("bob"),req(path,snapshot.clone())).await.is_err(),"offline service IDs cannot inherit another owner's routing policy");
    let restored=Registry::open(&root.join("state.json")).unwrap();assert_eq!(restored.registration_owners["registered-heartbeat-fixture"],"alice");
    let error=manage::handle(&g,&alice,req(path,json!({}))).await.err().unwrap();assert_eq!(error.code.as_deref(),Some("REGISTRATION_REQUIRED"));assert!(!error.message.contains("expired"));
    {let mut r=g.registry.lock().unwrap();for _ in 0..3{r.result("registered-heartbeat-fixture",false);}}
    let _=manage::handle(&g,&alice,req(path,snapshot)).await.unwrap();
    assert!(!g.registry.lock().unwrap().breaker.contains_key("registered-heartbeat-fixture"));
    assert_eq!(g.registry.lock().unwrap().list_models(&alice).len(),1);
    let _=manage::handle(&g,&alice,req(path,json!({"healthy":false}))).await.unwrap();assert!(g.registry.lock().unwrap().list_models(&alice).is_empty());
    let _=manage::handle(&g,&alice,req(path,json!({"healthy":false}))).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unavailable_discovered_builtin_is_hidden_but_readiness_remains_retryable() {
    let root=temp();let g=gateway(&root,Router::new());let mut u=upstream("v-scheduler/ollama-qa");u.source="v-scheduler".into();u.healthy=false;
    {let mut r=g.registry.lock().unwrap();r.put(u.clone(),vec![model("echo")]);r.prune_services(Utc::now());assert!(!r.upstreams.contains_key(&u.id));}
    assert_eq!(readiness::snapshot(&g)["backends"]["qa"],"unavailable");assert_eq!(g.local_model_readiness("v-scheduler/ollama-qa/echo").unwrap_err().code.as_deref(),Some("UPSTREAM_UNAVAILABLE"));
    u.healthy=true;g.registry.lock().unwrap().put(u,vec![model("echo")]);assert_eq!(readiness::snapshot(&g)["backends"]["qa"],"ready");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn management_catalog_keeps_each_upstream_while_inference_deduplicates() {
    let root=temp();let g=gateway(&root,Router::new());
    {let mut r=g.registry.lock().unwrap();for key in ["primary","backup"] {let mut u=upstream(key);u.owner="alice".into();u.visibility="private".into();r.put(u,vec![model("same-model")]);}}
    let request=||axum::http::Request::builder().uri("/api/v1/models").body(Body::empty()).unwrap();
    let response=manage::handle(&g,&principal("alice"),request()).await.unwrap();
    let body:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1<<20).await.unwrap()).unwrap();
    assert_eq!(body["models"].as_array().unwrap().len(),3);
    assert!(body["models"].as_array().unwrap().iter().any(|m|m["upstream_id"]=="backup"));
    assert_eq!(g.registry.lock().unwrap().list_models(&principal("alice")).len(),1);
    let response=manage::handle(&g,&principal("bob"),request()).await.unwrap();
    let body:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1<<20).await.unwrap()).unwrap();
    assert_eq!(body["models"].as_array().unwrap().len(),1);
    assert_eq!(body["models"][0]["id"],"auto");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn models_dev_catalog_uses_real_management_routes_and_keeps_sdk_metadata_boundaries(){
 let root=temp();let g=gateway(&root,Router::new());
 for path in ["/api/v1/provider-catalog","/api/v1/provider-catalog/deepinfra"]{assert_eq!(route(path,"GET").unwrap()["auth"],"manage");assert_eq!(dispatch(g.clone(),Request::builder().uri(path).body(Body::empty()).unwrap()).await.err().unwrap().status,401);let response=manage::handle(&g,&principal("alice"),Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();assert_eq!(response.status(),200);}
 let fixture=models_dev::Catalog::parse(br#"{"deepinfra":{"env":["API_KEY"],"models":{"chat":{"type":"chat","capabilities":{"tools":{"supported":false},"reasoning":{"supported":true}},"api":{"chat-completions":{"base_url":"https://example.invalid/v1"}}},"image":{"type":"image","api":{"images":{"base_url":"https://example.invalid/v1"}}}}}}"#).unwrap();*g.models_dev.value.write().unwrap()=Arc::new(fixture);
 let mut u=upstream("fixture");u.provider="deepinfra".into();u.protocol="chat_completions".into();let rows=models_dev::fallback_models(&g,&u);assert_eq!(rows.len(),1);assert_eq!(rows[0].id,"chat");assert!(!rows[0].capabilities.contains(&"tools".into()));let mut manual=rows[0].clone();manual.capabilities=vec!["tools".into()];manual.metadata_override=true;models_dev::enrich_model(&g,&u,&mut manual);assert_eq!(manual.capabilities,vec!["tools"]);
 std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn compatible_models_api_falls_back_only_when_unsupported_and_honors_real_metadata(){
 let app=Router::new().route("/unsupported/models",axum::routing::get(||async{StatusCode::NOT_FOUND})).route("/denied/models",axum::routing::get(||async{StatusCode::UNAUTHORIZED})).route("/explicit/models",axum::routing::get(||async{Json(json!({"data":[{"id":"fixture","kind":"embedding","capabilities":["embedding"],"endpoints":["embeddings"]}]}))}));let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap()});let root=temp();let g=gateway(&root,Router::new());let catalog=models_dev::Catalog::parse(br#"{"fixture-provider":{"models":{"fixture":{"api":{"chat-completions":{"base_url":"https://fixture.invalid/v1"}},"capabilities":{"tools":{"supported":true}}}}}}"#).unwrap();*g.models_dev.value.write().unwrap()=Arc::new(catalog);let mut u=upstream("fixture");u.provider="fixture-provider".into();u.protocol="chat_completions".into();u.base_url=format!("http://{addr}/unsupported");assert!(!manage::models(&g,&u).await.unwrap().is_empty());u.base_url=format!("http://{addr}/denied");assert!(manage::models(&g,&u).await.is_err());u.base_url=format!("http://{addr}/explicit");let rows=manage::models(&g,&u).await.unwrap();assert_eq!(rows[0].capabilities,vec!["embedding"]);assert_eq!(rows[0].endpoints,vec!["embeddings"]);task.abort();std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn registered_provider_metadata_is_optional_and_explicit_capabilities_win() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let catalog = models_dev::Catalog::parse(br#"{"fixture-provider":{"models":{"fixture":{"api":{"chat-completions":{"base_url":"https://fixture.invalid/v1"}},"capabilities":{"tools":{"supported":true}}}}}}"#).unwrap();
    *g.models_dev.value.write().unwrap() = Arc::new(catalog);
    for (service, declared) in [("catalog-default", false), ("explicit-embedding", true)] {
        let mut value = json!({"service_id":service,"provider":"fixture-provider","protocol":"chat_completions","base_url":"https://fixture.invalid/v1","models":[{"id":"fixture"}]});
        if declared {
            value["models"][0]["capabilities"] = json!(["embedding"]);
            value["models"][0]["endpoints"] = json!(["embeddings"]);
        }
        let req = Request::builder().method("POST").uri("/api/v1/registrations").header("content-type", "application/json").body(Body::from(value.to_string())).unwrap();
        manage::handle(&g, &principal("alice"), req).await.unwrap();
    }
    let r = g.registry.lock().unwrap();
    let defaults = r.models.get("registered-catalog-default").unwrap();
    assert!(defaults[0].capabilities.contains(&"tools".into()));
    let explicit = r.models.get("registered-explicit-embedding").unwrap();
    assert_eq!(explicit[0].capabilities, vec!["embedding"]);
    assert_eq!(explicit[0].endpoints, vec!["embeddings"]);
    drop(r);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn registration_direct_and_ui_routing_share_one_persisted_setting() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut admin = principal("alice"); admin.admin = true;
    let request = |method: &str, path: &str, body: Value| axum::http::Request::builder()
        .method(method).uri(path).header("content-type", "application/json")
        .body(Body::from(body.to_string())).unwrap();
    let mut registration = json!({"service_id":"parity","protocol":"chat_completions","base_url":"http://fixture/v1","model":"echo","scheduler":{"mode":"direct"}});
    let response = manage::handle(&g, &admin, request("POST", "/api/v1/registrations", registration.clone())).await.unwrap();
    let view: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(),65536).await.unwrap()).unwrap();
    assert_eq!(view["upstream"]["routing"]["direct"],true, "the UI must see registration direct enabled");
    assert!(view["upstream"]["scheduler"].is_null(), "do not expose two independent direct flags");
    {
        let mut r = g.registry.lock().unwrap();
        r.routing.get_mut("registered-parity").unwrap().max_inflight = 1;
        r.inflight.insert("registered-parity".into(), 9);
        for _ in 0..3 { r.result("registered-parity", false); }
        assert!(r.acquire("registered/echo", "/chat/completions", "", &admin).is_ok(), "registration direct must bypass the same concurrency and circuit checks as UI direct");
    }
    let routing = json!({"weight":2,"max_inflight":1,"disabled":false,"direct":false});
    manage::handle(&g,&admin,request("PUT","/api/v1/upstreams/registered-parity/routing",routing.clone())).await.unwrap();
    {
        let mut r = g.registry.lock().unwrap();
        assert!(!r.routing["registered-parity"].direct);
        assert!(r.upstreams["registered-parity"].scheduler.is_none());
        assert!(r.acquire("registered/echo", "/chat/completions", "", &admin).is_err(), "UI off must restore normal routing checks");
    }
    // A normal heartbeat must not silently restore the old registration value.
    manage::handle(&g,&admin,request("POST","/api/v1/registrations/registered-parity/heartbeat",registration.clone())).await.unwrap();
    assert!(!g.registry.lock().unwrap().routing["registered-parity"].direct);
    // A restart removes ephemeral discovery but retains the routing choice.
    *g.registry.lock().unwrap() = Registry::open(&root.join("state.json")).unwrap();
    manage::handle(&g,&admin,request("POST","/api/v1/registrations/registered-parity/heartbeat",registration.clone())).await.unwrap();
    assert!(!g.registry.lock().unwrap().routing["registered-parity"].direct, "recovery snapshot must preserve the saved UI choice");
    // Explicit re-registration and API/UI routing edits are both authoritative.
    manage::handle(&g,&admin,request("POST","/api/v1/registrations",registration.clone())).await.unwrap();
    assert!(g.registry.lock().unwrap().routing["registered-parity"].direct);
    registration["scheduler"] = json!({"mode":"cloud"});
    manage::handle(&g,&admin,request("POST","/api/v1/registrations",registration)).await.unwrap();
    let r = Registry::open(&root.join("state.json")).unwrap();
    assert!(!r.routing["registered-parity"].direct);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn model_speed_measures_first_and_last_payload_separately_and_filters_failures() {
    use futures_util::stream;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let fixture = Router::new().route("/v1/chat/completions", post(|Json(request): Json<Value>| async move {
        if request["stream"] != true {
            return Json(json!({"choices":[{"message":{"content":"once"}}],"usage":{"completion_tokens":5}})).into_response();
        }
        assert_eq!(request["stream_options"]["include_usage"], true);
        let prompt = request["messages"][0]["content"].as_str().unwrap();
        let usage = if prompt == "no usage" { "" } else { "data: {\"choices\":[],\"usage\":{\"completion_tokens\":5}}\n\n" };
        let end = if prompt == "error" { "data: {\"error\":{\"message\":\"failed\"}}\n\n" } else { "data: [DONE]\n\n" };
        let frames = vec![
            (0, "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n"),
            (35, "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n"),
            (15, "data: {\"choices\":[{\"delta\":{\"content\":\"last\"}}]}\n\n"),
            (5, usage), (5, end),
        ];
        let chunks = stream::iter(frames).then(|(delay, frame)| async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            Ok::<_, std::io::Error>(frame)
        });
        ([( "content-type", "text/event-stream")], Body::from_stream(chunks)).into_response()
    }));
    let task = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut u = upstream("fixture");
    u.source = "modelinfer".into();
    u.base_url = format!("http://{address}/v1");
    g.registry.lock().unwrap().put(u, vec![model("echo")]);
    let mut other = upstream("other");
    other.visibility = "private".into();
    other.owner = "bob".into();
    g.registry.lock().unwrap().put(other, vec![model("echo")]);
    let identity = principal("alice");
    for (prompt, stream) in [("success", true), ("no usage", true), ("error", true), ("ordinary", false)] {
        let request = Request::builder().method("POST").uri("/v1/chat/completions")
            .header("content-type", "application/json").header("x-vrouter-upstream", "fixture")
            .body(Body::from(json!({"model":"echo","stream":stream,"messages":[{"role":"user","content":prompt}]}).to_string())).unwrap();
        let response = proxy::handle(g.clone(), identity.clone(), request).await.unwrap();
        axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    }
    let path = "/api/v1/model-speed?upstream_id=fixture&model=echo";
    let response = manage::handle(&g, &identity, Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
    let data: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap()).unwrap();
    let points = data["points"].as_array().unwrap();
    assert_eq!(points.len(), 2);
    assert!(points[0]["ttft_ms"].as_f64().unwrap() >= 30.0);
    let generation = points[0]["generation_ms"].as_f64().unwrap();
    assert!(generation >= 10.0);
    assert!((points[0]["tokens_per_second"].as_f64().unwrap() - 4000.0 / generation).abs() < 1e-8);
    assert!(points[1]["tokens_per_second"].is_null() && points[1]["ttft_ms"].is_number());
    assert!(points.iter().all(|point| point["last_output_at"].is_string()));
    assert!(points.iter().all(|point| point.get("user").is_none()));
    let throughput = data["throughput_by_concurrency"].as_array().unwrap();
    assert_eq!(throughput.len(), 1);
    assert_eq!(throughput[0]["concurrency"], 1);
    assert!((throughput[0]["aggregate_tokens_per_second"].as_f64().unwrap() - 4000.0 / generation).abs() < 1e-8);
    let private = Request::builder().uri("/api/v1/model-speed?upstream_id=other&model=echo").body(Body::empty()).unwrap();
    assert_eq!(manage::handle(&g, &identity, private).await.unwrap_err().status, StatusCode::NOT_FOUND);
    let restored = usage::Usage::open(&root.join("usage.jsonl")).unwrap();
    let mut persisted = restored.speed("fixture", "echo", |_| true);
    let mut expected = data;
    let persisted_points = persisted["points"].as_array_mut().unwrap();
    let expected_points = expected["points"].as_array_mut().unwrap();
    assert_eq!(persisted_points.len(), expected_points.len());
    for (actual, expected) in persisted_points.iter_mut().zip(expected_points) {
        for field in ["ttft_ms", "generation_ms", "tokens_per_second"] {
            if let (Some(a), Some(b)) = (actual[field].as_f64(), expected[field].as_f64()) {
                // JSON parsing may round a floating-point timing by one ULP.
                assert!((a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0), "{field}: {a} != {b}");
                actual[field] = expected[field].clone();
            }
        }
    }
    let actual_rate = persisted["throughput_by_concurrency"][0]["aggregate_tokens_per_second"].as_f64().unwrap();
    let expected_rate = expected["throughput_by_concurrency"][0]["aggregate_tokens_per_second"].as_f64().unwrap();
    assert!((actual_rate - expected_rate).abs() <= 4.0 * f64::EPSILON * actual_rate.max(expected_rate));
    persisted["throughput_by_concurrency"][0]["aggregate_tokens_per_second"] =
        expected["throughput_by_concurrency"][0]["aggregate_tokens_per_second"].clone();
    assert_eq!(persisted, expected);
    task.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn anthropic_upstream_detects_and_persists_auth_independently_of_client_headers() {
    use sha2::{Digest, Sha256};

    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed = seen.clone();
    let app = Router::new()
        .route("/{mode}/models", axum::routing::get(move |
            axum::extract::Path(mode): axum::extract::Path<String>, h: HeaderMap,
        | {
            let observed = observed.clone();
            async move {
                let header = if h.get("authorization").is_some_and(|v| v == "Bearer fixture-upstream") && !h.contains_key("x-api-key") {
                    "bearer"
                } else if h.get("x-api-key").is_some_and(|v| v == "fixture-upstream") && !h.contains_key("authorization") {
                    "x_api_key"
                } else {
                    "none"
                };
                observed.lock().unwrap().push(header.into());
                match mode.as_str() {
                    "broken" => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({}))),
                    "public" => (StatusCode::OK, Json(json!({"data":[{"id":format!("{mode}-echo")}]}))),
                    _ if mode == header => (StatusCode::OK, Json(json!({"data":[{"id":format!("{mode}-echo")}]}))),
                    _ => (StatusCode::UNAUTHORIZED, Json(json!({}))),
                }
            }
        }))
        .route("/{mode}/messages", post(|axum::extract::Path(mode): axum::extract::Path<String>, h: HeaderMap, Json(body): Json<Value>| async move {
            if mode == "bearer" {
                assert_eq!(h["authorization"], "Bearer fixture-upstream");
                assert!(!h.contains_key("x-api-key"));
            } else {
                assert_eq!(h["x-api-key"], "fixture-upstream");
                assert!(!h.contains_key("authorization"));
            }
            assert_eq!(h["anthropic-version"], "2023-06-01");
            assert_eq!(body["model"], format!("{mode}-echo"));
            Json(json!({"id":"msg_1","type":"message","role":"assistant","model":"echo","content":[{"type":"text","text":"native reply"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":2}}))
        }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    let alice = principal("alice");
    let token = "fixture-downstream";
    g.identities.lock().unwrap().insert(
        format!("{:x}", Sha256::digest(token)), (alice.clone(), std::time::Instant::now()),
    );
    for (mode, override_mode, expected, headers) in [
        ("bearer", "auto", Some("bearer"), &["x_api_key", "bearer"][..]),
        ("x_api_key", "auto", Some("x_api_key"), &["x_api_key", "none"][..]),
        ("public", "auto", None, &["x_api_key", "none"][..]),
        ("broken", "auto", None, &["x_api_key"][..]),
        ("bearer", "x_api_key", None, &["x_api_key"][..]),
    ] {
        seen.lock().unwrap().clear();
        let request = Request::builder().method("POST").uri("/api/v1/upstreams")
            .header("content-type", "application/json").body(Body::from(json!({
                "name":mode,"kind":"cloud","base_url":format!("http://{address}/{mode}"),
                "protocol":"anthropic","visibility":"private","api_key":"fixture-upstream","auth_mode":override_mode,
            }).to_string())).unwrap();
        let response = manage::handle(&g, &alice, request).await;
        assert_eq!(&*seen.lock().unwrap(), headers);
        if mode == "broken" || override_mode != "auto" {
            assert_eq!(response.err().unwrap().status, 502);
            continue;
        }
        let bytes = axum::body::to_bytes(response.unwrap().into_body(), 65536).await.unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("fixture-upstream"));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["detected_auth_mode"], json!(expected));
    }
    let restored = Registry::open(&g.state_path).unwrap();
    assert_eq!(restored.upstreams["bearer"].detected_auth_mode, Some(registry::UpstreamAuth::Bearer));
    let model_ids = ["bearer", "x-api-key"].map(|id| restored.models[id][0].qualified.clone());
    *g.registry.lock().unwrap() = restored;
    for model_id in model_ids {
        for (header, value) in [("authorization", format!("Bearer {token}")), ("x-api-key", token.into())] {
            let req = Request::builder().method("POST").uri("/v1/messages")
                .header(header, value).header("content-type", "application/json")
                .body(Body::from(json!({"model":model_id,"max_tokens":8,"messages":[{"role":"user","content":"hello"}]}).to_string())).unwrap();
            let response = super::handle(State(g.clone()), req).await;
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
            assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
            assert!(String::from_utf8_lossy(&bytes).contains("native reply"));
        }
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn scheduler_reasoning_control_is_explicit_and_applies_to_any_model() {
    let control = json!({"format":"openai","efforts":{"off":"none","medium":"middle"},"default":"medium"});
    let raw = json!({"models":[{"id":"new-model","reasoning_control":control}]});
    let models = super::manage::select_models(&raw, vec![]).expect("declared model");
    assert_eq!(json!(&models[0])["reasoning_control"],control);
    let inherited = registry::ModelMetadata::from_model(&models[0]);
    let mut rediscovered = Model { id: "new-model".into(), ..Default::default() };
    inherited.apply(&mut rediscovered, true);
    assert_eq!(json!(&rediscovered)["reasoning_control"],control);
    let root = temp();
    let gateway = gateway(&root, Router::new());
    gateway.registry.lock().unwrap().put(upstream("fixture"), vec![rediscovered, model("regular")]);
    let request = Request::builder().uri("/v1/models").body(Body::empty()).unwrap();
    let response = proxy::handle(gateway, principal("alice"), request).await.unwrap();
    let catalog: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap()).unwrap();
    let rows = catalog["data"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["id"].as_str().is_some_and(|id| id.ends_with("/new-model")) && row["reasoning_control"] == control));
    assert!(rows.iter().any(|row| row["id"].as_str().is_some_and(|id| id.ends_with("/regular")) && row.get("reasoning_control").is_none()));
    std::fs::remove_dir_all(root).unwrap();
    for invalid in [
        json!({"format":"unknown","efforts":{"high":"high"}}),
        json!({"format":"openai","efforts":{"off":"none"}}),
        json!({"format":"openai","efforts":{"high":null}}),
        json!({"format":"openai","efforts":{"high":"high"},"default":"max"}),
    ] {
        assert!(registry::ReasoningControl::parse(&invalid).is_none());
    }
}

#[tokio::test]
async fn unified_ocr_routes_each_wire_protocol_and_preserves_legacy_immich() {
    const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nfixture";
    let service = Router::new()
        .route("/predict", post(|headers: HeaderMap, image: Bytes| async move {
            let parts = proxy::multipart(&image, issue_one_mime(&headers)).unwrap();
            let entries = parts.iter().find(|p| p.name == "entries").unwrap();
            let request: Value = serde_json::from_slice(&image[entries.start..entries.end]).unwrap();
            assert_eq!(request["ocr"]["recognition"]["modelName"], "plain-native");
            let file = parts.iter().find(|p| p.name == "image").unwrap();
            assert_eq!(&image[file.start..file.end], IMAGE);
            Json(json!({"ocr":{"text":["detected"],"box":[0.1,0.2,0.8,0.2,0.8,0.4,0.1,0.4],"textScore":[0.9]}}))
        }))
        .route("/ocr", post(|Json(body): Json<Value>| async move {
            use base64::Engine as _;
            let image = base64::engine::general_purpose::STANDARD.decode(body["file"].as_str().unwrap()).unwrap();
            if image.ends_with(b"denied") {
                return (StatusCode::UNAUTHORIZED, "private upstream diagnostic").into_response();
            }
            assert_eq!(image, IMAGE);
            assert_eq!(body["fileType"], 1);
            assert_eq!(body["visualize"], false);
            assert!(body.get("model").is_none());
            Json(json!({"errorCode":0,"result":{"ocrResults":[{
                "prunedResult":{"rec_texts":["detected"],"rec_polys":[[[1,2],[8,2],[8,4],[1,4]]],"rec_scores":[0.8]}
            }]}})).into_response()
        }))
        .route("/chat/completions", post(|Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "vision-chat");
            assert_eq!(body["stream"], false);
            assert!(body["messages"][0]["content"][1]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,"));
            Json(json!({"choices":[{"finish_reason":"stop","message":{"content":"detected"}}]}))
        }))
        .route("/responses", post(|Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "vision-responses");
            assert_eq!(body["store"], false);
            assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
            Json(json!({"status":"completed","output":[
                {"type":"reasoning"},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"detected"}]}
            ]}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let root = temp();
    let g = gateway(&root, Router::new());
    for (id, protocol, endpoints) in [
        ("plain-native", "ml_server", vec!["ml/predictions"]),
        ("pipeline", "paddleocr", vec![]),
        ("vision-chat", "chat_completions", vec!["chat_completions"]),
        ("vision-responses", "openai", vec!["responses"]),
    ] {
        let mut u = upstream(id);
        u.protocol = protocol.into();
        u.kind = "cloud".into();
        u.base_url = format!("http://{address}");
        let rows = vec![Model { capabilities: vec!["ocr".into()],
            endpoints: endpoints.into_iter().map(str::to_owned).collect(), ..model(id) }];
        let mut registry = g.registry.lock().unwrap();
        registry.put(u, rows);
        assert!(registry.models[id][0].endpoints.contains(&"ocr".into()));
    }
    let mut plain = upstream("text-only");
    plain.kind = "cloud".into();
    plain.base_url = format!("http://{address}");
    g.registry.lock().unwrap().put(plain, vec![model("text-only")]);
    let call = |path: &str, id: &str, image: &[u8]| {
        let fields = [
            ("model", if id == "auto" { "auto".into() } else { format!("manual/{id}") }.into_bytes(), None, None),
            ("image", image.to_vec(), Some("scan.png".into()), Some("image/png".into())),
        ];
        let (body, mime) = adapters::form(&fields);
        Request::builder().method("POST").uri(path).header("content-type", mime)
            .body(Body::from(body)).unwrap()
    };
    for (id, space, confidence) in [
        ("plain-native", json!("normalized"), json!(0.9)), ("pipeline", json!("pixels"), json!(0.8)),
        ("vision-chat", Value::Null, Value::Null), ("vision-responses", Value::Null, Value::Null),
    ] {
        let response = dispatch(g.clone(), call("/v1/ocr", id, IMAGE)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let raw = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
        let value: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(value["object"], "ocr.result");
        assert_eq!(value["model"], format!("manual/{id}"));
        assert_eq!(value["text"], "detected");
        assert_eq!(value["coordinate_space"], space);
        assert_eq!(value["blocks"][0]["confidence"], confidence);
        if space.is_null() {
            assert!(value["blocks"][0]["polygon"].is_null());
        } else {
            assert_eq!(value["blocks"][0]["polygon"].as_array().unwrap().len(), 4);
        }
    }
    let denied = dispatch(g.clone(), call("/v1/ocr", "pipeline", b"\x89PNG\r\n\x1a\ndenied"))
        .await.err().unwrap();
    assert_eq!(denied.status, StatusCode::BAD_GATEWAY);
    assert_eq!(denied.code.as_deref(), Some("UPSTREAM_AUTH_FAILED"));
    assert_eq!(denied.upstream.as_deref(), Some("pipeline"));
    assert!(denied.upstream_responded);
    assert!(!denied.message.contains("private upstream diagnostic"));

    let admin = Identity { admin: true, ..principal("admin") };
    let config = json!({
        "allow_cloud":true,
        "candidates":[{"model":"manual/text-only","upstream_id":"text-only"}],
        "capability_candidates":{"ocr":[{"model":"manual/pipeline","upstream_id":"pipeline"}]}
    });
    let mut wrong = config.clone();
    wrong["capability_candidates"]["ocr"] = json!([{"model":"manual/text-only","upstream_id":"text-only"}]);
    assert_eq!(auto::configure(&g, &admin, wrong).err().unwrap().status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut saved = auto::configure(&g, &admin, config).unwrap();
    saved.as_object_mut().unwrap().remove("capability_candidates");
    let preserved = auto::configure(&g, &admin, saved).unwrap();
    assert_eq!(preserved["capability_candidates"]["ocr"][0]["model"], "manual/pipeline");

    let response = dispatch(g.clone(), call("/v1/ocr", "auto", IMAGE)).await.unwrap();
    assert_eq!(response.headers()["x-vscheduler-auto-model"], "manual/pipeline");
    assert_eq!(response.headers()["x-vrouter-routing"], "auto");
    let raw = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap()["text"], "detected");
    g.registry.lock().unwrap().routing.entry("pipeline".into()).or_default().disabled = true;
    let error = dispatch(g.clone(), call("/v1/ocr", "auto", IMAGE)).await.err().unwrap();
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    g.registry.lock().unwrap().routing.entry("pipeline".into()).or_default().disabled = false;

    let mut prediction = call("/v1/ml/predictions", "auto", IMAGE);
    prediction.headers_mut().insert("x-vscheduler-auto-capability", "ocr".parse().unwrap());
    let response = dispatch(g.clone(), prediction).await.unwrap();
    assert_eq!(response.headers()["x-vscheduler-auto-model"], "manual/plain-native");
    let error = dispatch(g.clone(), call("/v1/ml/predictions", "auto", IMAGE)).await.err().unwrap();
    assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);

    let legacy = dispatch(g.clone(), call("/v1/ml/predictions", "plain-native", IMAGE)).await.unwrap();
    let raw = axum::body::to_bytes(legacy.into_body(), 65536).await.unwrap();
    let value: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(value["ocr"]["text"], json!(["detected"]));
    for request in [call("/v1/ocr", "text-only", IMAGE), call("/v1/ocr", "pipeline", b"not an image")] {
        assert_eq!(dispatch(g.clone(), request).await.err().unwrap().status, StatusCode::BAD_REQUEST);
    }
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn paddleocr_can_register_one_model_without_a_models_endpoint() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let declare = |model: Value| {
        Request::builder().method("POST").uri("/api/v1/upstreams").header("content-type", "application/json")
            .body(Body::from(json!({"name":"Scanner","base_url":"http://fixture.invalid:8080","protocol":"paddleocr","models":model}).to_string())).unwrap()
    };
    let accepted = manage::handle(&g, &principal("alice"), declare(json!([{"id":"invoice-scan"}]))).await.unwrap();
    assert_eq!(accepted.status(), StatusCode::CREATED);
    let invalid = manage::handle(&g, &principal("alice"), declare(json!(["invoice-scan","second"]))).await.err().unwrap();
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(g.registry.lock().unwrap().models["scanner"][0].endpoints, vec!["ocr"]);
    std::fs::remove_dir_all(root).unwrap();
}


#[tokio::test]
async fn v_lens_auto_has_a_reserved_catalog_id_and_an_ocr_only_route() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let body = json!({
        "service_id": "v-lens-auto", "name": "V-Lens Auto", "protocol": "paddleocr",
        "base_url": ocr::V_LENS_AUTO_ORIGIN, "api_key": "fixture-service-key",
        "models": [{"id": "v-lens-auto", "capabilities": ["ocr"], "endpoints": ["ocr"]}],
        "scheduler": {"mode": "direct"}
    });
    let request = |value: &Value| Request::builder().method("POST").uri("/api/v1/registrations")
        .header("content-type", "application/json").body(Body::from(value.to_string())).unwrap();
    let caller = principal("alice");
    let admin = Identity { admin: true, ..principal("admin") };
    assert_eq!(manage::handle(&g, &caller, request(&body)).await.err().unwrap().status, StatusCode::FORBIDDEN);
    let mut wrong_origin = body.clone();
    wrong_origin["base_url"] = json!("http://other:18080/ocr-auto");
    assert_eq!(manage::handle(&g, &admin, request(&wrong_origin)).await.err().unwrap().status, StatusCode::BAD_REQUEST);
    assert!(manage::handle(&g, &admin, request(&body)).await.unwrap().status().is_success());
    let response = proxy::handle(g.clone(), caller.clone(), Request::builder().uri("/v1/models").body(Body::empty()).unwrap()).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(catalog["data"].as_array().unwrap().iter().any(|row| row["id"] == "v-lens-auto"));
    {
        let mut r = g.registry.lock().unwrap();
        let (upstream, model) = r.acquire("v-lens-auto", "/ocr", "", &caller).ok().unwrap();
        assert_eq!(model, "v-lens-auto");
        assert!(ocr::v_lens_auto(&upstream, &model));
        assert!(r.acquire("v-lens-auto", "/chat/completions", "", &caller).is_err());
    }
    assert_eq!(auto::resolve_capability(&g, &caller, &HeaderMap::new(), "/ocr").err().unwrap().status, StatusCode::SERVICE_UNAVAILABLE);
    let config = json!({"capability_candidates":{"ocr":[{"model":"v-lens-auto","upstream_id":ocr::V_LENS_AUTO_UPSTREAM}]}});
    auto::configure(&g, &admin, config).ok().unwrap();
    assert_eq!(auto::resolve_capability(&g, &caller, &HeaderMap::new(), "/ocr").ok().unwrap().resolved_model, "v-lens-auto");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ollama_ocr_architecture_is_not_a_conversation_model() {
    assert!(ocr::ollama_ocr_metadata(&json!({
        "model_info": {"general.architecture": "glmocr"},
        "capabilities": ["completion", "vision", "tools"]
    })));
    assert!(ocr::ollama_ocr_metadata(&json!({
        "model_info": {"general.architecture": "paddleocr"},
        "details": {"family": "paddleocr"},
        "capabilities": ["completion", "vision"]
    })));
    assert!(!ocr::ollama_ocr_metadata(&json!({
        "model_info": {"general.architecture": "qwen3vl"},
        "capabilities": ["completion", "vision", "tools"]
    })));

    let identity = principal("caller");
    let mut qa = upstream("qa");
    qa.protocol = "ollama".into();
    qa.source = "v-scheduler".into();
    let mut registry = Registry::default();
    let vision = |id| Model {
        capabilities: vec!["chat".into(), "completion".into(), "tools".into(), "vision".into()],
        endpoints: vec!["chat_completions".into()],
        ..model(id)
    };
    registry.put(
        qa.clone(),
        vec![
            vision("glm-ocr:q8_0"),
            vision("paddleocr-vl:latest"),
            vision("hf.co/PaddlePaddle/PaddleOCR-VL-1.6-GGUF:latest"),
            vision("qwen3-vl:8b"),
        ],
    );
    for (idx, id) in [
        (0, "glm-ocr:q8_0"),
        (1, "paddleocr-vl:latest"),
        (2, "hf.co/PaddlePaddle/PaddleOCR-VL-1.6-GGUF:latest"),
    ] {
        let ocr = &registry.models[&qa.id][idx];
        assert_eq!(ocr.capabilities, ["ocr", "vision"], "model {id}");
        assert_eq!(ocr.endpoints, ["ocr"], "model {id}");
        assert_eq!(ocr.kind, "unknown", "model {id}");
        let catalog_path = discovery::ollama_catalog_endpoint("qa", ocr);
        assert_eq!(catalog_path, "/ocr");
        assert!(registry::supports(&qa, ocr, catalog_path));
        for path in ["/chat/completions", "/responses", "/messages", "/completions"] {
            let error = registry.acquire(id, path, &qa.id, &identity).err().unwrap();
            assert_eq!(error.status, StatusCode::BAD_REQUEST);
        }
    }
    for path in ["/chat/completions", "/responses", "/messages", "/completions"] {
        assert!(registry.acquire("manual/glm-ocr:q8_0", path, "", &identity).is_err());
    }
    assert!(registry.acquire("qwen3-vl:8b", "/chat/completions", &qa.id, &identity).is_ok());
    let mut child = qa.clone();
    child.source = "ollama-node".into();
    child.protocol = "chat_completions".into();
    for id in [
        "glm-ocr:q8_0",
        "paddleocr-vl:latest",
        "hf.co/PaddlePaddle/PaddleOCR-VL-1.6-GGUF:latest",
    ] {
        let mut child_ocr = vision(id);
        registry::normalize_upstream_model(&mut child_ocr, &child);
        assert_eq!(child_ocr.endpoints, ["ocr"], "child model {id}");
        assert!(!registry::supports(&child, &child_ocr, "/chat/completions"));
        assert!(registry::supports(&child, &child_ocr, "/ocr"));
    }
}

#[tokio::test]
async fn image_deployment_alias_does_not_require_a_local_model() {
    let deployment = "0123456789abcdef0123456789abcdef";
    let alias = format!("image-studio/studio-model@compact@deployment-{deployment}");
    let studio = Router::new()
        .route("/api/v1/scheduler/key-deployments/placements", axum::routing::get(move |headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer fixture");
            Json(json!([{
                "model_id":"studio-model@compact","deployment_id":deployment,"node_id":"spark",
                "executor_id":"image-executor","node_name":"Spark","model_kind":"unknown",
                "endpoints":["images/generations"],"capabilities":["image_generation"]
            }]))
        }))
        .route("/api/v1/generate", post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer fixture");
            assert!(!headers.contains_key("x-vscheduler-key-subject"));
            assert_eq!(body["model_key"], "studio-model");
            assert_eq!(body["model_variant"], "compact");
            assert_eq!(body["compute_deployment_id"], deployment);
            assert_eq!(body["prompt"], "synthetic");
            Json(json!({
                "job_id":"job_20261209_142000_12345678","status":"queued","user_key":"private-owner",
                "metadata":{"compute_node_id":"spark"}
            }))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, studio).await.unwrap() });
    let root = temp();
    let mut g = gateway(&root, Router::new());
    Arc::get_mut(&mut g).unwrap().client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
        .build().unwrap();
    let mut studio = upstream("app-image-studio");
    studio.protocol = "image_studio".into();
    studio.source = "image-studio".into();
    studio.base_url = "http://image-studio-backend:5000".into();
    g.registry.lock().unwrap().put(studio, vec![]);
    let user = Identity { vos_user: true, ..principal("alice") };
    let request = |path, input: Value| {
        Request::builder().uri(path).method("POST")
            .header("content-type", "application/json")
            .header("authorization", "Bearer fixture")
            .body(Body::from(input.to_string())).unwrap()
    };
    let result = proxy::handle(g.clone(), user.clone(), request("/v1/images/generations", json!({
        "model":alias,"prompt":"synthetic"
    }))).await.unwrap();
    assert_eq!(result.status(), StatusCode::ACCEPTED);
    let body = axum::body::to_bytes(result.into_body(), 1 << 18).await.unwrap();
    let receipt: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(receipt["image_studio_job"]["execution_placement"]["node_id"], "spark");
    assert!(receipt["image_studio_job"].get("user_key").is_none());
    let error = proxy::handle(g.clone(), user, request("/v1/videos/generations", json!({
        "model":alias,"prompt":"synthetic"
    }))).await.err().unwrap();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    let wrong = Identity {
        api_key_id: Some("key-for-another-model".into()),
        key_models: Some(vec!["image-studio/studio-model@deployment-1123456789abcdef0123456789abcdef".into()]),
        ..principal("alice")
    };
    let error = proxy::handle(g, wrong, request("/v1/images/generations", json!({
        "model":alias,"prompt":"synthetic"
    }))).await.err().unwrap();
    assert_eq!(error.status, StatusCode::FORBIDDEN);
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn remote_ollama_admission_keeps_model_digest_and_node_origin_bound() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::PermissionsExt;
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut remote = upstream("ollama-node-worker-a-qa");
    remote.source = "ollama-node".into();
    remote.role = "generate".into();
    remote.base_url = "http://fixture/nodes/worker-a/ollama-bundle/owner/qa/v1".into();
    let model = "fixture:small";
    let key = format!("{}/{model}", remote.id);
    let bindings = root.join("ollama-bindings");
    let path = bindings.join(format!("{:x}.json", Sha256::digest(key.as_bytes())));
    assert!(!lease::remote_binding_ready(&g, &remote.id, model, &remote.base_url, "manifest-a"));
    let deficit = lease::approval(&g, &remote, model, "POST", "/chat/completions", false).err().unwrap();
    assert_eq!(deficit.code.as_deref(), Some("SCHEDULER_BINDING_MISSING"));
    std::fs::create_dir_all(bindings).unwrap();
    let config = json!({
        "url": "http://v-scheduler:38120/api/v1",
        "token": "x".repeat(64),
        "require_model_policy": true,
        "models": {key: {
            "mode": "permit", "completion": "synchronous",
            "executor_id": "remote-ollama-auto-fixture",
            "upstream_url": remote.base_url,
            "native_model_digest": "manifest-a",
            "max_input_bytes": 4096,
            "limits": {"max_tokens": 131072, "max_completion_tokens": 131072, "n": 1}
        }}
    });
    std::fs::write(&path, config.to_string()).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();

    assert!(lease::remote_binding_ready(&g, &remote.id, model, &remote.base_url, "manifest-a"));
    assert!(!lease::remote_binding_ready(&g, &remote.id, model, &remote.base_url, "replacement"));
    assert!(!lease::remote_binding_ready(&g, &remote.id, model, "http://fixture/wrong/v1", "manifest-a"));
    let approval = lease::approval(&g, &remote, model, "POST", "/chat/completions", false).unwrap().unwrap();
    assert!(lease::validate(&approval, &remote, &mut json!({"max_completion_tokens":128000}), 128).is_ok());
    for mut invalid in [
        json!({"options":{"num_ctx":32768}}), json!({"keep_alive":0}),
        json!({"n":2}), json!({"n":0}), json!({"max_tokens":0}),
        json!({"max_tokens":1,"max_completion_tokens":2}), json!({"max_completion_tokens":131073}),
    ] {
        assert!(lease::validate(&approval, &remote, &mut invalid, 128).is_err());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "requires an authorized DeepSeek API key file and upstream network access"]
async fn native_deepseek_live_inference_uses_rust_transport() {
    let path = std::env::var_os("V_SCHEDULER_TEST_DEEPSEEK_KEY_FILE")
        .expect("missing DeepSeek test credential file");
    let mut upstream = upstream("deepseek-live");
    upstream.protocol = "pi".into();
    upstream.provider = "deepseek".into();
    upstream.base_url = "https://api.deepseek.com".into();
    upstream.api_key = std::fs::read_to_string(path).unwrap().trim().to_owned();
    assert!(!upstream.api_key.is_empty());
    let root = temp();
    let gateway = gateway(&root, Router::new());
    let listed = provider_runtime::models(&gateway,&upstream).await.unwrap();
    assert!(listed.iter().any(|row| row.id == "deepseek-flash"));
    for stream in [false,true] {
        let body = json!({"model":"deepseek-flash","max_tokens":12,"stream":stream,
            "messages":[{"role":"user","content":"Reply with only the digit 7."}]});
        let response = provider_runtime::response(&gateway,&upstream,"chat",body).await.unwrap();
        assert_eq!(response.status(),StatusCode::OK);
        let output = response.text().await.unwrap();
        assert!(!output.contains(&upstream.api_key));
        if stream {
            assert!(output.contains("\"content\":\"7\""));
            assert!(output.ends_with("data: [DONE]\n\n"));
        } else {
            let output: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(output["choices"][0]["message"]["content"].as_str().map(str::trim),Some("7"));
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "requires an idle, authorized remote Ollama node with a small installed test model"]
async fn cross_node_ollama_live_inference_reaches_selected_executor() {
    let base = std::env::var("SCHEDULER_TEST_OLLAMA_URL").expect("missing isolated Ollama node URL");
    let model_id = std::env::var("SCHEDULER_TEST_OLLAMA_MODEL").expect("missing test model");
    let root = temp();
    let gateway = gateway(&root, Router::new());
    let mut service = upstream("cross-node-fixture");
    service.protocol = "ollama".into();
    service.base_url = format!("{}/v1", base.trim_end_matches('/'));
    let candidates = manage::models(&gateway, &service).await.unwrap();
    let model = candidates.into_iter().find(|row| row.id == model_id)
        .expect("remote test model must already be installed");
    gateway.registry.lock().unwrap().put(service, vec![model]);
    let body = json!({"model":format!("manual/{model_id}"),"enable_thinking":false,
        "messages":[{"role":"user","content":"Reply with only the digit 7."}],
        "max_tokens":16,"stream":false,"keep_alive":0});
    let request = Request::builder().method("POST").uri("/v1/chat/completions")
        .header("content-type","application/json").header("x-vrouter-upstream","cross-node-fixture")
        .body(Body::from(body.to_string())).unwrap();
    let response = proxy::handle(gateway, principal("cross-node-fixture"), request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-vrouter-upstream"], "cross-node-fixture");
    assert_eq!(response.headers()["x-vscheduler-upstream-responded"], "true");
    let output = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let output: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(output["choices"][0]["message"]["content"].as_str().map(str::trim),Some("7"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn token_plan_image_gateway_roundtrip() {
    let root=temp();
    let server=Router::new().route("/api/v1/services/aigc/multimodal-generation/generation",post(|headers:HeaderMap,Json(body):Json<Value>|async move {
        assert_eq!(headers["authorization"],"Bearer fixture");
        assert_eq!(body["model"],"qwen-image-3.0-pro");
        let parts=body["input"]["messages"][0]["content"].as_array().unwrap();
        assert_eq!(parts.last().unwrap()["text"],"mountain");
        match parts.len(){
            1=>assert_eq!(body["parameters"]["size"],"1024*1024"),
            2=>assert_eq!(parts[0]["image"],"https://example.org/input.png"),
            3=>{assert_eq!(parts[0]["image"],"data:image/png;base64,YWJj");assert_eq!(body["parameters"]["watermark"],false);}
            _=>panic!()
        }
        Json(json!({"output":{"choices":[{"message":{"content":[{"image":"https://example.org/a.png"},{"image":"https://example.org/b.png"}]}}]},"usage":{"image_count":2}}))
    }));
    let listener=tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let address=listener.local_addr().unwrap();
    let task=tokio::spawn(async move {axum::serve(listener,server).await.unwrap();});
    let g=gateway(&root,Router::new());
    let mut u=manage::normalize(&json!({"name":"Plan","kind":"cloud","protocol":"pi","provider":"qwen-token-plan-cn","base_url":format!("http://{address}/compatible-mode/v1"),"api_key":"fixture","visibility":"private"})).unwrap();
    u.id="plan".into();u.model_prefix="plan".into();u.owner="alice".into();u.healthy=true;u.source="api".into();
    let rows=manage::models(&g,&u).await.unwrap();
    assert_eq!(rows.iter().filter(|m|m.capabilities.contains(&"image_edit".to_string())).count(),5);
    g.registry.lock().unwrap().put(u,rows);
    let id="plan/qwen-image-3.0-pro";
    let file="--x\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"i.png\"\r\nContent-Type: image/png\r\n\r\nabc\r\n";
    for (path,mime,body) in [
        ("generations","application/json",json!({"model":id,"prompt":"mountain","size":"1024x1024"}).to_string()),
        ("edits","application/json",json!({"model":id,"prompt":"mountain","image":"https://example.org/input.png"}).to_string()),
        ("edits","multipart/form-data; boundary=x",format!("--x\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{id}\r\n--x\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nmountain\r\n--x\r\nContent-Disposition: form-data; name=\"watermark\"\r\n\r\nfalse\r\n{file}{file}--x--\r\n"))
    ]{
        let req=||axum::http::Request::builder().method("POST").uri(format!("/v1/images/{path}")).header("content-type",mime).header("authorization","Bearer caller").body(Body::from(body.clone())).unwrap();
        let res=proxy::handle(g.clone(),principal("alice"),req()).await.unwrap();
        let value:Value=serde_json::from_slice(&axum::body::to_bytes(res.into_body(),4096).await.unwrap()).unwrap();
        assert_eq!(value["data"][1]["url"],"https://example.org/b.png");
        assert_eq!(value["usage"]["image_count"],2);
        assert!(proxy::handle(g.clone(),principal("bob"),req()).await.is_err());
    }
    task.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn modelinfer_registration_keeps_legacy_routes_and_replaces_discovery() {
    let mut r = Registry::default();
    let user = principal("alice");
    let mut discovered = upstream("modelinfer-d1");
    discovered.source = "modelinfer".into();
    let mut active = upstream("registered-modelinfer-d1");
    active.source = "registered".into();
    active.model_prefix = "registered".into();
    active.base_url = "http://new-host/v1".into();
    r.put(discovered.clone(), vec![model("echo")]);
    r.put(active.clone(), vec![model("echo")]);
    r.put(discovered, vec![model("echo")]);
    assert_eq!(r.upstreams.len(), 1);
    assert_eq!(r.list_models(&user)[0].qualified, "modelinfer/echo");
    for name in ["registered/echo", "modelinfer/echo"] {
        assert_eq!(r.acquire(name, "/chat/completions", "", &user).unwrap().0.id, active.id);
    }
    let mut other = upstream("registered-other");
    other.source = "registered".into();
    other.model_prefix = "registered".into();
    r.put(other.clone(), vec![model("echo")]);
    assert_eq!(r.acquire("registered/echo", "/chat/completions", "", &user).unwrap().0.id, other.id);
}

#[test]
fn speed_survives_clean_restore_and_modelinfer_registration_without_rebilling() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let path = root.join("usage.jsonl");
    let mut original = usage::Usage::default();
    for (i, upstream) in ["modelinfer-abc", "registered-modelinfer-abc", "modelinfer-other"].iter().enumerate() {
        original.record(json!({"time":format!("2026-12-01T10:00:0{i}Z"),"user":"private","native_id":"demo",
            "upstream_id":upstream,"ttft_ms":i+11,"generation_ms":1000,"output_tokens":21,
            "stream":true,"status":200,"usage_reported":true,"auto_routing":{"requested_model":"auto"}}));
    }
    let snapshot=original.speed_snapshot();
    assert!(!snapshot.to_string().contains("private"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("speed-history.json"),serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let mut restored=usage::Usage::open(&path).unwrap();
    restored.merge_speed(&snapshot).unwrap();
    for u in ["modelinfer-abc","registered-modelinfer-abc"] {
        let result=restored.upstream_speed(&Upstream{id:u.into(),source:"modelinfer".into(),..Default::default()},"demo");
        let points=result["points"].as_array().unwrap();
        assert_eq!(points.len(),2);
        assert_eq!(points[0]["ttft_ms"],11.0);
        assert_eq!(points[1]["tokens_per_second"],20.0);
    }
    assert_eq!(restored.len(),0);
    assert_eq!(restored.speed("auto","auto",|_|true)["points"].as_array().unwrap().len(),3);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn re_registered_same_endpoint_keeps_speed_within_owner_and_model() {
    let mut usage=usage::Usage::default();
    let mut u=Upstream{id:"new".into(),owner:"a".into(),base_url:"http://worker:8080/v1/".into(),..Default::default()};
    usage.record(json!({"time":"2026-12-01T10:00:00Z","native_id":"demo","upstream_id":"old",
        "speed_origin":usage::speed_origin(&u),"stream":true,"status":200,"ttft_ms":42}));
    u.base_url.pop();
    let count=|u:&Upstream,m:&str|usage.upstream_speed(u,m)["points"].as_array().unwrap().len();
    assert_eq!(count(&u,"demo"),1);
    assert_eq!(count(&u,"other"),0);
    u.owner="b".into();
    assert_eq!(count(&u,"demo"),0);
    u.owner="a".into();
    u.base_url="http://worker:8081/v1".into();
    assert_eq!(count(&u,"demo"),0);
}

#[test]
fn modelinfer_lease_requires_exact_live_deployment_before_reusing_resources() {
    let mut r = Registry::default();
    let mut u = upstream("registered-modelinfer-d1");
    u.source = "registered".into();
    assert!(!r.matches_live_deployment(&u, "echo"));
    r.live_deployments.insert(u.id.clone(), ModelinferService {
        deployment: "d1".into(), name: "fixture".into(), base_url: u.base_url.clone(),
        api_key: String::new(), model: "echo".into(),
    });
    assert!(r.matches_live_deployment(&u, "echo"));
    assert!(!r.matches_live_deployment(&u, "other"));
    u.api_key = "different".into();
    assert!(!r.matches_live_deployment(&u, "echo"));
    u.api_key.clear();
    u.base_url.push_str("/other");
    assert!(!r.matches_live_deployment(&u, "echo"));
    u.base_url.truncate(u.base_url.len() - 6);
    r.live_deployments.clear();
    assert!(!r.matches_live_deployment(&u, "echo"));
}
