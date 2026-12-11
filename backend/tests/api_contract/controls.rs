use super::*;
use axum::{
    extract::Path,
    routing::{get, post},
};
use std::{
    collections::HashMap,
    process::{Child, Command},
    sync::{Arc, Mutex},
};
use tokio::task::JoinHandle;

const CONTROL: &str = "/fixture-control";
pub const EXECUTOR: &str = "control-executor";
pub const STOP_ONLY: &str = "control-stop-executor";
pub const NODE: &str = "control-node";

#[derive(Clone, Default)]
struct Callbacks(Arc<Mutex<CallbackState>>);

#[derive(Default)]
struct CallbackState {
    origin: String,
    token: String,
    valid_proof: bool,
    starts: u64,
    stops: u64,
    executions: HashMap<String, Execution>,
}

struct Execution {
    token: String,
    process: Option<Child>,
}

fn start_process() -> Child {
    Command::new("/bin/sleep").arg("600").spawn().unwrap()
}

async fn fixture_control(State(state): State<Callbacks>, Json(input): Json<Value>) -> StatusCode {
    let mut state = state.0.lock().unwrap();
    if let Some(origin) = input["controller"].as_str() {
        state.origin = origin.to_owned();
        state.token = input["submitter"].as_str().unwrap().to_owned();
    }
    if let Some(valid) = input["valid"].as_bool() {
        state.valid_proof = valid;
    }
    if let Some(permit) = input["permit_id"].as_str() {
        state.executions.insert(
            permit.to_owned(),
            Execution {
                token: input["execution_token"].as_str().unwrap().to_owned(),
                process: Some(start_process()),
            },
        );
    }
    StatusCode::NO_CONTENT
}

async fn fixture_status(State(state): State<Callbacks>, Path(permit): Path<String>) -> Json<Value> {
    let mut state = state.0.lock().unwrap();
    let running = state
        .executions
        .get_mut(&permit)
        .and_then(|item| item.process.as_mut())
        .is_some_and(|process| process.try_wait().unwrap().is_none());
    Json(json!({"starts":state.starts,"stops":state.stops,"running":running}))
}

async fn fixture_start(State(state): State<Callbacks>, Json(body): Json<Value>) -> Json<Value> {
    let permit = body["permit_id"].as_str().unwrap();
    let (origin, token) = {
        let mut state = state.0.lock().unwrap();
        state.starts += 1;
        (state.origin.clone(), state.token.clone())
    };
    let rejected = body["input"]["reject"] == true;
    let started = if rejected {
        false
    } else {
        let body = json!({"executor_id":body["executor_id"],"upstream_url":body["upstream_url"],
            "model_id":body["model_id"],"execution_token":body["execution_token"],
            "execution_id":body["execution_id"],"claim":true});
        Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(format!("{origin}/api/v1/permits/{permit}/verify"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
            .status()
            == 200
    };
    state.0.lock().unwrap().executions.insert(
        permit.to_owned(),
        Execution {
            token: body["execution_token"].as_str().unwrap().to_owned(),
            process: started.then(start_process),
        },
    );
    Json(json!({"permit_id":permit,"execution_id":body["execution_id"],"started":started}))
}

async fn fixture_stop(State(state): State<Callbacks>, Json(body): Json<Value>) -> Json<Value> {
    let mut state = state.0.lock().unwrap();
    state.stops += 1;
    let valid = state.valid_proof;
    let record = state
        .executions
        .get_mut(body["permit_id"].as_str().unwrap())
        .unwrap();
    if valid
        && let Some(process) = &mut record.process
        && process.try_wait().unwrap().is_none()
    {
        process.kill().unwrap();
        process.wait().unwrap();
    }
    Json(
        json!({"nonce":if valid { body["nonce"].clone() } else { json!("wrong") },
        "execution_id":body["execution_id"],"execution_token":record.token,
        "native_exit_barrier":true,"model_unloaded":true,"evidence":"fixture process exited"}),
    )
}

pub fn routes() -> Router {
    Router::new()
        .route(CONTROL, post(fixture_control))
        .route("/fixture-control/{permit}", get(fixture_status))
        .route("/control/start", post(fixture_start))
        .route("/control/stop", post(fixture_stop))
        .with_state(Callbacks::default())
}

struct Heartbeat(JoinHandle<()>);
impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn heartbeat(api: &Api<'_>, worker: &str) -> Heartbeat {
    let (client, origin, submitter, worker) = (
        api.client.clone(),
        api.url.to_owned(),
        api.token.to_owned(),
        worker.to_owned(),
    );
    Heartbeat(tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            interval.tick().await;
            let _ = client
                .post(format!("{origin}/api/v1/workers/{NODE}/heartbeat"))
                .bearer_auth(&worker)
                .json(&json!({
                    "session_id":"api-contract","report":{"observed_at":chrono::Utc::now(),
                    "cpu_logical_count":2,"cpu_used_percent":0,
                    "memory_total_mib":8192,"memory_available_mib":8192}}))
                .send()
                .await;
            let _ = client
                .post(format!("{origin}/api/v1/integrations/heartbeat"))
                .bearer_auth(&submitter)
                .json(&json!({"revision":1}))
                .send()
                .await;
        }
    }))
}

