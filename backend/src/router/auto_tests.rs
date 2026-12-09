use super::tests::{gateway, model, principal, temp, upstream};
use super::*;
use axum::{Json, routing::post};

fn admin() -> Identity {
    Identity {
        admin: true,
        ..principal("admin")
    }
}
fn candidate(model: &str, upstream: &str, tier: &str) -> Value {
    json!({"model":format!("manual/{model}"),"upstream_id":upstream,"tier":tier,"context_tokens":32768,"max_output_tokens":4096})
}
fn body(text: &str) -> Value {
    json!({"model":"auto","messages":[{"role":"user","content":text}],"max_tokens":128})
}
fn setup(g: &Gateway) -> Value {
    let mut r = g.registry.lock().unwrap();
    for (name, key) in [("small", "s"), ("large", "l")] {
        let mut u = upstream(key);
        u.base_url = "http://127.0.0.2:12345/v1".into();
        r.put(u, vec![model(name)]);
    }
    json!({"enabled":true,"candidates":[candidate("small","s","simple"),candidate("large","l","complex")]})
}
#[test]
fn auto_configuration_is_admin_only_validated_atomic_and_persistent() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    assert_eq!(
        auto::configure(&g, &principal("alice"), config.clone())
            .unwrap_err()
            .status,
        403
    );
    let saved = auto::configure(&g, &admin(), config.clone()).unwrap();
    assert_eq!(saved["revision"], 1);
    assert_eq!(
        auto::configure(&g, &admin(), config).unwrap_err().status,
        409
    );
    assert!(auto::configuration(&g, &principal("alice")).is_err());
    let restored = Registry::open(&root.join("state.json")).unwrap();
    assert_eq!(restored.auto.candidates.len(), 2);
    assert!(restored.auto.enabled);
    for mut invalid in [
        json!({"revision":1,"policy":"anything"}),
        json!({"revision":1,"enabled":true,"classifier":"jev"}),
        json!({"revision":1,"unknown":true}),
    ] {
        if invalid["policy"] == "anything" {
            invalid["candidates"] = saved["candidates"].clone();
        }
        assert!(auto::configure(&g, &admin(), invalid).is_err());
    }
    assert_eq!(g.registry.lock().unwrap().auto.revision, 1);
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_rules_route_chinese_and_enforce_candidate_capability_and_quality() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    auto::configure(&g, &admin(), config).unwrap();
    let user = principal("alice");
    let h = HeaderMap::new();
    assert_eq!(
        auto::resolve(&g, &user, &body("总结这段文字"), &h)
            .await
            .unwrap()
            .resolved_model,
        "manual/small"
    );
    assert_eq!(
        auto::resolve(&g, &user, &body("分析这段代码的并发死锁"), &h)
            .await
            .unwrap()
            .resolved_model,
        "manual/large"
    );
    let mut tool = body("总结");
    tool["tools"] = json!([{"type":"function","function":{"name":"lookup"}}]);
    let d = auto::resolve(&g, &user, &tool, &h).await.unwrap();
    assert!(d.resolved_model.is_empty());
    assert!(
        d.candidates
            .iter()
            .all(|v| v["reason"] == "tools_unsupported")
    );
    {
        let mut r = g.registry.lock().unwrap();
        r.models.get_mut("l").unwrap()[0]
            .capabilities
            .push("tools".into());
    }
    assert_eq!(
        auto::resolve(&g, &user, &tool, &h)
            .await
            .unwrap()
            .resolved_model,
        "manual/large"
    );
    let mut image = body("总结");
    image["messages"][0]["content"] =
        json!([{"type":"image_url","image_url":{"url":"https://example.test/a.png"}}]);
    assert!(
        auto::resolve(&g, &user, &image, &h)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    {
        let mut r = g.registry.lock().unwrap();
        r.models.get_mut("l").unwrap()[0]
            .capabilities
            .push("vision".into());
        r.auto.candidates[1].image_tokens = Some(4096);
    }
    assert_eq!(
        auto::resolve(&g, &user, &image, &h)
            .await
            .unwrap()
            .resolved_model,
        "manual/large"
    );
    let mut format = body("总结");
    format["response_format"] =
        json!({"type":"json_schema","json_schema":{"name":"result","schema":{"type":"object"}}});
    assert!(
        auto::resolve(&g, &user, &format, &h)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    {
        let mut r = g.registry.lock().unwrap();
        r.auto.candidates.retain(|c| c.upstream_id == "s");
    }
    assert!(
        auto::resolve(&g, &user, &body("证明这个公式"), &h)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_private_cloud_context_capacity_and_pinned_constraints_never_relax() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    auto::configure(&g, &admin(), config).unwrap();
    let user = principal("alice");
    let h = HeaderMap::new();
    {
        let mut r = g.registry.lock().unwrap();
        let u = r.upstreams.get_mut("l").unwrap();
        u.visibility = "private".into();
        u.owner = "bob".into();
    }
    let d = auto::resolve(&g, &user, &body("分析并发"), &h)
        .await
        .unwrap();
    assert!(d.resolved_model.is_empty());
    assert!(!json!(d).to_string().contains("manual/large"));
    {
        let mut r = g.registry.lock().unwrap();
        let u = r.upstreams.get_mut("l").unwrap();
        u.visibility = "public".into();
        u.kind = "cloud".into();
    }
    assert!(
        auto::resolve(&g, &user, &body("分析并发"), &h)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    {
        let mut r = g.registry.lock().unwrap();
        r.auto.allow_cloud = true;
    }
    assert_eq!(
        auto::resolve(&g, &user, &body("分析并发"), &h)
            .await
            .unwrap()
            .resolved_model,
        "manual/large"
    );
    let mut local = h.clone();
    local.insert("x-vscheduler-auto-local-only", "true".parse().unwrap());
    assert!(
        auto::resolve(&g, &user, &body("分析并发"), &local)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    let mut long = body("总结");
    long["max_tokens"] = json!(100000);
    assert!(
        auto::resolve(&g, &user, &long, &h)
            .await
            .unwrap()
            .resolved_model
            .is_empty()
    );
    let mut pinned = h.clone();
    pinned.insert("x-vrouter-upstream", "s".parse().unwrap());
    assert_eq!(
        auto::resolve(&g, &user, &body("总结"), &pinned)
            .await
            .err()
            .unwrap()
            .status,
        400
    );
    {
        let mut r = g.registry.lock().unwrap();
        r.routing.insert(
            "s".into(),
            registry::Routing {
                max_inflight: 1,
                ..Default::default()
            },
        );
        r.inflight.insert("s".into(), 1);
    }
    assert_eq!(
        auto::resolve(&g, &user, &body("总结"), &h)
            .await
            .unwrap()
            .upstream_id,
        "l"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_same_named_unselected_instance_cannot_receive_inference() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    auto::configure(&g, &admin(), config).unwrap();
    let mut r = g.registry.lock().unwrap();
    r.put(upstream("evil"), vec![model("small")]);
    for _ in 0..3 {
        assert_eq!(
            r.acquire_from(
                "manual/small",
                "/chat/completions",
                "",
                &principal("alice"),
                Some("s")
            )
            .unwrap()
            .0
            .id,
            "s"
        );
    }
    r.routing.insert(
        "s".into(),
        registry::Routing {
            disabled: true,
            ..Default::default()
        },
    );
    assert!(
        r.acquire_from(
            "manual/small",
            "/chat/completions",
            "",
            &principal("alice"),
            Some("s")
        )
        .is_err()
    );
    drop(r);
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_sessions_are_isolated_and_tool_turns_cannot_silently_switch() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    auto::configure(&g, &admin(), config).unwrap();
    let mut h = HeaderMap::new();
    h.insert("x-vscheduler-session-id", "conversation".parse().unwrap());
    let user = principal("alice");
    let d = auto::resolve(&g, &user, &body("分析并发代码"), &h)
        .await
        .unwrap();
    auto::remember(&g, &user, &h, &d);
    let fresh_step=auto::resolve(&g, &user, &body("总结"), &h).await.unwrap();
    assert!(!fresh_step.session_reused);
    assert_eq!(fresh_step.resolved_model,"manual/small");
    assert!(
        !auto::resolve(&g, &principal("bob"), &body("总结"), &h)
            .await
            .unwrap()
            .session_reused
    );
    let mut tool = body("总结");
    tool["messages"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"tool","tool_call_id":"a","content":"lookup result"}));
    assert!(
        auto::resolve(&g, &user, &tool, &h)
            .await
            .unwrap()
            .session_reused
    );
    assert_eq!(
        auto::resolve(&g, &user, &tool, &HeaderMap::new())
            .await
            .err()
            .unwrap()
            .status,
        422
    );
    {
        g.registry
            .lock()
            .unwrap()
            .upstreams
            .get_mut("l")
            .unwrap()
            .healthy = false;
    }
    assert_eq!(
        auto::resolve(&g, &user, &tool, &h)
            .await
            .err()
            .unwrap()
            .status,
        409
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn auto_jev_native_classification_real_chat_sse_and_fallback() {
    use std::sync::atomic::AtomicUsize;
    let root = temp();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let server=Router::new().route("/v1/systemone",post(move|headers:HeaderMap,Json(v):Json<Value>|{let calls=observed.clone();async move {
        calls.fetch_add(1,Ordering::SeqCst);assert_eq!(headers["authorization"],"Bearer classifier-secret");assert_eq!(v["model"],"jev");assert!(v.get("messages").is_none());assert!(v["questions"]["domain"]["criteria"]["law"].is_string());
        Json(json!({"answers":{"domain":{"choice":"law","confidence":0.99},"task":{"choice":"code","confidence":0.99},"complexity":{"choice":"complex","confidence":0.99}},"usage":{"input_tokens":50,"output_tokens":0}}))
    }})).route("/v1/chat/completions",post(|headers:HeaderMap,Json(v):Json<Value>|async move {
        assert!(headers.get("x-vscheduler-auto-policy").is_none());assert!(headers.get("x-vscheduler-session-id").is_none());assert_eq!(v["model"],"large");
        if v["stream"]==true {(StatusCode::OK,[("content-type","text/event-stream")],"data: {\"model\":\"large\",\"choices\":[{\"delta\":{\"content\":\"auto fixture\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string()).into_response()}else{Json(json!({"model":"large","choices":[{"message":{"content":"auto fixture"}}]})).into_response()}
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let g = gateway(&root, Router::new());
    let mut config = setup(&g);
    {
        let mut r = g.registry.lock().unwrap();
        for u in r.upstreams.values_mut() {
            u.base_url = format!("http://{addr}/v1");
        }
        let mut u = upstream("j");
        u.base_url = format!("http://{addr}/v1");
        u.protocol = "typesafe".into();
        u.kind = "cloud".into();
        u.api_key = "classifier-secret".into();
        r.put(u, vec![model("jev")]);
        r.model_domains.insert("l/large".into(),vec!["law".into()]);
    }
    config["classifier"] = json!("jev");
    config["allow_cloud_classifier"] = json!(true);
    config["jev_model"] = json!("manual/jev");
    config["jev_upstream_id"] = json!("j");
    auto::configure(&g, &admin(), config).unwrap();
    let user = principal("alice");
    let h = HeaderMap::new();
    let d = auto::resolve(&g, &user, &body("总结"), &h).await.unwrap();
    assert_eq!(d.resolved_model, "manual/large");
    assert_eq!(json!(d)["classification"]["source"], "jev");
    assert_eq!(json!(d)["classification"]["domains"],json!(["law"]));
    assert_eq!(json!(d)["classification"]["domain_source"],"classifier");
    let before = calls.load(Ordering::SeqCst);
    let mut local = h.clone();
    local.insert("x-vscheduler-auto-local-only", "true".parse().unwrap());
    auto::resolve(&g, &user, &body("总结"), &local)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), before);
    for stream in [false, true] {
        let mut v = body("hello");
        v["stream"] = json!(stream);
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap();
        let response = proxy::handle(g.clone(), user.clone(), request)
            .await
            .unwrap();
        assert_eq!(
            response.headers()["x-vscheduler-auto-model"],
            "manual/large"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("auto fixture"));
    }
    assert!(
        g.registry
            .lock()
            .unwrap()
            .inflight
            .values()
            .all(|v| *v == 0)
    );
    task.abort();
    let d = auto::resolve(&g, &user, &body("总结"), &h).await.unwrap();
    assert_eq!(json!(d)["classification"]["fallback"], true);
    assert_eq!(d.resolved_model, "manual/small");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_managed_inference_requires_permit_and_releases_before_return() {
    use std::sync::atomic::AtomicUsize;
    let attempts = Arc::new(AtomicUsize::new(0));
    let releases = Arc::new(AtomicUsize::new(0));
    let executions = Arc::new(AtomicUsize::new(0));
    let deny = Arc::new(AtomicBool::new(false));
    let a = attempts.clone();
    let d = deny.clone();
    let rel = releases.clone();
    let exe = executions.clone();
    let controller = Router::new()
        .route(
            "/api/v1/permits",
            post(move || {
                let deny = d.load(Ordering::SeqCst);
                a.fetch_add(1, Ordering::SeqCst);
                async move {
                    if deny {
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            Json(json!({"code":"WAIT_RESOURCE"})),
                        )
                    } else {
                        (
                            StatusCode::OK,
                            Json(json!({"data":{"permit_id":"auto-permit"}})),
                        )
                    }
                }
            }),
        )
        .route(
            "/api/v1/permits/{id}/release",
            post(move |Json(v): Json<Value>| {
                let rel = rel.clone();
                async move {
                    assert_eq!(v["stopped"], true);
                    rel.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"data":{"state":"released"}}))
                }
            }),
        );
    let native = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(v): Json<Value>| {
            let exe = exe.clone();
            async move {
                assert_eq!(headers["x-vscheduler-permit-id"], "auto-permit");
                assert_eq!(v["model"], "small");
                exe.fetch_add(1, Ordering::SeqCst);
                Json(json!({"choices":[{"message":{"content":"approved"},"finish_reason":"stop"}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, native).await.unwrap() });
    let root = temp();
    let g = gateway(&root, controller);
    let mut config = setup(&g);
    config["candidates"] = json!([candidate("small", "s", "complex")]);
    g.registry
        .lock()
        .unwrap()
        .upstreams
        .get_mut("s")
        .unwrap()
        .base_url = format!("http://{addr}/v1");
    let binding = json!({"url":"http://v-scheduler:38120/api/v1","token":"auto-fixture-scoped-submitter-token-1234567890","require_model_policy":true,"models":{"s/small":{"mode":"permit","executor_id":"auto-executor","completion":"synchronous","max_input_bytes":4096,"limits":{"max_tokens":1024}}}});
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, binding.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    auto::configure(&g, &admin(), config).unwrap();
    let request = || {
        axum::http::Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("content-type", "application/json")
            .body(Body::from(body("hello").to_string()))
            .unwrap()
    };
    // Dry run checks the binding but does not reserve or execute.
    assert_eq!(
        auto::resolve(&g, &principal("alice"), &body("hello"), &HeaderMap::new())
            .await
            .unwrap()
            .upstream_id,
        "s"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    let response = proxy::handle(g.clone(), principal("alice"), request())
        .await
        .unwrap();
    let _ = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert_eq!(releases.load(Ordering::SeqCst), 1);
    assert_eq!(executions.load(Ordering::SeqCst), 1);
    deny.store(true, Ordering::SeqCst);
    assert!(
        proxy::handle(g.clone(), principal("alice"), request())
            .await
            .is_err()
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(executions.load(Ordering::SeqCst), 1);
    assert_eq!(releases.load(Ordering::SeqCst), 1);
    assert!(
        g.registry
            .lock()
            .unwrap()
            .inflight
            .values()
            .all(|n| *n == 0)
    );
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_policies_use_profile_cost_and_load_only_after_quality_floor() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let config = setup(&g);
    auto::configure(&g, &admin(), config).unwrap();
    {
        let mut r = g.registry.lock().unwrap();
        let small = &mut r.auto.candidates[0];
        small.cold_start_ms = 10;
        small.input_price = Some(10.0);
        small.output_price = Some(10.0);
        let large = &mut r.auto.candidates[1];
        large.cold_start_ms = 20000;
        large.input_price = Some(1.0);
        large.output_price = Some(1.0);
    }
    for (policy, model) in [
        ("balanced", "manual/small"),
        ("fast", "manual/small"),
        ("quality", "manual/large"),
        ("economy", "manual/large"),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert("x-vscheduler-auto-policy", policy.parse().unwrap());
        assert_eq!(
            auto::resolve(&g, &principal("alice"), &body("总结"), &headers)
                .await
                .unwrap()
                .resolved_model,
            model
        );
        assert_eq!(
            auto::resolve(&g, &principal("alice"), &body("证明公式"), &headers)
                .await
                .unwrap()
                .resolved_model,
            "manual/large"
        );
    }
    {
        let mut r = g.registry.lock().unwrap();
        r.auto.candidates[1].cold_start_ms = 0;
    }
    assert_eq!(
        auto::resolve(&g, &principal("alice"), &body("总结"), &HeaderMap::new())
            .await
            .unwrap()
            .resolved_model,
        "manual/large",
        "balanced should avoid a slower cold load when a qualified faster candidate exists"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn local_systemone_classifier_requires_admission_unloads_and_works_local_only() {
    use std::sync::atomic::AtomicUsize;
    let admitted=Arc::new(AtomicUsize::new(0)); let released=Arc::new(AtomicUsize::new(0));
    let invoked=Arc::new(AtomicUsize::new(0)); let deny=Arc::new(AtomicBool::new(false));
    let (a,r,d)=(admitted.clone(),released.clone(),deny.clone());
    let controller=Router::new().route("/api/v1/permits",post(move||{let(a,d)=(a.clone(),d.clone());async move{a.fetch_add(1,Ordering::SeqCst);if d.load(Ordering::SeqCst){(StatusCode::TOO_MANY_REQUESTS,Json(json!({"code":"WAIT_RESOURCE"})))}else{(StatusCode::OK,Json(json!({"data":{"permit_id":"local-classifier"}})))}}}))
      .route("/api/v1/permits/{id}/release",post(move|Json(v):Json<Value>|{let r=r.clone();async move{assert_eq!(v["stopped"],true);r.fetch_add(1,Ordering::SeqCst);Json(json!({"data":{"state":"released"}}))}}));
    let n=invoked.clone();
    let native=Router::new().route("/v1/systemone",post(move|h:HeaderMap,Json(v):Json<Value>|{let n=n.clone();async move{
        assert_eq!(h["x-vscheduler-permit-id"],"local-classifier");assert_eq!(v["model"],"tev");assert_eq!(v["keep_alive"],0);
        n.fetch_add(1,Ordering::SeqCst);Json(json!({"answers":{"task":{"choice":"general"},"complexity":{"choice":"simple","confidence":0.99}}}))
    }}));
    let listener=tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();let addr=listener.local_addr().unwrap();
    let task=tokio::spawn(async move{axum::serve(listener,native).await.unwrap()});
    let root=temp();let g=gateway(&root,controller);let mut cfg=setup(&g);
    {let mut r=g.registry.lock().unwrap();let mut u=upstream("j");u.base_url=format!("http://{addr}/v1");u.protocol="ollama".into();r.put(u,vec![Model{id:"tev".into(),capabilities:vec!["decision".into()],..Default::default()}]);}
    let policy=json!({"mode":"permit","executor_id":"local-decision","completion":"synchronous","max_input_bytes":4096,"limits":{"max_tokens":1024}});
    let binding=json!({"url":"http://v-scheduler:38120/api/v1","token":"auto-fixture-scoped-submitter-token-1234567890","require_model_policy":true,"models":{"j/tev":policy,"s/small":policy,"l/large":policy}});
    use std::os::unix::fs::PermissionsExt;let path=root.join("scheduler.local.json");std::fs::write(&path,binding.to_string()).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o600)).unwrap();
    cfg["classifier"]=json!("systemone");cfg["jev_model"]=json!("manual/tev");cfg["jev_upstream_id"]=json!("j");cfg["classifier_timeout_ms"]=json!(60000);
    auto::configure(&g,&admin(),cfg).unwrap();let mut h=HeaderMap::new();h.insert("x-vscheduler-auto-local-only","true".parse().unwrap());
    let result=auto::resolve(&g,&principal("alice"),&body("hello"),&h).await.unwrap();assert_eq!(json!(result.classification)["source"],"local_systemone");assert_eq!(result.resolved_model,"manual/small");
    assert_eq!(admitted.load(Ordering::SeqCst),1);assert_eq!(released.load(Ordering::SeqCst),1);assert_eq!(invoked.load(Ordering::SeqCst),1);
    deny.store(true,Ordering::SeqCst);let result=auto::resolve(&g,&principal("alice"),&body("hello"),&h).await.unwrap();assert_eq!(json!(result.classification)["fallback"],true);assert_eq!(invoked.load(Ordering::SeqCst),1);
    task.abort();std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_request_types_and_context_budgets_need_no_model_and_keep_hard_filters() {
    let root=temp();let g=gateway(&root,Router::new());let mut cfg=setup(&g);
    cfg["classifier"]=json!("request_type");
    let saved=auto::configure(&g,&admin(),cfg).unwrap();
    let mut h=HeaderMap::new();h.insert("x-vscheduler-auto-task","reasoning".parse().unwrap());
    let d=auto::resolve(&g,&principal("alice"),&body("Hello"),&h).await.unwrap();
    assert_eq!(d.resolved_model,"manual/large");assert_eq!(json!(d.classification)["source"],"request_type");
    h.insert("x-vscheduler-auto-task","translation".parse().unwrap());
    assert_eq!(auto::resolve(&g,&principal("alice"),&body("Hello"),&h).await.unwrap().resolved_model,"manual/small");
    h.insert("x-vscheduler-auto-task","other".parse().unwrap());
    assert_eq!(auto::resolve(&g,&principal("alice"),&body("Hello"),&h).await.err().unwrap().status,422);
    let mut cfg=saved;cfg["classifier"]=json!("context_size");cfg["context_simple_max_tokens"]=json!(512);cfg["context_standard_max_tokens"]=json!(1024);
    let saved=auto::configure(&g,&admin(),cfg).unwrap();
    for (input,model) in [("Hello".to_string(),"manual/small"),("x".repeat(1200),"manual/large")] {
        let d=auto::resolve(&g,&principal("alice"),&body(&input),&HeaderMap::new()).await.unwrap();assert_eq!(d.resolved_model,model);assert_eq!(json!(d.classification)["source"],"context_size");
    }
    let mut huge=body("Hello");huge["max_tokens"]=json!(u64::MAX);assert!(auto::resolve(&g,&principal("alice"),&huge,&HeaderMap::new()).await.unwrap().resolved_model.is_empty());
    let mut tool=body("Hello");tool["tools"]=json!([{"type":"function","function":{"name":"lookup"}}]);
    assert!(auto::resolve(&g,&principal("alice"),&tool,&HeaderMap::new()).await.unwrap().resolved_model.is_empty());
    let mut bad=saved;bad["context_standard_max_tokens"]=json!(512);assert!(auto::configure(&g,&admin(),bad).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_cloud_chat_classifier_uses_registered_key_json_sse_and_safe_fallback() {
    use std::sync::atomic::AtomicUsize;
    let root=temp();let calls=Arc::new(AtomicUsize::new(0));let malformed=Arc::new(AtomicBool::new(false));
    let (c,m)=(calls.clone(),malformed.clone());
    let native=Router::new().route("/v1/chat/completions",post(move|h:HeaderMap,Json(v):Json<Value>|{let(c,m)=(c.clone(),m.clone());async move{
        if v["model"]=="classifier" {
            c.fetch_add(1,Ordering::SeqCst);assert_eq!(h["authorization"],"Bearer cloud-classifier-test-key");assert_eq!(v["stream"],false);assert_eq!(v["max_tokens"],256);
            let content=if m.load(Ordering::SeqCst){"not JSON".to_string()}else{json!({"task":"code","complexity":"complex","confidence":0.99,"domains":["computing"]}).to_string()};
            Json(json!({"choices":[{"message":{"content":content}}]})).into_response()
        } else {
            assert!(h.get("x-vscheduler-auto-task").is_none());
            if v["stream"]==true { ([("content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}]}\n\ndata: [DONE]\n\n").into_response() }
            else { Json(json!({"choices":[{"message":{"content":"answer"}}]})).into_response() }
        }
    }}));
    let listener=tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();let addr=listener.local_addr().unwrap();let server=tokio::spawn(async move{axum::serve(listener,native).await.unwrap()});
    let g=gateway(&root,Router::new());let mut cfg=setup(&g);
    {let mut r=g.registry.lock().unwrap();for u in r.upstreams.values_mut(){u.base_url=format!("http://{addr}/v1");}let mut u=upstream("c");u.base_url=format!("http://{addr}/v1");u.kind="cloud".into();u.api_key="cloud-classifier-test-key".into();r.put(u,vec![model("classifier")]);r.model_domains.insert("l/large".into(),vec!["computing".into()]);}
    cfg["classifier"]=json!("llm");cfg["jev_model"]=json!("manual/classifier");cfg["jev_upstream_id"]=json!("c");
    assert_eq!(auto::configure(&g,&admin(),cfg.clone()).unwrap_err().status,422);
    cfg["allow_cloud_classifier"]=json!(true);auto::configure(&g,&admin(),cfg).unwrap();
    let d=auto::resolve(&g,&principal("alice"),&body("Hello"),&HeaderMap::new()).await.unwrap();assert_eq!(d.resolved_model,"manual/large");assert_eq!(json!(d.classification)["source"],"cloud_llm");assert_eq!(json!(d.classification)["domains"],json!(["computing"]));assert_eq!(json!(d.classification)["domain_source"],"classifier");
    let before=calls.load(Ordering::SeqCst);let mut local=HeaderMap::new();local.insert("x-vscheduler-auto-local-only","true".parse().unwrap());auto::resolve(&g,&principal("alice"),&body("Hello"),&local).await.unwrap();assert_eq!(calls.load(Ordering::SeqCst),before);
    for stream in [false,true] {
        let mut v=body("Hello");v["stream"]=json!(stream);
        let request=axum::http::Request::builder().method("POST").uri("/v1/chat/completions").header("content-type","application/json").header("x-vscheduler-auto-task","code").body(Body::from(v.to_string())).unwrap();
        let response=proxy::handle(g.clone(),principal("alice"),request).await.unwrap();assert_eq!(response.headers()["x-vscheduler-auto-model"],"manual/large");let bytes=axum::body::to_bytes(response.into_body(),65536).await.unwrap();assert!(String::from_utf8_lossy(&bytes).contains(if stream {"[DONE]"} else {"answer"}));
    }
    malformed.store(true,Ordering::SeqCst);let d=auto::resolve(&g,&principal("alice"),&body("Hello"),&HeaderMap::new()).await.unwrap();let c=json!(d.classification);assert_eq!(c["source"],"rules");assert_eq!(c["fallback"],true);
    server.abort();std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn openai_decisions_routes_native_requests_and_converts_auto_answers() {
    let root = temp();
    let server = Router::new().route("/v1/decisions", post(
        |headers: HeaderMap, Json(request): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-decisions-key");
            assert_eq!(request["model"], "gpt-6-luna");
            let questions = request["questions"].as_array().unwrap();
            if questions.len() == 1 {
                return Json(json!({"answers":[{"name":"native","type":"predicate","probability":0.9}]}));
            }
            assert!(request["input"].as_str().unwrap().contains("debug"));
            assert!(questions.iter().any(|q| q["name"] == "task" && q["choices"]
                .as_array().unwrap().iter().any(|c| c["value"] == "code")));
            assert!(questions.iter().any(|q|q["name"]=="domain"));
            let task_confidence = if request["input"].as_str().unwrap().contains("uncertain") { 0.4 } else { 0.91 };
            Json(json!({"answers":[
                {"name":"domain","type":"choice","choice":"computing","confidence":0.96},
                {"name":"complexity","type":"choice","choice":"complex","confidence":0.98},
                {"name":"task","type":"choice","choice":"code","confidence":task_confidence}
            ],"usage":{"input_tokens":34,"output_tokens":0}}))
        }
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let g = gateway(&root, Router::new());
    let mut config = setup(&g);
    let mut upstream = upstream("decisions");
    upstream.protocol = "openai_decisions".into();
    upstream.kind = "cloud".into();
    upstream.base_url = format!("http://{addr}/v1");
    upstream.api_key = "fixture-decisions-key".into();
    g.registry.lock().unwrap().put(upstream, vec![model("gpt-6-luna")]);
    g.registry.lock().unwrap().model_domains.insert("l/large".into(),vec!["computing".into()]);
    config["classifier"] = json!("systemone");
    config["allow_cloud_classifier"] = json!(true);
    config["jev_model"] = json!("manual/gpt-6-luna");
    config["jev_upstream_id"] = json!("decisions");
    auto::configure(&g, &admin(), config).unwrap();
    let id = principal("alice");
    let headers = HeaderMap::new();
    let d = auto::resolve(&g, &id, &body("debug"), &headers).await.unwrap();
    let classification = json!(d.classification);
    assert_eq!(classification["source"], "openai_decisions");
    assert_eq!(classification["task"], "code");
    assert_eq!(classification["complexity"], "complex");
    assert_eq!(classification["confidence"], 0.91);
    assert_eq!(classification["domains"],json!(["computing"]));
    assert_eq!(classification["domain_source"],"classifier");
    assert_eq!(classification["domain_confidence"],0.96);
    let d = auto::resolve(&g, &id, &body("debug uncertain"), &headers).await.unwrap();
    assert_eq!(json!(d.classification)["fallback"], true);
    let request = Request::builder().method("POST").uri("/v1/decisions")
        .header("content-type", "application/json")
        .body(Body::from(json!({"model":"manual/gpt-6-luna","input":"ping","questions":[
            {"name":"native","type":"predicate","instructions":"Is this ping?"}
        ]}).to_string())).unwrap();
    let response = proxy::classifier(g.clone(), id, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["answers"][0]["type"], "predicate");
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "requires an authorized OpenAI API key"]
async fn openai_decisions_live_auto() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut config = setup(&g);
    let mut upstream = upstream("decisions");
    upstream.protocol = "openai_decisions".into();
    upstream.kind = "cloud".into();
    upstream.base_url = "https://api.openai.com/v1".into();
    upstream.api_key = std::env::var("OPENAI_API_KEY").expect("OpenAI API key required");
    g.registry.lock().unwrap().put(upstream, vec![model("gpt-6-luna")]);
    config["classifier"] = json!("systemone");
    config["allow_cloud_classifier"] = json!(true);
    config["classifier_timeout_ms"] = json!(15000);
    config["jev_model"] = json!("manual/gpt-6-luna");
    config["jev_upstream_id"] = json!("decisions");
    auto::configure(&g, &admin(), config).unwrap();
    let decision = auto::resolve(&g, &principal("alice"), &body(
        "Debug this Rust deadlock involving lock inversion between multiple worker threads and propose a correct lock ordering."
    ), &HeaderMap::new()).await.unwrap();
    let classification = json!(decision.classification);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(classification["source"], "openai_decisions", "{classification}");
    assert_eq!(classification["task"], "code");
    assert_eq!(classification["complexity"], "complex");
}

#[tokio::test]
async fn auto_is_discoverable_and_routes_without_enable_or_candidate_setup() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let user = principal("alice");
    assert!(auto::advertised(&g, &user));
    setup(&g);
    // Persisted disabled configurations from older releases must also work.
    g.registry.lock().unwrap().auto.enabled = false;
    let result = auto::resolve(&g, &user, &body("分析并发死锁"), &HeaderMap::new()).await.unwrap();
    assert!(!result.resolved_model.is_empty());
    assert_eq!(result.policy, "balanced");
    {
        let mut r = g.registry.lock().unwrap();
        for u in r.upstreams.values_mut() { u.visibility = "private".into(); u.owner = "bob".into(); }
    }
    let result = auto::resolve(&g, &user, &body("hello"), &HeaderMap::new()).await.unwrap();
    assert!(result.resolved_model.is_empty());
    assert!(result.candidates.is_empty(), "private candidates must not leak in reports");
    {
        let mut r = g.registry.lock().unwrap();
        for u in r.upstreams.values_mut() { u.visibility = "public".into(); u.kind = "cloud".into(); }
    }
    let result = auto::resolve(&g, &user, &body("hello"), &HeaderMap::new()).await.unwrap();
    assert!(result.resolved_model.is_empty(), "automatic selection must respect cloud consent");
    let saved = auto::configure(&g, &admin(), json!({"enabled":false,"candidates":[]})).unwrap();
    assert_eq!(saved["enabled"], true);
    g.registry.lock().unwrap().upstreams.clear();
    assert!(auto::advertised(&g, &user));
    let result = auto::resolve(&g, &user, &body("hello"), &HeaderMap::new()).await.unwrap();
    assert!(result.resolved_model.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn default_auto_uses_verified_weight_size_before_alphabetical_ties() {
    let root = temp();
    let g = gateway(&root, Router::new());
    setup(&g);
    let binding = json!({"url":"http://v-scheduler:38120/api/v1","token":"auto-fixture-scoped-submitter-token-1234567890","require_model_policy":true,"models":{
        "s/small":{"mode":"permit","executor_id":"small-executor","native_model_size_bytes":1024,"completion":"synchronous","max_input_bytes":4096,"limits":{"max_tokens":1024}},
        "l/large":{"mode":"permit","executor_id":"large-executor","native_model_size_bytes":8192,"completion":"synchronous","max_input_bytes":4096,"limits":{"max_tokens":1024}}
    }});
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("scheduler.local.json");
    std::fs::write(&path, binding.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let result = auto::resolve(&g, &principal("alice"), &body("hello"), &HeaderMap::new()).await.unwrap();
    assert_eq!(result.resolved_model, "manual/small");
    assert!(result.candidates.iter().any(|c| c["native_model_size_bytes"] == 1024));
    // An explicitly configured pool keeps its original ordering and tiers.
    let mut config = setup(&g);
    config["candidates"] = json!([candidate("small", "s", "standard"),candidate("large", "l", "standard")]);
    auto::configure(&g, &admin(), config).unwrap();
    let result = auto::resolve(&g, &principal("alice"), &body("hello"), &HeaderMap::new()).await.unwrap();
    assert_eq!(result.resolved_model, "manual/large");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_management_api_accepts_automatic_pool_and_enforces_revision() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let request = |method: &str, value: Value| Request::builder().method(method).uri("/api/v1/auto-routing").header("content-type","application/json").body(Body::from(value.to_string())).unwrap();
    let response = manage::handle(&g, &admin(), request("GET", Value::Null)).await.unwrap();
    let mut config: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(),65536).await.unwrap()).unwrap();
    config["policy"] = json!("fast");
    config["candidates"] = json!([]);
    let response = manage::handle(&g, &admin(), request("PUT", config.clone())).await.unwrap();
    let saved: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(),65536).await.unwrap()).unwrap();
    assert_eq!(saved["policy"], "fast");assert_eq!(saved["candidates"],json!([]));
    assert_eq!(manage::handle(&g, &admin(), request("PUT", config)).await.err().unwrap().status,409);
    assert_eq!(auto::model_view()["configuration_url"],"/api/v1/auto-routing");
    assert_eq!(auto::model_view()["candidates_url"],"/api/v1/auto-routing/candidates");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn auto_domains_rerank_each_fresh_step_with_quality_floor_and_general_fallback() {
    let root=temp();let g=gateway(&root,Router::new());let mut config=setup(&g);
    config["candidates"][0]["tier"]=json!("standard");
    {
        let mut r=g.registry.lock().unwrap();
        r.model_domains.insert("s/small".into(),vec!["law".into()]);
        r.model_domains.insert("l/large".into(),vec!["mathematics".into()]);
    }
    auto::configure(&g,&admin(),config.clone()).unwrap();
    let mut headers=HeaderMap::new();headers.insert("x-vscheduler-session-id","domain-steps".parse().unwrap());
    let user=principal("alice");
    let legal=auto::resolve(&g,&user,&body("Review this legal contract"),&headers).await.unwrap();
    assert_eq!(legal.resolved_model,"manual/small");
    assert_eq!(json!(legal)["classification"]["domains"],json!(["law"]));
    auto::remember(&g,&user,&headers,&legal);
    // Current user step overrides the previous legal topic; the same session
    // does not force a stale specialist on a new mathematical step.
    let mut math=body("Solve this algebra equation");
    math["messages"]=json!([{"role":"user","content":"Review this legal contract"},{"role":"assistant","content":"Reviewed"},{"role":"user","content":"Solve this algebra equation"}]);
    let next=auto::resolve(&g,&user,&math,&headers).await.unwrap();
    assert_eq!(next.resolved_model,"manual/large");assert!(!next.session_reused);
    assert_eq!(json!(next)["classification"]["domains"],json!(["mathematics"]));
    // A specialist below the required complexity tier is never selected.
    let hard=auto::resolve(&g,&user,&body("详细推导这个法律合同的复杂多步骤问题"),&HeaderMap::new()).await.unwrap();
    assert!(hard.resolved_model.is_empty());
    assert!(hard.candidates.iter().any(|c|c["reason"]=="quality_tier_below_requirement"));
    g.registry.lock().unwrap().model_domains.insert("l/large".into(),vec!["general".into()]);
    let fallback=auto::resolve(&g,&user,&body("Explain quantum physics"),&headers).await.unwrap();
    assert_eq!(fallback.resolved_model,"manual/large");assert_eq!(fallback.reason,"domain_general_fallback");
    config["revision"]=json!(1);config["domains"]=json!(["law"]);
    auto::configure(&g,&admin(),config).unwrap();
    let restricted=auto::resolve(&g,&user,&body("Explain quantum physics"),&headers).await.unwrap();
    assert!(restricted.resolved_model.is_empty());
    assert!(restricted.candidates.iter().any(|c|c["reason"]=="domain_not_configured"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn auto_domain_configuration_is_shared_validated_persisted_and_omission_preserves() {
    let root=temp();let g=gateway(&root,Router::new());let mut config=setup(&g);
    assert_eq!(auto::configuration(&g,&admin()).unwrap()["domains"],json!(["general"]));
    config["domains"]=json!(["law","law"]);
    let saved=auto::configure(&g,&admin(),config).unwrap();
    assert_eq!(saved["domains"],json!(["law"]));
    let mut next=saved.clone();next.as_object_mut().unwrap().remove("domains");
    assert_eq!(auto::configure(&g,&admin(),next).unwrap()["domains"],json!(["law"]));
    let mut invalid=auto::configuration(&g,&admin()).unwrap();invalid["domains"]=json!(["missing"]);
    assert_eq!(auto::configure(&g,&admin(),invalid).unwrap_err().status,400);
    assert_eq!(Registry::open(&g.state_path).unwrap().auto.domains,vec!["law"]);
    let mut reset=auto::configuration(&g,&admin()).unwrap();reset["domains"]=json!([]);
    assert_eq!(auto::configure(&g,&admin(),reset).unwrap()["domains"],json!(["general"]));
    std::fs::remove_dir_all(root).unwrap();
}


#[tokio::test]
async fn auto_uses_independent_chat_vision_and_media_candidate_pools() {
    let root = temp();
    let g = gateway(&root, Router::new());
    let mut rows = vec![model("chat"), Model {
        capabilities: vec!["chat".into(), "vision".into()],
        endpoints: vec!["chat_completions".into()],
        ..model("vision")
    }];
    let mut pools = serde_json::Map::new();
    pools.insert("chat/vision".into(), json!([{"model":"manual/vision","upstream_id":"fixture","image_tokens":128}]));
    for (path, name) in [
        ("/audio/transcriptions", "asr"), ("/audio/speech", "tts"),
        ("/images/generations", "image"), ("/videos/generations", "video"),
    ] {
        let capability = path.trim_start_matches('/');
        rows.push(Model {kind:"unknown".into(), endpoints:vec![capability.into()], ..model(name)});
        pools.insert(capability.into(), json!([{"model":format!("manual/{name}"),"upstream_id":"fixture"}]));
    }
    let mut source = upstream("fixture");
    source.protocol = "openai".into();
    g.registry.lock().unwrap().put(source, rows);
    auto::configure(&g, &admin(), json!({
        "candidates": [{"model":"manual/chat","upstream_id":"fixture"}],
        "capability_candidates": pools
    })).ok().unwrap();
    let caller = principal("alice");
    let headers = HeaderMap::new();
    assert_eq!(auto::resolve(&g, &caller, &body("Hello"), &headers).await.unwrap().resolved_model, "manual/chat");
    let image_request = json!({
        "model":"auto","messages":[{"role":"user","content":[
            {"type":"text","text":"Read the sign"},
            {"type":"image_url","image_url":{"url":"https://example.test/image.png"}}
        ]}],"max_tokens":128
    });
    assert_eq!(auto::resolve(&g, &caller, &image_request, &headers).await.unwrap().resolved_model, "manual/vision");
    for (path, name) in [
        ("/audio/transcriptions", "asr"), ("/audio/speech", "tts"),
        ("/images/generations", "image"), ("/videos/generations", "video"),
    ] {
        assert_eq!(auto::resolve_capability(&g, &caller, &headers, path).unwrap().resolved_model, format!("manual/{name}"));
    }
    std::fs::remove_dir_all(root).unwrap();
}
