//! Runs the real scheduler and gateway against isolated Ollama protocol peers.
#![cfg(target_os = "linux")]

mod support;

use axum::{
    Json, Router,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::BTreeSet,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};
use support::{Lab, docker, fixture_secret, mount, wait_status};
use tokio::time::{sleep, timeout};

const CHAT: &str = "v-scheduler/ollama-qa/chat:latest";
const EMBEDDING: &str = "v-scheduler/ollama-embedding/embed:latest";
const RERANK: &str = "v-scheduler/ollama-rerank/rank:latest";
const OWNER: &str = "com.ictrek.v-scheduler.ollama";

#[derive(Default)]
struct Fixture {
    active: AtomicUsize,
    peak: AtomicUsize,
    stop_calls: AtomicUsize,
    valid_proof: AtomicBool,
}

async fn infer(
    State(fixture): State<Arc<Fixture>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if headers.get("x-vscheduler-permit-id").is_none() || body["keep_alive"] != 0 {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"permit or nonresident policy missing"})),
        )
            .into_response();
    }
    let active = fixture.active.fetch_add(1, Relaxed) + 1;
    fixture.peak.fetch_max(active, Relaxed);
    if body["messages"][0]["content"] == "hold" {
        sleep(Duration::from_millis(1800)).await;
    }
    fixture.active.fetch_sub(1, Relaxed);
    match uri.path() {
        "/v1/embeddings" => Json(json!({"data":[{"index":0,"embedding":[1,2,3]}]})).into_response(),
        "/v1/rerank" => {
            Json(json!({"results":[{"index":0,"relevance_score":0.9}]})).into_response()
        }
        _ if body["stream"] == true => (
            [("content-type", "text/event-stream")],
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: [DONE]\n\n",
        )
            .into_response(),
        _ => Json(json!({"choices":[{"message":{"role":"assistant","content":"Hello"}}]}))
            .into_response(),
    }
}

#[tokio::test]
#[ignore = "containerized protocol peer"]
async fn builtin_ollama_fixture() {
    assert_eq!(env::var("SCHEDULER_OLLAMA_FIXTURE").as_deref(), Ok("1"));
    let fixture = Arc::new(Fixture {
        valid_proof: AtomicBool::new(true),
        ..Default::default()
    });
    let app = Router::new()
        .route("/api/tags", get(|| async { Json(json!({"models":[
            {"name":"chat:latest","size":1048576},{"name":"embed:latest","size":1048576},{"name":"rank:latest","size":1048576}
        ]})) }))
        .route("/api/ps", get(|| async { Json(json!({"models":[]})) }))
        .route("/api/show", post(|Json(body): Json<Value>| async move {
            let capabilities = match body["model"].as_str().unwrap_or_default().split(':').next() {
                Some("embed") => vec!["embedding"],
                Some("rank") => vec!["completion","rerank"],
                _ => vec!["completion"],
            };
            Json(json!({"capabilities":capabilities}))
        }))
        .route("/v1/models", get(|| async { Json(json!({"data":[{"id":"chat:latest"},{"id":"embed:latest"},{"id":"rank:latest"}]})) }))
        .route("/stats", get(|State(fixture): State<Arc<Fixture>>| async move { Json(json!({
            "active":fixture.active.load(Relaxed),"peak":fixture.peak.load(Relaxed),
            "stops":fixture.stop_calls.load(Relaxed)
        })) }))
        .route("/proof-mode", post(|State(fixture): State<Arc<Fixture>>, Json(body): Json<Value>| async move {
            fixture.valid_proof.store(body["valid"] == true, Relaxed);
            Json(json!({}))
        }))
        .route("/api/scheduler/confirm-stopped", post(|State(fixture): State<Arc<Fixture>>, Json(body): Json<Value>| async move {
            fixture.stop_calls.fetch_add(1, Relaxed);
            Json(json!({"protocol_version":1,"model":body["model"],
                "nonce":if fixture.valid_proof.load(Relaxed) { body["nonce"].clone() } else { json!("stale") },
                "stopped":true,"native_exit_barrier":true}))
        }))
        .route("/v1/chat/completions", post(infer))
        .route("/v1/embeddings", post(infer))
        .route("/v1/rerank", post(infer))
        .with_state(fixture);
    let native = tokio::net::TcpListener::bind("0.0.0.0:11434")
        .await
        .unwrap();
    let gateway = tokio::net::TcpListener::bind("0.0.0.0:11535")
        .await
        .unwrap();
    let native_router = app.clone();
    tokio::try_join!(async { axum::serve(native, native_router).await }, async {
        axum::serve(gateway, app).await
    })
    .unwrap();
}

