//! Unified gateway, model workspace and PostgreSQL contracts in a disposable Docker network.
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use reqwest::Client;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, time::Duration};

#[path = "api_contract/controls.rs"]
mod controls;
mod support;
use support::{Lab, docker, fixture_secret, mount, wait_status};

const ECHO: &str = "contract echo";
const MODEL: &str = "registered/contract-echo";
const UPSTREAM: &str = "registered-contract";

async fn provider_fixture(State(tokens): State<[String; 3]>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let method = request.method().clone();
    if path.starts_with("/v1000/") {
        let token = request
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default();
        let Some(index) = tokens.iter().position(|known| known == token) else {
            return Json(json!({"code":10001})).into_response();
        };
        let username = ["contract-admin", "contract-user", "contract-other"][index];
        return if path == "/v1000/user/check" {
            Json(
                json!({"code":0,"data":{"id":username,"role_code":if index == 0 {
                "system_admin"
            } else {"user"},"enable":1,"delete":0}}),
            )
            .into_response()
        } else {
            Json(json!({"sub":username,"preferred_username":username})).into_response()
        };
    }
    match (method, path.as_str()) {
        (Method::GET, "/v1/models") => {
            Json(json!({"data":[{"id":"contract-echo"}]})).into_response()
        }
        (Method::GET, "/v1/files/file-owned") | (Method::POST, "/v1/files") => {
            Json(json!({"id":"file-owned","object":"file"})).into_response()
        }
        (Method::POST, "/v1/chat/completions") => {
            let body = axum::body::to_bytes(request.into_body(), 65536)
                .await
                .unwrap();
            let input: Value = serde_json::from_slice(&body).unwrap();
            if input["stream"] == true {
                return ([("content-type", "text/event-stream")],
                    "data: {\"choices\":[{\"delta\":{\"content\":\"contract echo\"}}]}\n\ndata: [DONE]\n\n").into_response();
            }
            Json(json!({"id":"contract","object":"chat.completion","model":input["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":ECHO},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":1,"completion_tokens":2,"total_tokens":3}})).into_response()
        }
        (Method::GET, "/fixture-ready") => StatusCode::OK.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
#[ignore = "private VOS identity and provider fixture launched by the API acceptance"]
async fn api_contract_fixture() {
    let tokens = ["ADMIN", "USER", "OTHER"]
        .map(|role| env::var(format!("SCHEDULER_TEST_VOS_{role}")).expect("fixture token"));
    let app = Router::new()
        .fallback(any(provider_fixture))
        .with_state(tokens)
        .merge(controls::routes());
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

struct Reply {
    value: Value,
    headers: HeaderMap,
    text: String,
}

struct Api<'a> {
    client: &'a Client,
    url: &'a str,
    token: &'a str,
}

impl Api<'_> {
    async fn expect(&self, method: Method, path: &str, body: Option<Value>, status: u16) -> Reply {
        self.send(method, path, body, status, None).await
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        status: u16,
        pin: Option<&str>,
    ) -> Reply {
        let mut request = self
            .client
            .request(method.clone(), format!("{}{path}", self.url));
        if !self.token.is_empty() {
            request = request.bearer_auth(self.token);
        }
        if let Some(pin) = pin {
            request = request.header("X-VRouter-Upstream", pin);
        }
        if let Some(body) = body {
            request = match body {
                Value::String(raw) => request.header("content-type", "application/json").body(raw),
                value => request.json(&value),
            };
        }
        let reply = request.send().await.unwrap();
        let actual = reply.status().as_u16();
        let headers = reply.headers().clone();
        let text = reply.text().await.unwrap();
        assert_eq!(actual, status, "{method} {path}");
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Reply {
            value,
            headers,
            text,
        }
    }

    async fn failure(&self, method: Method, path: &str, body: Option<Value>, status: u16) {
        let reply = self.expect(method, path, body, status).await;
        let spec: Value =
            serde_json::from_str(include_str!("../../api/error-contract.json")).unwrap();
        for field in spec["required_error_fields"].as_array().unwrap() {
            assert!(
                reply.value.get(field.as_str().unwrap()).is_some(),
                "{path} missing field {field}"
            );
        }
        assert_eq!(
            reply.value["request_id"],
            reply.headers["x-request-id"].to_str().unwrap()
        );
        if status == 401 {
            assert_eq!(reply.headers["www-authenticate"], "Bearer");
        }
    }
}

fn registration(base: &str) -> Value {
    json!({"service_id":"contract","name":"Contract fixture","ttl_seconds":3600,
        "base_url":base,"protocol":"chat_completions","model":"contract-echo",
        "model_kind":"chat","endpoints":["chat/completions","responses","messages"],
        "visibility":"public","scheduler":{"mode":"cloud"}})
}

fn message(model: &str, prompt: &str) -> Value {
    json!({"model":model,"messages":[{"role":"user","content":prompt}],"max_tokens":8})
}

#[tokio::test]
#[ignore = "requires Docker with the application runtime and an isolated PostgreSQL image"]
async fn gateway_api_contract_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let mut lab = Lab::create("api-contract");
    let (database, password) = lab.postgres().await;
    let gateway_token = fixture_secret();
    let submitter_token = fixture_secret();
    let worker_token = fixture_secret();
    let [admin_token, user_token, other_token] = [(); 3].map(|()| fixture_secret());
    let identity = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let fixture_env = lab.private_file("fixture.env", format!(
        "SCHEDULER_TEST_VOS_ADMIN={admin_token}\nSCHEDULER_TEST_VOS_USER={user_token}\nSCHEDULER_TEST_VOS_OTHER={other_token}\n"
    ));
    let fixture = lab.start(
        "fixture",
        &[
            "--user",
            &identity,
            "--env-file",
            fixture_env.to_str().unwrap(),
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--ignored",
            "--exact",
            "api_contract_fixture",
        ],
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    wait_status(
        &client,
        &format!("http://{}:8080/fixture-ready", lab.ip(&fixture)),
        None,
        200,
    )
    .await;
    let fixture_url = format!("http://{}:8080", lab.ip(&fixture));
    let provider = format!("{fixture_url}/v1");
    let executors = [controls::EXECUTOR, controls::STOP_ONLY].map(|id| {
        json!({"id":id,"contract_version":"1",
            "task_type":if id == controls::EXECUTOR {"compute.demo"} else {"model.infer"},
            "node_id":controls::NODE,"app_id":"fixture","upstream_urls":[provider],
            "resources":{"cpu_millicores":1000,"memory_mib":128}})
    });
    let config = lab.private_file(
        "config/controller.json",
        json!({"principals":[
        {"role":"admin","app_id":"api-admin","token":fixture_secret()},
        {"role":"submitter","app_id":"fixture","token":submitter_token},
        {"role":"worker","app_id":"worker","node_id":controls::NODE,"token":worker_token}],
        "nodes":[{"id":controls::NODE,"capacities":{"cpu_millicores":1000,"memory_mib":8192}}],
        "executors":executors})
        .to_string(),
    );
    let scheduler = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let launch = |lab: &mut Lab, name: &str, database_url: &str| {
        let data = lab.root.join(name);
        fs::create_dir(&data).unwrap();
        let settings = lab.private_file(&format!("{name}.env"), format!(
            "SCHEDULER_DATABASE_URL={database_url}\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=true\nSCHEDULER_VOS_URL={fixture_url}\nVOS_APP_VERSION=api-contract-fixture\nV_ROUTER_AUTH_DISABLED=false\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={gateway_token}\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_CONTROLLER_URL=http://127.0.0.1:38120\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_SCHEDULER_MODEL_MANAGEMENT_URL=http://127.0.0.1:6005\nMODEL_HUB_LISTEN=0.0.0.0:6005\nMODELS_BASE_DIR=/data/models\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_MODEL_HUB_URL=\nV_SCHEDULER_OLLAMA_QA_URL=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"
        ));
        lab.start(
            name,
            &[
                "--user",
                &identity,
                "--env-file",
                settings.to_str().unwrap(),
                "-v",
                &mount(config.parent().unwrap(), "/config:ro"),
                "-v",
                &mount(&data, "/data"),
                "-v",
                &mount(&scheduler, "/scheduler:ro"),
                "--entrypoint",
                "/scheduler",
                &runtime,
                "controller",
                "--config",
                "/config/controller.json",
                "--listen",
                "0.0.0.0:38120",
            ],
        )
    };
    let controller = launch(
        &mut lab,
        "controller",
        &format!("postgres://postgres:{password}@pg:5432/test"),
    );
    let ip = lab.ip(&controller);
    let gateway = format!("http://{ip}:8080");
    let hub = format!("http://{ip}:6005");
    let control = format!("http://{ip}:38120");
    for health in [
        format!("{gateway}/healthz"),
        format!("{hub}/health"),
        format!("{control}/health"),
    ] {
        wait_status(&client, &health, None, 200).await;
    }
    let api = |token| Api {
        client: &client,
        url: &gateway,
        token,
    };
    let admin = api(&admin_token);
    let user = api(&user_token);
    let other = api(&other_token);
    let service = api(&gateway_token);
    let none = api("");
    const DELETE: Method = Method::DELETE;
    const GET: Method = Method::GET;
    const POST: Method = Method::POST;
    const PUT: Method = Method::PUT;
    for path in ["/api/v1/status", "/model-hub/api/v1/models"] {
        none.failure(GET, path, None, 401).await;
    }
    user.expect(GET, "/api/v1/status", None, 200).await;
    assert_eq!(
        user.expect(GET, "/model-hub/api/v1/models", None, 200)
            .await
            .value,
        json!([])
    );
    for path in ["/api/v1/model-residency", "/api/v1/model-lifecycle"] {
        admin.expect(GET, path, None, 200).await;
        user.failure(GET, path, None, 403).await;
    }
    let settings = json!({"idle_seconds":60});
    admin
        .expect(PUT, "/api/v1/model-residency", Some(settings.clone()), 200)
        .await;
    user.expect(PUT, "/api/v1/model-residency", Some(settings), 403)
        .await;
    let nodes = "/scheduler/api/v1/nodes";
    admin.expect(GET, nodes, None, 200).await;
    for (token, status) in [
        (user_token.as_str(), 403),
        (submitter_token.as_str(), 403),
        (gateway_token.as_str(), 401),
        ("expired", 401),
    ] {
        api(token).failure(GET, nodes, None, status).await;
    }
    let submitter = api(&submitter_token);
    let direct = client
        .get(format!("{control}/api/v1/tasks"))
        .header("authorization", format!("bearer {submitter_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(direct.status(), 200);
    submitter
        .failure(GET, "/model-hub/api/v1/models", None, 401)
        .await;
    for (actor, path) in [
        (&service, "/api/v1/registrations"),
        (&admin, "/scheduler/api/v1/tasks"),
        (&user, "/model-hub/api/v1/models/pull"),
    ] {
        actor.failure(POST, path, Some(json!("{")), 400).await;
    }
    for path in ["/scheduler/api/v1/unknown", "/model-hub/api/v1/unknown"] {
        admin.failure(GET, path, None, 404).await;
    }

    service
        .expect(
            POST,
            "/api/v1/registrations",
            Some(registration(&provider)),
            200,
        )
        .await;
    for path in ["/v1/chat/completions", "/v1/responses", "/v1/messages"] {
        let input = if path == "/v1/responses" {
            json!({"model":MODEL,"input":"echo","max_output_tokens":8})
        } else {
            message(MODEL, "echo")
        };
        assert!(
            user.expect(POST, path, Some(input), 200)
                .await
                .text
                .contains(ECHO)
        );
    }
    for language in ["zh-CN", "en"] {
        let doc = user
            .expect(GET, &format!("/api/v1/apidoc?lang={language}"), None, 200)
            .await
            .value;
        let groups = doc["groups"].as_array().unwrap();
        for id in [
            "system",
            "openai",
            "anthropic",
            "manage",
            "resource",
            "video-structure",
            "typesafe",
        ] {
            assert!(
                groups.iter().any(|group| group["id"] == id),
                "{language}: {id}"
            );
        }
        assert!(groups.iter().all(|group| group["endpoints"].is_array()));
        assert!(
            groups
                .iter()
                .flat_map(|group| group["endpoints"].as_array().unwrap())
                .any(|endpoint| endpoint["path"] == "/api/v1/registrations")
        );
    }

    let upstreams = "/api/v1/upstreams";
    let created = user.expect(POST, upstreams, Some(json!({"name":"Preserved upstream","kind":"cloud",
        "base_url":provider,"protocol":"chat_completions","visibility":"private","api_key":fixture_secret()})), 201).await.value;
    assert_eq!(created["api_key"], "");
    assert_eq!(created["has_key"], true);
    let id = created["id"].as_str().unwrap();
    let path = format!("{upstreams}/{id}");
    let updated = user
        .expect(
            PUT,
            &path,
            Some(json!({"name":"Updated upstream","base_url":provider,
        "protocol":"chat_completions","api_key":""})),
            200,
        )
        .await
        .value;
    assert_eq!(updated["id"], id);
    assert_eq!(updated["visibility"], "private");
    assert_eq!(updated["kind"], "cloud");
    assert_eq!(updated["has_key"], true);
    user.expect(POST, &format!("{path}/refresh"), Some(json!({})), 200)
        .await;
    let diagnosis = user.expect(POST, &format!("{upstreams}/probe"), Some(json!({"name":"Fixture probe",
        "kind":"cloud","base_url":provider,"protocol":"chat_completions","test_model":"contract-echo"})), 200).await.value;
    assert_eq!(diagnosis["ok"], true);
    assert_eq!(diagnosis["test_ok"], true);
    user.expect(DELETE, &path, None, 204).await;

    let private = user
        .expect(
            POST,
            "/api/v1/registrations",
            Some(json!({"service_id":"private-fixture",
        "base_url":provider,"protocol":"chat_completions","model":"private-echo",
        "endpoints":["chat/completions"],"visibility":"private"})),
            200,
        )
        .await
        .value;
    let private_id = private["upstream"]["id"].as_str().unwrap();
    let catalog = other.expect(GET, "/v1/models", None, 200).await.value;
    assert!(
        catalog["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|model| model["id"] != "registered/private-echo")
    );
    other
        .send(
            POST,
            "/v1/chat/completions",
            Some(message("private-echo", "echo")),
            404,
            Some(private_id),
        )
        .await;
    let path = format!("/api/v1/registrations/{private_id}");
    user.expect(
        POST,
        &format!("{path}/heartbeat"),
        Some(json!({"ttl_seconds":90})),
        200,
    )
    .await;
    user.expect(DELETE, &path, None, 204).await;

    let reply = user
        .send(
            POST,
            "/v1/files",
            Some(json!({"purpose":"fixture"})),
            200,
            Some(UPSTREAM),
        )
        .await;
    assert_eq!(reply.value["id"], "file-owned");
    for (actor, status) in [(&other, 404), (&user, 200), (&service, 200)] {
        actor
            .send(GET, "/v1/files/file-owned", None, status, Some(UPSTREAM))
            .await;
    }
    for (disabled, status) in [(true, 503), (false, 200)] {
        service
            .expect(
                PUT,
                &format!("{upstreams}/{UPSTREAM}/routing"),
                Some(json!({"weight":1,"disabled":disabled})),
                200,
            )
            .await;
        user.expect(
            POST,
            "/v1/chat/completions",
            Some(message(MODEL, "echo")),
            status,
        )
        .await;
    }
    let usage = user
        .expect(GET, "/api/v1/usage?period=all", None, 200)
        .await
        .value;
    for field in ["totals", "per_model", "per_upstream", "per_user", "recent"] {
        assert!(usage.get(field).is_some(), "missing usage field {field}");
    }
    assert!(usage["totals"]["requests"].as_u64().unwrap() >= 4);

    let control_submitter = Api {
        client: &client,
        url: &control,
        token: &submitter_token,
    };
    let control_admin = Api {
        client: &client,
        url: &control,
        token: &admin_token,
    };
    controls::verify(
        &controller,
        &fixture_url,
        &provider,
        &worker_token,
        &control_submitter,
        &control_admin,
    )
    .await;
    service
        .expect(
            POST,
            "/api/v1/registrations",
            Some(registration(&provider)),
            200,
        )
        .await;

    let auto = "/api/v1/auto-routing";
    for path in [auto, "/api/v1/auto-routing/candidates"] {
        user.expect(GET, path, None, 403).await;
        admin.expect(GET, path, None, 200).await;
    }
    let config = json!({"enabled":true,"revision":0,"classifier":"rules","candidates":[
        {"model":MODEL,"upstream_id":UPSTREAM,"tier":"complex","context_tokens":32768,"max_output_tokens":4096}]});
    let saved = admin
        .expect(PUT, auto, Some(config.clone()), 200)
        .await
        .value;
    user.expect(PUT, auto, Some(saved.clone()), 403).await;
    admin.expect(PUT, auto, Some(config), 409).await;
    assert!(
        user.expect(GET, "/v1/models", None, 200).await.value["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|model| model["id"] == "auto")
    );
    let prompt = message("auto", "Explain a concurrency issue");
    let result = user
        .expect(POST, &format!("{auto}/test"), Some(prompt.clone()), 200)
        .await
        .value;
    assert_eq!(result["resolved_model"], MODEL);
    for stream in [false, true] {
        let mut prompt = prompt.clone();
        prompt["stream"] = json!(stream);
        let reply = user
            .expect(POST, "/v1/chat/completions", Some(prompt), 200)
            .await;
        assert!(reply.text.contains(ECHO));
        assert_eq!(reply.headers["x-vscheduler-auto-model"], MODEL);
        if stream {
            assert!(reply.text.contains("[DONE]"));
        }
    }
    let usage = admin
        .expect(GET, "/api/v1/usage?period=all", None, 200)
        .await
        .value;
    assert!(
        usage["recent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["auto_routing"]["resolved_model"] == MODEL)
    );
    let mut disabled = saved;
    disabled["enabled"] = json!(false);
    let saved = admin.expect(PUT, auto, Some(disabled), 200).await.value;
    // The legacy flag is retained for old clients while the Auto virtual model stays callable.
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["candidates"][0]["model"], MODEL);
    user.expect(POST, "/v1/chat/completions", Some(prompt), 200)
        .await;
    if env::var("SCHEDULER_AUTO_UI_HOLD").as_deref() == Ok("1") {
        lab.private_file(
            "ui-session.json",
            json!({"gateway":gateway,"token":admin_token,
            "config":saved,"controller_container":controller})
            .to_string(),
        );
        println!("Auto UI ready in {}", lab.root.display());
        let stop = lab.root.join("ui-done");
        let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
        tokio::time::timeout(Duration::from_secs(3600), async {
            while !stop.exists() {
                tokio::select! {
                    _ = heartbeat.tick() => {
                        service.expect(POST,"/api/v1/registrations/registered-contract/heartbeat",
                            Some(json!({"ttl_seconds":3600})),200).await;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
        })
        .await
        .expect("browser fixture was not released within one hour");
    }
    let mut base_stream = message(MODEL, "echo");
    base_stream["stream"] = json!(true);
    let streamed = user
        .expect(POST, "/v1/chat/completions", Some(base_stream), 200)
        .await;
    assert!(streamed.text.contains(ECHO) && streamed.text.contains("[DONE]"));

    docker(&["stop", "--time", "2", &database]);
    admin.failure(GET, nodes, None, 503).await;
    user.expect(
        POST,
        "/v1/chat/completions",
        Some(message(MODEL, "echo")),
        200,
    )
    .await;
    user.expect(GET, "/model-hub/api/v1/models", None, 200)
        .await;
    docker(&["start", &database]);
    wait_status(
        &client,
        &format!("{gateway}{nodes}"),
        Some(&admin_token),
        200,
    )
    .await;
    let unavailable = launch(
        &mut lab,
        "initially-offline",
        "postgres://unavailable:unused@127.0.0.1:1/test",
    );
    let boot = format!("http://{}:8080", lab.ip(&unavailable));
    wait_status(&client, &format!("{boot}/healthz"), None, 200).await;
    Api {
        client: &client,
        url: &boot,
        token: &gateway_token,
    }
    .expect(
        POST,
        "/api/v1/registrations",
        Some(registration(&provider)),
        200,
    )
    .await;
    Api {
        client: &client,
        url: &boot,
        token: &user_token,
    }
    .expect(
        POST,
        "/v1/chat/completions",
        Some(message(MODEL, "echo")),
        200,
    )
    .await;
    Api {
        client: &client,
        url: &boot,
        token: &admin_token,
    }
    .failure(GET, nodes, None, 503)
    .await;
    let model_hub = Api {
        client: &client,
        url: &hub,
        token: "",
    };
    let version = model_hub
        .expect(GET, "/api/v1/version", None, 200)
        .await
        .value;
    assert_eq!(version["images"].as_array().unwrap().len(), 4);
}
