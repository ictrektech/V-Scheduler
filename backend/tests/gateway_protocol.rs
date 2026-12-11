//! Gateway wire compatibility for OpenAI, Responses and Anthropic clients.
use axum::{
    Json, Router,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::any,
};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, time::Duration};

#[path = "support/scheduler_api.rs"]
mod scheduler_api;
mod support;
use scheduler_api::Api;
use support::{Lab, fixture_secret, mount, wait_status};

const HELLO: &str = "Hello";

fn events(wire: &str) -> Vec<Value> {
    wire.replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|frame| {
            let data = frame
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(|value| value.strip_prefix(' ').unwrap_or(value))
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() || data == "[DONE]" {
                None
            } else {
                Some(serde_json::from_str(&data).expect("JSON SSE event"))
            }
        })
        .collect()
}

async fn stream(api: Api<'_>, path: &str, body: Value) -> (Vec<Value>, bool) {
    let response = api.request(Method::POST, path, Some(body), None).await;
    assert_eq!(response.status().as_u16(), 200, "{path} SSE");
    assert!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"))
    );
    let wire = response.text().await.expect("complete stream");
    assert!(!wire.is_empty());
    let done = wire.lines().any(|line| line == "data: [DONE]");
    let records = events(&wire);
    assert!(
        records
            .iter()
            .all(|event| event["error"].is_null() || event["type"] == "response.completed")
    );
    (records, done)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn concatenated(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join("")
}
fn response_text(payload: &Value) -> String {
    concatenated(
        payload["output"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|entry| entry["content"].as_array().into_iter().flatten())
            .filter(|content| content["type"] == "output_text")
            .map(|content| text(&content["text"]).into()),
    )
}
fn message_text(payload: &Value) -> String {
    concatenated(
        payload["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|content| content["type"] == "text")
            .map(|content| text(&content["text"]).into()),
    )
}
fn record<'a>(records: &'a [Value], kind: &str) -> &'a Value {
    records
        .iter()
        .find(|event| event["type"] == kind)
        .expect("terminal protocol event")
}

async fn verify_text(api: Api<'_>, model: &str, expect_fixture: bool) {
    let messages = json!([{"role":"user","content":"Reply with a short greeting."}]);
    let mut chat = json!({"model":model,"messages":messages,"max_tokens":512});
    let (body, _) = api
        .check(
            Method::POST,
            "/v1/chat/completions",
            Some(chat.clone()),
            200,
            None,
        )
        .await;
    let content = text(&body["choices"][0]["message"]["content"]);
    assert!(!content.trim().is_empty());
    if expect_fixture {
        assert_eq!(content, HELLO);
    }
    chat["stream"] = json!(true);
    let (records, done) = stream(api, "/v1/chat/completions", chat).await;
    let content = concatenated(
        records
            .iter()
            .map(|event| text(&event["choices"][0]["delta"]["content"]).into()),
    );
    assert!(!content.trim().is_empty());
    assert!(
        done && records
            .iter()
            .any(|event| event["choices"][0]["finish_reason"].is_string())
    );

    let mut response =
        json!({"model":model,"input":messages,"store":false,"max_output_tokens":512});
    let (body, _) = api
        .check(
            Method::POST,
            "/v1/responses",
            Some(response.clone()),
            200,
            None,
        )
        .await;
    assert!(!response_text(&body).trim().is_empty());
    response["stream"] = json!(true);
    let (records, _) = stream(api, "/v1/responses", response).await;
    let text = concatenated(
        records
            .iter()
            .filter(|event| event["type"] == "response.output_text.delta")
            .map(|event| event["delta"].as_str().unwrap_or_default().into()),
    );
    let final_response = &record(&records, "response.completed")["response"];
    assert_eq!(final_response["status"], "completed");
    assert!(!text.trim().is_empty() && !response_text(final_response).trim().is_empty());
    if expect_fixture {
        assert_eq!(text, HELLO);
        assert_eq!(final_response["usage"]["total_tokens"], 7);
    }

    let mut anthropic = json!({"model":model,"messages":messages,"max_tokens":512});
    let (body, _) = api
        .check(
            Method::POST,
            "/v1/messages",
            Some(anthropic.clone()),
            200,
            None,
        )
        .await;
    assert!(!message_text(&body).trim().is_empty());
    anthropic["stream"] = json!(true);
    let (records, _) = stream(api, "/v1/messages", anthropic).await;
    let text = concatenated(
        records
            .iter()
            .filter(|event| {
                event["type"] == "content_block_delta" && event["delta"]["type"] == "text_delta"
            })
            .map(|event| event["delta"]["text"].as_str().unwrap_or_default().into()),
    );
    let delta = record(&records, "message_delta");
    record(&records, "message_stop");
    assert_eq!(delta["delta"]["stop_reason"], "end_turn");
    assert!(!text.trim().is_empty());
    if expect_fixture {
        assert_eq!(text, HELLO);
        assert_eq!(delta["usage"]["output_tokens"], 2);
    }
    println!("Chat, Responses and Anthropic text in JSON and SSE passed.");
}