async fn wait_until<T>(description: &str, mut condition: impl AsyncFnMut() -> Option<T>) -> T {
    timeout(Duration::from_secs(45), async {
        loop {
            if let Some(value) = condition().await {
                return value;
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{description}"))
}

async fn value(response: reqwest::Response, expected: u16) -> Value {
    assert_eq!(response.status().as_u16(), expected);
    response.json().await.unwrap()
}

fn bindings(directory: &std::path::Path) -> Vec<Value> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|value| value == "json")
        })
        .map(|entry| {
            assert_eq!(entry.metadata().unwrap().permissions().mode() & 0o077, 0);
            serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap()
        })
        .collect()
}

#[tokio::test]
#[ignore = "requires Docker and local PostgreSQL and Scheduler runtime images"]
async fn builtin_ollama_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let mut lab = Lab::create("builtin-ollama");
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
            "v-scheduler-ollama-qa",
            "--network-alias",
            "v-scheduler-ollama-embedding",
            "--network-alias",
            "v-scheduler-ollama-rerank",
            "--env",
            "SCHEDULER_OLLAMA_FIXTURE=1",
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--exact",
            "builtin_ollama_fixture",
            "--ignored",
        ],
    );
    let peer = format!("http://{}:11535", lab.ip(&peer));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(14))
        .build()
        .unwrap();
    wait_status(&client, &format!("{peer}/stats"), None, 200).await;
    let worker = fixture_secret();
    let config = lab.private_file("config/controller.json",json!({
        "principals":[{"token":fixture_secret(),"role":"admin","app_id":"test"},
            {"token":worker,"role":"worker","app_id":"test-worker","node_id":"local"}],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],
        "executors":[],"local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]},
    }).to_string());
    lab.private_file("data/residency.json", r#"{"idle_seconds":0}"#);
    let settings = lab.private_file("controller.env", format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nVOS_APP_VERSION=ollama-fixture\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_AUTH_DISABLED=true\nV_ROUTER_SCHEDULER_REQUIRED=true\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_ROUTER_DISCOVERY_INTERVAL=1s\nV_ROUTER_MODEL_HUB_URL=\n"
    ));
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
            settings.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config"),
            "-v",
            &mount(&lab.root.join("data"), "/data"),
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
    let controller_ip = lab.ip(&controller);
    let api = format!("http://{controller_ip}:38120");
    let gateway = format!("http://{controller_ip}:8080/v1");
    wait_status(&client, &format!("{api}/health"), None, 200).await;
    let heartbeat = tokio::spawn({
        let client = client.clone();
        let api = api.clone();
        async move {
            loop {
                let _ = client
                    .post(format!("{api}/api/v1/workers/local/heartbeat"))
                    .bearer_auth(&worker)
                    .json(
                        &json!({"session_id":"test","report":{"observed_at":Utc::now().to_rfc3339(),
                        "cpu_logical_count":4,"cpu_used_percent":0,"memory_total_mib":16384,
                        "memory_available_mib":12288,"gpus":[]}}),
                    )
                    .send()
                    .await;
                sleep(Duration::from_secs(1)).await;
            }
        }
    });
    let directory = lab.root.join("data/ollama-bindings");
    let registered = wait_until("automatic Ollama bindings were not written", async || {
        let rows = bindings(&directory);
        (rows.len() == 9).then_some(rows)
    })
    .await;
    for binding in &registered {
        assert_eq!(binding["models"].as_object().unwrap().len(), 1);
        assert!(
            binding["token"]
                .as_str()
                .is_some_and(|token| token.len() >= 32)
        );
    }
    let identities = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM vrs_service_identities").fetch_one(&db)
    };
    let count = identities().await.unwrap();
    sleep(Duration::from_secs(6)).await;
    assert_eq!(identities().await.unwrap(), count);
    let models = wait_until(
        "gateway did not discover the Ollama model roles",
        async || {
            let response = client
                .get(format!("{gateway}/models"))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            let body: Value = response.json().await.ok()?;
            let models: BTreeSet<_> = body["data"]
                .as_array()?
                .iter()
                .filter_map(|model| model["id"].as_str())
                .filter(|id| id.starts_with("v-scheduler/ollama-"))
                .map(str::to_owned)
                .collect();
            (models.len() == 3).then_some(models)
        },
    )
    .await;
    assert_eq!(models, [CHAT, EMBEDDING, RERANK].map(str::to_owned).into());
    let idle = async || {
        wait_until("inference retained an unreleased permit", async || {
            let active: i64 =
                sqlx::query_scalar("SELECT count(*) FROM vrs_permits WHERE state<>'released'")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            (active == 0).then_some(())
        })
        .await;
    };
    let chat = |text: &str, stream| {
        client.post(format!("{gateway}/chat/completions")).header("X-VScheduler-Queue-Wait-Seconds","0").json(&json!({
        "model":CHAT,"messages":[{"role":"user","content":text}],"stream":stream,"max_tokens":32,
    }))
    };
    let response = value(chat("hello", false).send().await.unwrap(), 200).await;
    assert_eq!(response["choices"][0]["message"]["content"], "Hello");
    idle().await;
    let response = chat("hello", true)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(response.contains("Hello") && response.contains("data: [DONE]"));
    idle().await;
    for (path, body) in [
        ("embeddings", json!({"model":EMBEDDING,"input":"hello"})),
        (
            "rerank",
            json!({"model":RERANK,"query":"hello","documents":["hello"]}),
        ),
    ] {
        assert_eq!(
            client
                .post(format!("{gateway}/{path}"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        idle().await;
    }
    let stats = async || {
        client
            .get(format!("{peer}/stats"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let first = tokio::spawn(chat("hold", false).send());
    wait_until(
        "first compute never reached the Ollama fixture",
        async || (stats().await["active"] == 1).then_some(()),
    )
    .await;
    assert_eq!(chat("hold", false).send().await.unwrap().status(), 429);
    assert_eq!(first.await.unwrap().unwrap().status(), 200);
    idle().await;
    assert_eq!(stats().await["peak"], 1);
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM vrs_permits WHERE state<>'released'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(remaining, 0);

    let binding = registered
        .iter()
        .find(|binding| binding["models"].get(CHAT).is_some())
        .unwrap();
    let token = binding["token"].as_str().unwrap();
    let policy = &binding["models"][CHAT];
    let permit = value(
        client
            .post(format!("{api}/api/v1/permits"))
            .bearer_auth(token)
            .header("Idempotency-Key", fixture_secret())
            .json(&json!({"executor_id":policy["executor_id"],
            "upstream_url":policy["upstream_url"],"model_id":"chat:latest"}))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    let permit = permit["data"]["permit_id"].as_str().unwrap();
    let state = async || {
        sqlx::query_scalar::<_, String>("SELECT state FROM vrs_permits WHERE id=$1")
            .bind(permit)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let stops = stats().await["stops"].clone();
    sleep(Duration::from_secs(6)).await;
    assert_eq!(stats().await["stops"], stops);
    value(
        client
            .post(format!("{peer}/proof-mode"))
            .json(&json!({"valid":false}))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    value(
        client
            .post(format!("{api}/api/v1/permits/{permit}/release"))
            .bearer_auth(token)
            .json(&json!({"stopped":false,"evidence":"fixture_interrupted_transport"}))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    wait_until("controller did not request native proof", async || {
        (stats().await["stops"] != stops).then_some(())
    })
    .await;
    assert_eq!(state().await, "suspect");
    assert_eq!(chat("hello", false).send().await.unwrap().status(), 429);
    let owner = async |owner| {
        sqlx::query("UPDATE vrs_permits SET app=$1 WHERE id=$2")
            .bind(owner)
            .bind(permit)
            .execute(&db)
            .await
            .unwrap();
    };
    owner("fixture-external").await;
    value(
        client
            .post(format!("{peer}/proof-mode"))
            .json(&json!({"valid":true}))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    sleep(Duration::from_secs(6)).await;
    assert_eq!(state().await, "suspect");
    owner(OWNER).await;
    wait_until("native stop proof did not release the permit", async || {
        let state: String =
            sqlx::query_scalar("SELECT state||':'||evidence FROM vrs_permits WHERE id=$1")
                .bind(permit)
                .fetch_one(&db)
                .await
                .unwrap();
        (state == "released:builtin_ollama_native_stop_confirmed").then_some(())
    })
    .await;
    assert_eq!(chat("hello", false).send().await.unwrap().status(), 200);
    idle().await;
    docker(&["restart", &controller]);
    wait_status(&client, &format!("{api}/health"), None, 200).await;
    wait_until(
        "Ollama inference did not recover after restart",
        async || (chat("hello", false).send().await.ok()?.status() == 200).then_some(()),
    )
    .await;
    assert_eq!(identities().await.unwrap(), count);
    heartbeat.abort();
    println!("BUILTIN_OLLAMA_ACCEPTANCE_PASSED");
}