async fn permit(api: &Api<'_>, target: &str) -> Value {
    api.expect(Method::GET, "/api/v1/permits", None, 200)
        .await
        .value["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["permit_id"] == target)
        .unwrap()
        .clone()
}

async fn status(fixture: &Api<'_>, target: &str) -> Value {
    fixture
        .expect(Method::GET, &format!("{CONTROL}/{target}"), None, 200)
        .await
        .value
}

async fn request_stop(api: &Api<'_>, target: &str) {
    api.expect(
        Method::POST,
        &format!("/api/v1/permits/{target}/stop"),
        Some(json!({})),
        200,
    )
    .await;
}

async fn wait_released(api: &Api<'_>, target: &str) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while permit(api, target).await["state"] != "released" {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("matching stop callback did not release permit");
}

async fn pending(api: &Api<'_>) -> Value {
    api.expect(
        Method::POST,
        "/api/v1/integrations/heartbeat",
        Some(json!({"revision":1})),
        200,
    )
    .await
    .value["data"]["stop_requests"][0]
        .clone()
}

pub async fn verify(
    docker_controller: &str,
    origin: &str,
    provider: &str,
    worker_token: &str,
    submitter: &Api<'_>,
    admin: &Api<'_>,
) {
    let fixture = Api {
        client: submitter.client,
        url: origin,
        token: "",
    };
    fixture
        .expect(
            Method::POST,
            CONTROL,
            Some(json!({"controller":submitter.url,"submitter":submitter.token})),
            204,
        )
        .await;
    let _heartbeat = heartbeat(submitter, worker_token);
    let registration = json!({"protocol_version":1,"revision":0,"executors":[EXECUTOR,STOP_ONLY],
        "stop_protocol":"permit-native-exit-v1","controls":[
        {"executor_id":EXECUTOR,"start_url":format!("{origin}/control/start"),"stop_url":format!("{origin}/control/stop")},
        {"executor_id":STOP_ONLY,"stop_url":format!("{origin}/control/stop")}]});
    let route = "/api/v1/integrations";
    let mut unapproved = registration.clone();
    unapproved["controls"] =
        json!([{"executor_id":EXECUTOR,"stop_url":"http://unapproved.invalid/stop"}]);
    submitter
        .expect(Method::POST, route, Some(unapproved), 422)
        .await;
    submitter
        .expect(Method::POST, route, Some(registration), 200)
        .await;
    pending(submitter).await;
    let route = "/api/v1/integrations/executions";
    let command = json!({"request":{"executor_id":EXECUTOR,"upstream_url":provider,"model_id":"calculation",
        "execution_token":fixture_secret()},"input":{"task":"fixture"},"idempotency_key":"controlled-one"});
    let started = submitter
        .expect(Method::POST, route, Some(command.clone()), 200)
        .await
        .value;
    assert_eq!(started["data"]["phase"], "running");
    let target = started["data"]["permit_id"].as_str().unwrap();
    let calls = status(&fixture, target).await;
    assert_eq!(calls["starts"], 1);
    assert_eq!(calls["running"], true);
    let repeated = submitter
        .expect(Method::POST, route, Some(command.clone()), 200)
        .await
        .value;
    assert_eq!(repeated["data"]["replayed"], false);
    let mut different = command.clone();
    different["input"] = json!({"different":true});
    submitter
        .expect(Method::POST, route, Some(different), 409)
        .await;
    let mut over_budget = command.clone();
    over_budget["idempotency_key"] = json!("controlled-capacity");
    over_budget["request"]["execution_token"] = json!(fixture_secret());
    submitter
        .expect(Method::POST, route, Some(over_budget), 429)
        .await;
    assert_eq!(status(&fixture, target).await["starts"], 1);

    let first = permit(submitter, target).await["lease_until"]
        .as_str()
        .unwrap()
        .to_owned();
    tokio::time::timeout(Duration::from_secs(10), async {
        while permit(submitter, target).await["lease_until"]
            .as_str()
            .unwrap()
            <= first.as_str()
        {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("controller did not renew active computation lease");
    request_stop(submitter, target).await;
    tokio::time::timeout(Duration::from_secs(12), async {
        while status(&fixture, target).await["stops"] == 0 {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .unwrap();
    assert_ne!(permit(submitter, target).await["state"], "released");
    let nonce = pending(submitter).await["nonce"].clone();
    assert!(nonce.is_string());
    docker(&["restart", "--time", "2", docker_controller]);
    wait_status(
        submitter.client,
        &format!("{}/health", submitter.url),
        None,
        200,
    )
    .await;
    assert_eq!(pending(submitter).await["nonce"], nonce);
    assert_eq!(status(&fixture, target).await["running"], true);
    fixture
        .expect(Method::POST, CONTROL, Some(json!({"valid":true})), 204)
        .await;
    wait_released(submitter, target).await;
    assert_eq!(status(&fixture, target).await["running"], false);

    let mut unknown = command.clone();
    unknown["idempotency_key"] = json!("controlled-unknown");
    unknown["request"]["execution_token"] = json!(fixture_secret());
    unknown["input"] = json!({"reject":true});
    let started = submitter
        .expect(Method::POST, route, Some(unknown), 200)
        .await
        .value;
    assert_eq!(started["data"]["phase"], "unknown");
    wait_released(submitter, started["data"]["permit_id"].as_str().unwrap()).await;

    let mut external = command["request"].clone();
    external["executor_id"] = json!(STOP_ONLY);
    external["model_id"] = json!("self-started");
    external["execution_token"] = json!(fixture_secret());
    let response = submitter
        .client
        .post(format!("{}/api/v1/permits", submitter.url))
        .bearer_auth(submitter.token)
        .header("Idempotency-Key", "stop-only")
        .json(&external)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let value: Value = response.json().await.unwrap();
    let target = value["data"]["permit_id"].as_str().unwrap();
    external["execution_id"] = json!("external-execution");
    external["claim"] = json!(true);
    submitter
        .expect(
            Method::POST,
            &format!("/api/v1/permits/{target}/verify"),
            Some(external.clone()),
            200,
        )
        .await;
    fixture
        .expect(
            Method::POST,
            CONTROL,
            Some(json!({"permit_id":target,"execution_token":external["execution_token"]})),
            204,
        )
        .await;
    request_stop(submitter, target).await;
    wait_released(submitter, target).await;
    assert_eq!(status(&fixture, target).await["running"], false);

    let mut delegated = command;
    delegated["app_id"] = json!("fixture");
    delegated["idempotency_key"] = json!("admin-start");
    delegated["request"]["execution_token"] = json!(fixture_secret());
    let started = admin
        .expect(Method::POST, route, Some(delegated), 200)
        .await
        .value;
    assert_eq!(started["data"]["phase"], "running");
    let target = started["data"]["permit_id"].as_str().unwrap();
    request_stop(admin, target).await;
    wait_released(submitter, target).await;
}