async fn fixture(request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if request.method() == Method::GET {
        return Json(json!({"data":[{"id":"native"}]})).into_response();
    }
    if path != "/v1/chat/completions" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let raw = axum::body::to_bytes(request.into_body(), 65536)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&raw).unwrap();
    let tool = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty())
        && !body["messages"]
            .as_array()
            .is_some_and(|messages| messages.iter().any(|message| message["role"] == "tool"));
    let (message, reason) = if tool {
        (
            json!({"role":"assistant","content":null,"tool_calls":[{"index":0,"id":"call_test",
            "type":"function","function":{"name":"weather","arguments":"{\"city\":\"Paris\"}"}}]}),
            "tool_calls",
        )
    } else {
        (json!({"role":"assistant","content":HELLO}), "stop")
    };
    let usage = json!({"prompt_tokens":5,"completion_tokens":2,"total_tokens":7});
    if body["stream"] == true {
        let packets = [
            json!({"choices":[{"index":0,"delta":message,"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]}),
            json!({"choices":[],"usage":usage}),
        ];
        let mut frames = packets.map(|packet| format!("data: {packet}\n\n")).concat();
        frames.push_str("data: [DONE]\n\n");
        return ([("content-type", "text/event-stream")], frames).into_response();
    }
    Json(json!({"choices":[{"index":0,"message":message,"finish_reason":reason}],"usage":usage}))
        .into_response()
}

#[tokio::test]
#[ignore = "private upstream fixture in the gateway protocol network"]
async fn gateway_wire_fixture() {
    let app = Router::new().fallback(any(fixture));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

#[tokio::test]
#[ignore = "requires the isolated gateway runtime for deterministic tests"]
async fn gateway_wire_acceptance() {
    let image = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("gateway-wire");
    let upstream = lab.start(
        "upstream",
        &[
            "--user",
            &user,
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &image,
            "--exact",
            "gateway_wire_fixture",
            "--ignored",
        ],
    );
    let upstream = format!("http://{}:8080/v1", lab.ip(&upstream));
    let key = fixture_secret();
    let settings=lab.private_file("gateway.env",format!(
        "V_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={key}\nV_ROUTER_MODEL_HUB_URL=\n"
    ));
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let (_, password) = lab.postgres().await;
    let runtime=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\n"
    ));
    let config = lab.private_file(
        "config/controller.json",
        json!({"principals":[
        {"role":"admin","app_id":"api-admin","token":fixture_secret()}],"nodes":[],"executors":[]})
        .to_string(),
    );
    let ui = env::var_os("SCHEDULER_TEST_UI_DIR").map(|path| mount(&PathBuf::from(path), "/ui:ro"));
    let config_mount = mount(config.parent().unwrap(), "/config:ro");
    let data_mount = mount(&data, "/data");
    let binary_mount = mount(&binary, "/scheduler:ro");
    let mut options = vec![
        "--user",
        &user,
        "--env-file",
        settings.to_str().unwrap(),
        "--env-file",
        runtime.to_str().unwrap(),
        "-v",
        &config_mount,
        "-v",
        &data_mount,
        "-v",
        &binary_mount,
    ];
    if let Some(ui) = &ui {
        options.extend(["-v", ui]);
    }
    options.extend([
        "--entrypoint",
        "/scheduler",
        &image,
        "controller",
        "--config",
        "/config/controller.json",
        "--listen",
        "0.0.0.0:38120",
    ]);
    if ui.is_some() {
        options.extend(["--ui-dir", "/ui"]);
    }
    let gateway = lab.start("gateway", &options);
    let origin = format!("http://{}:8080", lab.ip(&gateway));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(25))
        .build()
        .unwrap();
    wait_status(&client, &format!("{origin}/healthz"), None, 200).await;
    let api = Api {
        client: &client,
        base: &origin,
        auth: &key,
    };
    api.check(
        Method::POST,
        "/api/v1/upstreams",
        Some(json!({"name":"fixture","protocol":"chat_completions",
        "base_url":upstream,"models":[{"id":"native","capabilities":["chat","tools"]}]})),
        201,
        None,
    )
    .await;
    verify_text(api, "manual/native", true).await;
    let response_tools = json!([{"type":"function","name":"weather","parameters":{"type":"object","properties":{"city":{"type":"string"}}}}]);
    let (records, _) = stream(
        api,
        "/v1/responses",
        json!({"model":"manual/native","input":"weather?",
        "tools":response_tools,"store":false,"stream":true}),
    )
    .await;
    let final_response = &record(&records, "response.completed")["response"]["output"][0];
    assert_eq!(final_response["call_id"], "call_test");
    assert_eq!(
        serde_json::from_str::<Value>(text(&final_response["arguments"])).unwrap(),
        json!({"city":"Paris"})
    );
    let (records, _) = stream(
        api,
        "/v1/messages",
        json!({"model":"manual/native",
        "messages":[{"role":"user","content":"weather?"}],"max_tokens":20,"stream":true,
        "tools":[{"name":"weather","input_schema":{"type":"object"}}]}),
    )
    .await;
    assert_eq!(
        record(&records, "message_delta")["delta"]["stop_reason"],
        "tool_use"
    );
    let args = concatenated(
        records
            .iter()
            .filter(|event| {
                event["type"] == "content_block_delta"
                    && event["delta"]["type"] == "input_json_delta"
            })
            .map(|event| text(&event["delta"]["partial_json"]).into()),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&args).unwrap(),
        json!({"city":"Paris"})
    );
    println!("Deterministic tool arguments, terminal events and token usage passed.");
    if ui.is_some() && env::var("KEEP_TEST_SERVICES").as_deref() == Ok("1") {
        lab.private_file(
            "fixture-access.json",
            json!({"base":origin,"key":key}).to_string(),
        );
        println!(
            "Browser fixture available at {origin}; access configuration is in the private fixture directory."
        );
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {
            result=tokio::signal::ctrl_c()=>result.unwrap(),
            _=terminate.recv()=>{},
        }
    }
}

