//! Synchronous application binding acceptance with a private VOS/music peer.
#![cfg(target_os = "linux")]

mod support;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chrono::Utc;
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Lab, docker, fixture_secret, mount, wait_status};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const APP: &str = "com.ictrek.v-music";
const MODEL: &str = "fixture-music";
const CONTEXT: &str = "fixture-context";
const ORIGIN: &str = "http://v-music-backend:7080";
const UPSTREAM: &str = "http://v-music-backend:7080/v1";
const CONTROLLER: &str = "http://v-scheduler:38120";
const GATEWAY_MODEL: &str = "v-music/fixture-music";
const MUSIC: &str = "/v1/audio/music/generations";

type Reply = (StatusCode, Json<Value>);
type Peer = Arc<Fixture>;

#[derive(Default)]
struct StateData {
    binding: Option<Value>,
    threads: u64,
    claims: u64,
}

struct Fixture {
    client: Client,
    state: Mutex<StateData>,
}

fn reply(status: u16, value: Value) -> Reply {
    (StatusCode::from_u16(status).unwrap(), Json(value))
}

fn authorization(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|value| value == "Bearer fixture-context")
}

fn settings(threads: u64) -> Value {
    json!({"provider":"fixture","threads":threads})
}

async fn send(
    client: &Client,
    url: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (u16, Value) {
    let mut request = if let Some(body) = body {
        client
            .post(url)
            .header("Idempotency-Key", Uuid::new_v4().simple().to_string())
            .json(&body)
    } else {
        client.get(url)
    };
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn discover(State(fixture): State<Peer>) -> Json<Value> {
    let threads = fixture.state.lock().unwrap().threads;
    Json(
        json!({"service_id":"v-music","name":"Fixture music","visibility":"public",
        "models":[{"id":MODEL,"kind":"music","endpoints":["audio/music/generations"]}],
        "scheduler":{"protocol_version":1,"app_id":APP,"executor_base_url":ORIGIN,"upstream_url":UPSTREAM,
            "binding_endpoint":"/api/v1/scheduler/binding","execution_settings":settings(threads),
            "sync_models":[{"id":MODEL,"task_type":"model.infer"}]}}),
    )
}

async fn bind(
    State(fixture): State<Peer>,
    headers: HeaderMap,
    Json(binding): Json<Value>,
) -> Reply {
    if !authorization(&headers) {
        return reply(403, json!({}));
    }
    let expected = settings(fixture.state.lock().unwrap().threads);
    let Some(models) = binding["models"].as_object() else {
        return reply(422, json!({}));
    };
    if binding["execution_settings"] != expected || !binding["model_limits"][MODEL].is_object() {
        return reply(422, json!({}));
    }
    let (status, executors) = send(
        &fixture.client,
        &format!("{CONTROLLER}/api/v1/executors"),
        None,
        binding["token"].as_str(),
    )
    .await;
    let data = &executors["data"];
    let rows = data["executors"].as_array().or_else(|| data.as_array());
    if status != 200
        || models
            .values()
            .any(|id| !rows.is_some_and(|rows| rows.iter().any(|row| row["id"] == *id)))
    {
        return reply(422, json!({}));
    }
    let mut state = fixture.state.lock().unwrap();
    if state.binding.as_ref().is_some_and(|previous| {
        previous["binding_revision"].as_u64().unwrap_or(0)
            > binding["binding_revision"].as_u64().unwrap_or(0)
    }) {
        return reply(409, json!({}));
    }
    state.binding = Some(binding);
    reply(200, json!({"configured":true}))
}

async fn infer(State(fixture): State<Peer>, headers: HeaderMap, Json(input): Json<Value>) -> Reply {
    let body_model = input["model"].as_str().unwrap_or_default();
    let binding = {
        let state = fixture.state.lock().unwrap();
        state
            .binding
            .as_ref()
            .filter(|binding| {
                binding["execution_settings"] == settings(state.threads)
                    && binding["models"].get(body_model).is_some()
            })
            .cloned()
    };
    let Some(binding) = binding else {
        return reply(503, json!({"error":"no measured binding"}));
    };
    if input["duration"].as_u64().unwrap_or(0)
        > binding["model_limits"][body_model]["duration_seconds"]
            .as_u64()
            .unwrap_or(0)
    {
        return reply(422, json!({"error":"input outside measured range"}));
    }
    let token = binding["token"].as_str();
    let base = format!("{CONTROLLER}/api/v1/permits");
    if let Some(permit) = headers
        .get("x-vscheduler-permit-id")
        .and_then(|value| value.to_str().ok())
    {
        let proof = headers
            .get("x-vscheduler-execution-token")
            .and_then(|value| value.to_str().ok());
        let (status,_) = send(&fixture.client,&format!("{base}/{permit}/verify"),Some(json!({
            "executor_id":binding["gateway_executors"][body_model],"upstream_url":UPSTREAM,
            "model_id":body_model,"execution_token":proof,"execution_id":Uuid::new_v4(),"claim":true
        })),token).await;
        if status != 200 {
            return reply(403, json!({}));
        }
        fixture.state.lock().unwrap().claims += 1;
    } else {
        let (status, response) = send(
            &fixture.client,
            &base,
            Some(json!({"executor_id":binding["models"][body_model],
            "upstream_url":UPSTREAM,"model_id":body_model})),
            token,
        )
        .await;
        if status != 200 {
            return reply(status, json!({}));
        }
        let permit = response["data"]["permit_id"].as_str().unwrap();
        let (status, _) = send(
            &fixture.client,
            &format!("{base}/{permit}/release"),
            Some(json!({"stopped":true,"evidence":"fixture_computation_stopped"})),
            token,
        )
        .await;
        if status != 200 {
            return reply(status, json!({}));
        }
    }
    reply(200, json!({"audio":"fixture-only","model":body_model}))
}

#[tokio::test]
#[ignore = "private helper executed by the application acceptance test"]
async fn music_binding_fixture() {
    assert_eq!(env::var("SCHEDULER_MUSIC_FIXTURE").as_deref(), Ok("1"));
    let app = Router::new()
        .route("/health",get(|| async { Json(json!({"ok":true})) }))
        .route("/v1000/oauth2/userinfo",get(|headers: HeaderMap| async move {
            reply(if authorization(&headers) {200} else {401},json!({"sub":"com.ictrek.v-scheduler","enable":1}))
        }))
        .route("/v1000/app/detail",get(|Query(query): Query<HashMap<String,String>>| async move {
            if query.get("app_id").is_some_and(|id| id == APP) {
                Json(json!({"code":0,"data":{"state":"installed","configs_current":{"VOS_APP_PROFILES":"amd"}}}))
            } else { Json(json!({"code":10067})) }
        }))
        .route("/stats",get(|State(fixture): State<Peer>| async move {
            let state=fixture.state.lock().unwrap();
            Json(json!({"configured":state.binding.is_some(),"revision":state.binding.as_ref().map(|binding|&binding["binding_revision"]),
                "claims":state.claims}))
        }))
        .route("/settings",post(|State(fixture): State<Peer>, Json(body): Json<Value>| async move {
            fixture.state.lock().unwrap().threads=body["threads"].as_u64().unwrap();
            Json(json!({}))
        }))
        .route("/api/v1/discovery",get(discover))
        .route("/api/v1/scheduler/binding",post(bind))
        .route(MUSIC,post(infer))
        .route("/direct",post(infer))
        .with_state(Arc::new(Fixture {
            client: Client::builder().no_proxy().timeout(Duration::from_secs(6)).build().unwrap(),
            state:Mutex::new(StateData {threads:1,..Default::default()}),
        }));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:7080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

fn state(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

async fn until(label: &str, mut predicate: impl AsyncFnMut() -> bool) {
    timeout(Duration::from_secs(45), async {
        while !predicate().await {
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

async fn count(db: &PgPool, query: &str) -> i64 {
    sqlx::query_scalar(query).fetch_one(db).await.unwrap()
}

#[tokio::test]
#[ignore = "requires Docker with a preloaded PostgreSQL and Scheduler runtime image"]
async fn synchronous_application_binding_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let mut lab = Lab::create("music-binding");
    let (database, password) = lab.postgres().await;
    let db = PgPool::connect(&format!(
        "postgres://postgres:{password}@{}:5432/test",
        lab.ip(&database)
    ))
    .await
    .unwrap();
    let peer = lab.start(
        "peer",
        &[
            "--network-alias",
            "v-music-backend",
            "--env",
            "SCHEDULER_MUSIC_FIXTURE=1",
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--exact",
            "music_binding_fixture",
            "--ignored",
        ],
    );
    let peer = format!("http://{}:7080", lab.ip(&peer));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(9))
        .build()
        .unwrap();
    wait_status(&client, &format!("{peer}/health"), None, 200).await;
    let admin = fixture_secret();
    let worker = fixture_secret();
    let config=lab.private_file("config/controller.json",json!({
        "principals":[{"token":admin,"role":"admin","app_id":"test"},
            {"token":worker,"role":"worker","node_id":"local","app_id":"test-worker"}],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],"executors":[],
        "local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]}
    }).to_string());
    lab.private_file(
        "config/local-agent.json",
        json!({"controller":format!("{CONTROLLER}/api/v1"),"node_id":"local",
        "token":worker,"journal":"/config/journal.json","executors":[]})
        .to_string(),
    );
    let mut approvals = json!({"protocol_version":1,"credential_epoch":1,"approvals":[{
        "app_id":APP,"architecture":env::consts::ARCH,"profile":"amd","hardware":[],
        "execution_settings":settings(2),"model_id":MODEL,"task_type":"model.infer",
        "resources":{"cpu_millicores":1000,"memory_mib":512},
        "evidence":{"id":"isolated-protocol-fixture-only","peak_memory_mib":256,"confirmed_stopped":true},
        "max_input_bytes":8192,"model_limits":{"duration_seconds":10,"prompt_characters":100,"negative_prompt_characters":100},
        "limits":{"duration":10}
    }]});
    let approval_path = lab.private_file("config/app-approvals.json", approvals.to_string());
    let context = lab.private_file("context/access-token", CONTEXT);
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let env_file=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nVOS_APP_VERSION=isolated-music\nSCHEDULER_VOS_URL={ORIGIN}\nV_ROUTER_AUTH_DISABLED=true\nV_ROUTER_SCHEDULER_REQUIRED=true\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_ROUTER_DISCOVERY_INTERVAL=1s\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_V_MUSIC_URLS={ORIGIN}\nV_ROUTER_MODEL_HUB_URL=\nV_SCHEDULER_OLLAMA_QA_URL=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"
    ));
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let controller = lab.start(
        "controller",
        &[
            "--user",
            &user,
            "--network-alias",
            "v-scheduler",
            "--env-file",
            env_file.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config"),
            "-v",
            &mount(context.parent().unwrap(), "/var/lib/vos-context:ro"),
            "-v",
            &mount(&data, "/data"),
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
    let api = format!("http://{ip}:38120");
    let gateway = format!("http://{ip}:8080");
    wait_status(&client, &format!("{api}/health"), None, 200).await;
    let heartbeat = tokio::spawn({
        let client = client.clone();
        let api = api.clone();
        async move {
            loop {
                let _=client.post(format!("{api}/api/v1/workers/local/heartbeat")).bearer_auth(&worker)
                    .json(&json!({"session_id":"test","report":{"observed_at":Utc::now(),"cpu_logical_count":4,"cpu_used_percent":0,
                        "memory_total_mib":16384,"memory_available_mib":12288,"gpus":[]}})).send().await;
                sleep(Duration::from_secs(1)).await;
            }
        }
    });
    let stats = async || send(&client, &format!("{peer}/stats"), None, None).await.1;
    let direct = async |model, duration| {
        send(
            &client,
            &format!("{peer}/direct"),
            Some(json!({
                "model":model,"prompt":"fixture","duration":duration
            })),
            None,
        )
        .await
        .0
    };
    let infer = async |duration| {
        send(
            &client,
            &format!("{gateway}{MUSIC}"),
            Some(json!({
                "model":GATEWAY_MODEL,"prompt":"fixture","duration":duration
            })),
            None,
        )
        .await
        .0
    };
    let mode = async |threads| {
        send(
            &client,
            &format!("{peer}/settings"),
            Some(settings(threads)),
            None,
        )
        .await
    };
    sleep(Duration::from_secs(6)).await;
    assert_eq!(stats().await["configured"], false);
    assert_eq!(
        count(&db, "SELECT count(*) FROM vrs_executor_settings").await,
        0
    );
    approvals["approvals"][0]["execution_settings"] = settings(1);
    fs::write(&approval_path, approvals.to_string()).unwrap();
    until("calibrated binding not delivered", async || {
        stats().await["configured"] == true
    })
    .await;
    let binding = lab.root.join("config/app-bindings/v-music.json");
    assert_eq!(
        fs::metadata(&binding).unwrap().permissions().mode() & 0o077,
        0
    );
    let old = state(&binding);
    until("gateway music model not discovered", async || {
        let (_, data) = send(&client, &format!("{gateway}/v1/models"), None, None).await;
        data["data"]
            .as_array()
            .is_some_and(|models| models.iter().any(|model| model["id"] == GATEWAY_MODEL))
    })
    .await;
    let permits = || count(&db, "SELECT count(*) FROM vrs_permits");
    let before = permits().await;
    assert_eq!(infer(10).await, 200);
    until("gateway permit did not release", async || {
        count(
            &db,
            "SELECT count(*) FROM vrs_permits WHERE state<>'released'",
        )
        .await
            == 0
    })
    .await;
    assert_eq!(permits().await, before + 1);
    assert_eq!(stats().await["claims"], 1);
    assert_eq!(direct(MODEL, 10).await, 200);
    assert_eq!(permits().await, before + 2);
    assert_eq!(direct("unknown", 1).await, 503);
    assert_eq!(direct(MODEL, 11).await, 422);
    assert_eq!(infer(11).await, 422);

    let original = &old["binding"];
    let token = original["token"].as_str().unwrap();
    let (status, held) = send(
        &client,
        &format!("{api}/api/v1/permits"),
        Some(json!({
            "executor_id":original["models"][MODEL],"upstream_url":UPSTREAM,"model_id":MODEL
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, 200);
    approvals["credential_epoch"] = json!(2);
    fs::write(&approval_path, approvals.to_string()).unwrap();
    sleep(Duration::from_secs(11)).await;
    assert_eq!(stats().await["revision"], original["binding_revision"]);
    let permit = held["data"]["permit_id"].as_str().unwrap();
    assert_eq!(send(&client,&format!("{api}/api/v1/permits/{permit}/release"),
        Some(json!({"stopped":true,"evidence":"fixture_admission_held_without_starting_execution"})),Some(token)).await.0,200);
    until("credential rotation not delivered", async || {
        stats().await["revision"].as_u64().unwrap_or(0)
            > original["binding_revision"].as_u64().unwrap()
    })
    .await;
    assert!(matches!(
        send(
            &client,
            &format!("{api}/api/v1/executors"),
            None,
            Some(token)
        )
        .await
        .0,
        401 | 403
    ));
    let fresh = state(&binding);
    assert!(fresh["binding"]["token"] != original["token"]);
    docker(&["restart", &controller]);
    wait_status(&client, &format!("{api}/health"), None, 200).await;
    until("restart lost scoped identity", async || {
        direct(MODEL, 1).await == 200
    })
    .await;
    assert_eq!(
        state(&binding)["binding"]["binding_revision"],
        fresh["binding"]["binding_revision"]
    );

    let retired = async || {
        count(
            &db,
            "SELECT count(*) FROM vrs_executor_settings WHERE state='enabled'",
        )
        .await
            == 0
    };
    mode(2).await;
    until("runtime drift retained grants", retired).await;
    assert_eq!(direct(MODEL, 1).await, 503);
    assert_eq!(infer(1).await, 503);
    mode(1).await;
    until("temporary retirement did not recover", async || {
        direct(MODEL, 1).await == 200
    })
    .await;
    let (_, management) = send(
        &client,
        &format!("{api}/api/v1/management"),
        None,
        Some(&admin),
    )
    .await;
    let id = fresh["binding"]["models"][MODEL].as_str().unwrap();
    let executor = management["data"]["executors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap();
    assert_eq!(
        send(
            &client,
            &format!("{api}/api/v1/executors/{id}"),
            Some(json!({
                "version":executor["version"],"enabled":false,"definition":executor["definition"]
            })),
            Some(&admin)
        )
        .await
        .0,
        200
    );
    mode(2).await;
    until("drift did not retire remaining gateway executor", retired).await;
    mode(1).await;
    sleep(Duration::from_secs(11)).await;
    let state: String = sqlx::query_scalar("SELECT state FROM vrs_executor_settings WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(state, "disabled");
    let before = permits().await;
    assert_eq!(direct(MODEL, 1).await, 403);
    assert_eq!(permits().await, before);
    heartbeat.abort();
    println!("APPLICATION_BINDING_PROTOCOL_ACCEPTANCE_PASSED");
}
