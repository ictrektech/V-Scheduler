use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{ANSWER, INFER, worker};

struct Job {
    started: Instant,
    status: &'static str,
    hold: bool,
}

struct Fixture {
    platform: String,
    adapter: String,
    control: String,
    upstream: String,
    guard: String,
    backend: String,
    unavailable: bool,
    calls: u64,
    jobs: HashMap<String, Job>,
}

fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
        .unwrap_or_default()
}

async fn serve(State(state): State<Arc<Mutex<Fixture>>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let headers = request.headers().clone();
    let raw = axum::body::to_bytes(request.into_body(), 65_536)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    let result = match path.as_str() {
        "/ready" | "/health" => json!({"healthy":true}),
        "/v1000/user/check" => {
            if bearer(&headers) != state.lock().unwrap().platform {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            json!({"code":0,"data":{"id":"fixture-administrator","role_code":"system_admin","enable":1,"delete":0}})
        }
        "/v1000/app/list" => json!({"code":0,"data":{"total":1,"data":[
            {"app_id":"com.ictrek.modelinfer","installed_app_id":"fixture-install","state":"installed","version":"test"}]}}),
        "/v1000/app/detail" => json!({"code":0,"data":{"state":"installed","configs_json":{
            "VOS_MODELINFER_PORT":"8080","VOS_MODELINFER_URL_BASE":"/app/com.ictrek.modelinfer"}}}),
        "/v1000/cluster/status" => json!({"code":0,"data":{"initialized":false}}),
        "/app/com.ictrek.modelinfer/api/nodes" => {
            if state.lock().unwrap().unavailable {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let nodes: Vec<Value> = (1..=4).map(|i| json!({
                "id":format!("modelinfer-{i}"),"name":worker(i),"arch":"aarch64",
                "gpu_model":"NVIDIA GB10","gpu_devices":[{"index":0,"name":"NVIDIA GB10","memory_total_mib":131072}],
                "status":"online","busy":true,"monitor_state":"deployed","ssh_user":"must-not-copy",
                "has_key":true,"monitor_last_error":"must-not-copy",
            })).collect();
            json!({"code":0,"data":{"data":nodes,"total":4,"pages":1,"page_num":1,"page_size":100}})
        }
        path if path.starts_with("/app/com.ictrek.modelinfer/api/nodes/")
            && path.ends_with("/metrics") =>
        {
            let now = chrono::Utc::now().timestamp();
            json!({"code":0,"data":{"groups":[
                {"key":"cpu_usage","series":[{"labels":{"instance":"must-not-copy"},"points":[[now,12.5]]}]},
                {"key":"mem_usage","series":[{"points":[[now,42]]}]},
                {"key":"gpu_util","series":[{"points":[[now,3]]}]},
            ]}})
        }
        "/fixture-state" => {
            let mut fixture = state.lock().unwrap();
            if bearer(&headers) != fixture.guard {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            if let Some(value) = body["unavailable"].as_bool() {
                fixture.unavailable = value;
            }
            if let Some(value) = body["backend"].as_str() {
                fixture.backend = value.into();
            }
            if let Some(value) = body["upstream"].as_str() {
                fixture.upstream = value.into();
            }
            json!({"calls":fixture.calls,"jobs":fixture.jobs.len()})
        }
        "/v1/models" => json!({"object":"list","data":[{"id":"cluster-chat"}]}),
        "/v1/chat/completions" => {
            let (control, upstream, backend, call) = {
                let mut fixture = state.lock().unwrap();
                fixture.calls += 1;
                (
                    fixture.control.clone(),
                    fixture.upstream.clone(),
                    fixture.backend.clone(),
                    fixture.calls,
                )
            };
            let get = |key| {
                headers
                    .get(key)
                    .and_then(|header| header.to_str().ok())
                    .unwrap_or_default()
            };
            let permit = get("x-vscheduler-permit-id");
            let execution = get("x-vscheduler-execution-token");
            if permit.is_empty()
                || execution.is_empty()
                || body["model"] != "cluster-chat"
                || backend.is_empty()
            {
                return StatusCode::UNPROCESSABLE_ENTITY.into_response();
            }
            let check = reqwest::Client::new().post(format!("{control}/api/v1/permits/{permit}/verify"))
                .bearer_auth(backend).json(&json!({
                    "executor_id":INFER,"upstream_url":upstream,"model_id":"cluster-chat",
                    "execution_token":execution,"execution_id":format!("fixture-{call}"),"claim":true
                })).send().await;
            let mut verified = false;
            if let Ok(reply) = check {
                if reply.status().is_success() {
                    verified = reply
                        .json::<Value>()
                        .await
                        .is_ok_and(|body| body["data"]["node_id"] == worker(1));
                }
            }
            if !verified {
                return StatusCode::CONFLICT.into_response();
            }
            json!({"id":"fixture-answer","object":"chat.completion","model":"cluster-chat","choices":[
                {"index":0,"message":{"role":"assistant","content":ANSWER},"finish_reason":"stop"}
            ]})
        }
        path if path.starts_with("/scheduler/executions/") => {
            let Some((id, action)) = path
                .trim_start_matches("/scheduler/executions/")
                .split_once('/')
            else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let mut fixture = state.lock().unwrap();
            if bearer(&headers) != fixture.adapter {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            if matches!(action, "start" | "cancel") {
                let job = fixture.jobs.entry(id.into()).or_insert(Job {
                    started: Instant::now(),
                    status: "running",
                    hold: body["parameters"]["hold"] == true,
                });
                if action == "cancel" {
                    job.status = "cancelled";
                }
            }
            let status = fixture.jobs.get_mut(id).map_or("unknown", |job| {
                if !job.hold
                    && job.status == "running"
                    && job.started.elapsed() > Duration::from_millis(300)
                {
                    job.status = "succeeded";
                }
                job.status
            });
            json!({"status":status,"stopped":matches!(status,"succeeded"|"cancelled"),
                "result":{"fixture":true},"progress":{"percent":if status=="succeeded"{1.0}else{0.5}}})
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(result).into_response()
}

#[tokio::test]
#[ignore = "private VOS, ModelInfer, model and task adapter in the node acceptance network"]
async fn node_fixture() {
    let state = Fixture {
        platform: env::var("FIXTURE_PLATFORM").unwrap(),
        adapter: env::var("FIXTURE_ADAPTER").unwrap(),
        control: "http://controller:38120".into(),
        guard: env::var("FIXTURE_GUARD").unwrap(),
        upstream: String::new(),
        backend: String::new(),
        unavailable: false,
        calls: 0,
        jobs: HashMap::new(),
    };
    let app = Router::new()
        .fallback(any(serve))
        .with_state(Arc::new(Mutex::new(state)));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