#[tokio::test]
#[ignore = "requires approved live chat and embedding models; makes real inference calls"]
async fn live_gateway_acceptance() {
    let base = env::var("V_ROUTER_TEST_BASE").expect("set V_ROUTER_TEST_BASE without /v1");
    let key = env::var("V_ROUTER_TEST_KEY").expect("set V_ROUTER_TEST_KEY");
    let chat = env::var("V_ROUTER_TEST_CHAT_MODEL").unwrap_or_else(|_| "local/qwen3:0.6b".into());
    let embedding = env::var("V_ROUTER_TEST_EMBED_MODEL")
        .unwrap_or_else(|_| "local/nomic-embed-text:latest".into());
    let client = Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .unwrap();
    let api = Api {
        client: &client,
        base: base.trim_end_matches('/'),
        auth: &key,
    };
    let (doc, _) = api
        .check(Method::GET, "/api/v1/openapi.json", None, 200, None)
        .await;
    for path in [
        "/v1/chat/completions",
        "/v1/responses",
        "/v1/messages",
        "/v1/embeddings",
        "/api/v1/registrations",
    ] {
        assert!(
            doc["paths"].get(path).is_some(),
            "missing schema path {path}"
        );
    }
    let (models, _) = api.check(Method::GET, "/v1/models", None, 200, None).await;
    let entries = models["data"].as_array().expect("model list");
    for model in [&chat, &embedding] {
        assert!(
            entries.iter().any(|entry| entry["id"] == *model),
            "configured inference model missing"
        );
    }
    verify_text(api, &chat, false).await;
    let (vectors,_)=api.check(Method::POST,"/v1/embeddings",Some(json!({
        "model":embedding,"input":["hello world","different sentence"],"encoding_format":"float"
    })),200,None).await;
    let entries = vectors["data"].as_array().expect("embedding array");
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0]["embedding"], entries[1]["embedding"]);
    for row in entries {
        let values = row["embedding"].as_array().expect("numeric vector");
        assert!(
            !values.is_empty()
                && values
                    .iter()
                    .all(|value| value.as_f64().is_some_and(f64::is_finite))
        );
    }
    println!("Live embeddings returned distinct finite vectors.");
}
