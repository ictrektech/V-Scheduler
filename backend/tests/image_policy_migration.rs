//! Isolated acceptance of asynchronous application binding policy migration.
#![cfg(target_os = "linux")]

mod support;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use chrono::Utc;
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Lab, fixture_secret, mount, wait_status};
use tokio::time::{sleep, timeout};

const APP: &str = "com.ictrek.image-studio";
const MODEL: &str = "fixture-image";
const ORIGIN: &str = "http://image-studio-backend:5000";
const CONTEXT: &str = "fixture-context";
const LEGACY_CONTROLLER: &str = "http://v-router:8080/scheduler/api/v1";

struct Fixture {
    restart: bool,
    threads: u64,
    bound: bool,
}

fn settings(threads: u64) -> Value {
    json!({"provider":"fixture","threads":threads})
}

#[tokio::test]
#[ignore = "private helper executed by the image policy migration test"]
async fn image_policy_fixture() {
    assert_eq!(
        env::var("SCHEDULER_IMAGE_POLICY_FIXTURE").as_deref(),
        Ok("1")
    );
    let app = Router::new()
        .route("/health",get(|| async { StatusCode::OK }))
        .route("/v1000/oauth2/userinfo",get(|| async {
            Json(json!({"sub":"com.ictrek.v-scheduler","enable":1}))
        }))
        .route("/v1000/app/detail",get(|| async {
            Json(json!({"code":0,"data":{"state":"installed","configs_current":{"VOS_APP_PROFILES":"amd-cuda"}}}))
        }))
        .route("/api/v1/v-router/registration",get(|State(state): State<Arc<Mutex<Fixture>>>| async move {
            let state = state.lock().unwrap();
            let mut scheduler = json!({"protocol_version":1,"app_id":APP,"executor_base_url":ORIGIN,
                "upstream_url":ORIGIN,"binding_endpoint":"/api/v1/scheduler/binding",
                "execution_settings":settings(state.threads),"async_models":[{"id":MODEL,"task_type":"image.generate"}]});
            if state.restart {
                scheduler["preemption_modes"] = json!(["restart"]);
            }
            Json(json!({"scheduler":scheduler}))
        }))
        .route("/api/v1/scheduler/binding",post(|State(state): State<Arc<Mutex<Fixture>>>, Json(binding): Json<Value>| async move {
            if binding["url"] != LEGACY_CONTROLLER {
                return StatusCode::UNPROCESSABLE_ENTITY;
            }
            state.lock().unwrap().bound = true;
            StatusCode::OK
        }))
        .route("/mode",post(|State(state): State<Arc<Mutex<Fixture>>>, Json(body): Json<Value>| async move {
            let mut state = state.lock().unwrap();
            state.restart = body["restart"] == true;
            state.threads = body["threads"].as_u64().unwrap();
            StatusCode::OK
        }))
        .route("/stats",get(|State(state): State<Arc<Mutex<Fixture>>>| async move {
            Json(json!({"configured":state.lock().unwrap().bound}))
        }))
        .with_state(Arc::new(Mutex::new(Fixture { restart:false, threads:1, bound:false })));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:5000").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn request(
    client: &Client,
    url: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (u16, Value) {
    let mut request = if let Some(body) = body {
        client
            .post(url)
            .json(&body)
            .header("Idempotency-Key", uuid::Uuid::new_v4().simple().to_string())
    } else {
        client.get(url)
    };
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    (
        response.status().as_u16(),
        response.json().await.unwrap_or(Value::Null),
    )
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

fn binding(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

async fn executor_state(db: &PgPool, id: &str) -> String {
    sqlx::query_scalar("SELECT state FROM vrs_executor_settings WHERE id = $1")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires Docker with a preloaded PostgreSQL and Scheduler runtime image"]
async fn image_restart_policy_migration_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let mut lab = Lab::create("image-policy");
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
            "image-studio-backend",
            "--env",
            "SCHEDULER_IMAGE_POLICY_FIXTURE=1",
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--exact",
            "image_policy_fixture",
            "--ignored",
        ],
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(9))
        .build()
        .unwrap();
    let peer = format!("http://{}:5000", lab.ip(&peer));
    wait_status(&client, &format!("{peer}/health"), None, 200).await;
    let admin = fixture_secret();
    let worker = fixture_secret();
    let config = lab.private_file("config/controller.json", json!({
        "principals":[{"token":admin,"role":"admin","app_id":"test"},
            {"token":worker,"role":"worker","node_id":"local","app_id":"test-worker"}],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],"executors":[],
        "local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]}
    }).to_string());
    lab.private_file(
        "config/local-agent.json",
        json!({
            "controller":"http://v-scheduler:38120/api/v1","node_id":"local","token":worker,
            "journal":"/config/journal.json","executors":[],
        })
        .to_string(),
    );
    lab.private_file("config/app-approvals.json",json!({"protocol_version":1,"credential_epoch":1,
        "approvals":[{"app_id":APP,"architecture":env::consts::ARCH,"profile":"amd-cuda","hardware":[],
            "execution_settings":settings(1),"model_id":MODEL,"task_type":"image.generate",
            "resources":{"cpu_millicores":1000,"memory_mib":512},
            "evidence":{"id":"isolated-protocol-fixture","peak_memory_mib":256,"confirmed_stopped":true},
            "max_input_bytes":8192,"model_limits":{"width":512},"model_parameters":{"backend":"fixture"}}]
    }).to_string());
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let context = lab.private_file("context/access-token", CONTEXT);
    let env_file=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nVOS_APP_VERSION=isolated-image-policy\nSCHEDULER_VOS_URL={ORIGIN}\nSCHEDULER_GATEWAY_DATA=/data\n"
    ));
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let ctl = lab.start(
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
            &mount(&data, "/data"),
            "-v",
            &mount(context.parent().unwrap(), "/var/lib/vos-context:ro"),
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
    let origin = format!("http://{}:38120", lab.ip(&ctl));
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    let api = format!("{origin}/api/v1");
    let heartbeat = tokio::spawn({
        let client = client.clone();
        let api = api.clone();
        async move {
            loop {
                let _=client.post(format!("{api}/workers/local/heartbeat")).bearer_auth(&worker)
                    .json(&json!({"session_id":"test","report":{"observed_at":Utc::now(),"cpu_logical_count":4,
                        "cpu_used_percent":0,"memory_total_mib":16384,"memory_available_mib":12288,"gpus":[]}}))
                    .send().await;
                sleep(Duration::from_secs(1)).await;
            }
        }
    });
    until("legacy executor did not bind", async || {
        request(&client, &format!("{peer}/stats"), None, None)
            .await
            .1["configured"]
            == true
    })
    .await;
    let path = lab.root.join("config/app-bindings/image-studio.json");
    let old = binding(&path);
    let old_id = old["binding"]["models"][MODEL].as_str().unwrap();
    assert_eq!(old["executors"][0]["retry_mode"], "none");
    let (status, task) = request(
        &client,
        &format!("{api}/tasks"),
        Some(json!({
            "protocol_version":1,"app_task_id":"queued-legacy",
            "executor":{"id":old_id,"contract_version":"1","task_type":"image.generate"},
            "parameters":{},"inputs":[],
        })),
        old["binding"]["token"].as_str(),
    )
    .await;
    assert_eq!(status, 202);
    let task = task["data"]["task_id"].as_str().unwrap();
    let mode = async |restart, threads| {
        assert_eq!(
            request(
                &client,
                &format!("{peer}/mode"),
                Some(json!({"restart":restart,"threads":threads})),
                None
            )
            .await
            .0,
            200
        );
    };
    mode(true, 1).await;
    sleep(Duration::from_secs(11)).await;
    assert_eq!(binding(&path)["binding"]["models"][MODEL], old_id);
    assert_eq!(executor_state(&db, old_id).await, "enabled");
    mode(false, 1).await;
    assert_eq!(
        request(
            &client,
            &format!("{api}/tasks/{task}/cancel"),
            Some(json!({})),
            Some(&admin)
        )
        .await
        .0,
        200
    );
    let enable_old = async |enabled| {
        let (status, management) =
            request(&client, &format!("{api}/management"), None, Some(&admin)).await;
        assert_eq!(status, 200);
        let executor = management["data"]["executors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == old_id)
            .unwrap();
        assert_eq!(request(&client,&format!("{api}/executors/{old_id}"),Some(json!({
            "version":executor["version"],"enabled":enabled,"definition":executor["definition"],
        })),Some(&admin)).await.0,200);
    };
    enable_old(false).await;
    mode(false, 2).await;
    until(
        "incompatible configuration did not withdraw the binding",
        async || binding(&path)["binding"]["models"] == json!({}),
    )
    .await;
    mode(true, 1).await;
    sleep(Duration::from_secs(12)).await;
    let enabled: i64 =
        sqlx::query_scalar("SELECT count(*) FROM vrs_executor_settings WHERE state='enabled'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(enabled, 0, "upgraded policy bypassed administrator disable");
    enable_old(true).await;
    until(
        "restored policy did not deliver a new executor identity",
        async || {
            binding(&path)["binding"]["models"][MODEL]
                .as_str()
                .is_some_and(|id| id != old_id)
        },
    )
    .await;
    let new = binding(&path);
    let executor = new["executors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == new["binding"]["models"][MODEL])
        .unwrap();
    assert_eq!(executor["retry_mode"], "idempotent");
    assert_eq!(executor["max_attempts"], 3);
    assert_eq!(executor["resources"], old["executors"][0]["resources"]);
    assert!(
        new["binding"]["token"] == old["binding"]["token"],
        "credential changed during policy update"
    );
    assert!(
        new["binding"]["binding_revision"].as_u64() > old["binding"]["binding_revision"].as_u64()
    );
    assert_eq!(executor_state(&db, old_id).await, "disabled");
    heartbeat.abort();
    println!("IMAGE_RESTART_POLICY_MIGRATION_ACCEPTANCE_PASSED");
}
