//! V-Sub broker acceptance with the real Scheduler and an isolated Rust peer.
use axum::{
    Json, Router,
    extract::{Path as RoutePath, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Lab, docker, fixture_secret, mount, wait_status};
use uuid::Uuid;

mod support;

const APP: &str = "com.ictrek.v-sub";
const ALICE: &str = "user-123";
const BOB: &str = "user-456";
const NATIVE_MODEL: &str = "builtin/tiny-fixture";
const CONTEXT_TOKEN: &str = "fixture-context";
const MODEL_TOKEN: &str = "fixture-inference-token";
const CONTROLLER: &str = "http://v-scheduler:38120";

type Reply = (StatusCode, Json<Value>);
type BrokerState = Arc<Broker>;

struct Broker {
    client: Client,
    namespace: String,
    model: String,
    origin: String,
    live: Mutex<Live>,
}

struct Live {
    binding: Option<Value>,
    generation: String,
    claims: u64,
}

fn reply(status: u16, value: Value) -> Reply {
    (StatusCode::from_u16(status).unwrap(), Json(value))
}

fn authorization(headers: &HeaderMap, key: &str) -> bool {
    headers
        .get("authorization")
        .is_some_and(|value| value == format!("Bearer {key}").as_str())
}

async fn fixture_user(headers: HeaderMap) -> Reply {
    if authorization(&headers, CONTEXT_TOKEN) {
        reply(200, json!({"sub":"com.ictrek.v-scheduler","enable":1}))
    } else if authorization(&headers, "alice-token") {
        reply(200, json!({"sub":ALICE,"preferred_username":"alice"}))
    } else if authorization(&headers, "bob-token") {
        reply(200, json!({"sub":BOB,"preferred_username":"bob"}))
    } else {
        reply(401, json!({}))
    }
}

async fn fixture_installation(Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    Json(if query.get("app_id").is_some_and(|id| id == APP) {
        json!({"code":0,"data":{"state":"installed","configs_current":{"VOS_APP_PROFILES":"l4t"}}})
    } else {
        json!({"code":10067})
    })
}

async fn fixture_discovery(State(broker): State<BrokerState>, headers: HeaderMap) -> Reply {
    if !authorization(&headers, CONTEXT_TOKEN) {
        return reply(403, json!({}));
    }
    let live = broker.live.lock().unwrap();
    reply(
        200,
        json!({"protocol_version":1,"app_id":APP,"capabilities":["namespace-inference-v1"],
        "binding_endpoint":"/api/v1/scheduler/binding","models":[{"id":broker.model,"native_id":NATIVE_MODEL,
            "namespace":broker.namespace,"generation":live.generation,"task_type":"model.infer","upstream_url":broker.origin}]}),
    )
}

async fn fixture_bind(
    State(broker): State<BrokerState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Reply {
    let generation = broker.live.lock().unwrap().generation.clone();
    if !authorization(&headers, CONTEXT_TOKEN)
        || body["namespaces"][&broker.model] != broker.namespace
        || body["model_generations"][&broker.model] != generation
        || body["upstreams"][&broker.model] != broker.origin
    {
        return reply(403, json!({}));
    }
    let key = body["token"].as_str().unwrap_or_default();
    let (status, _) = request(
        &broker.client,
        format!("{CONTROLLER}/api/v1/executors"),
        None,
        Some(key),
    )
    .await;
    if status != 200 {
        return reply(422, json!({}));
    }
    let revision = body["binding_revision"].clone();
    broker.live.lock().unwrap().binding = Some(body);
    reply(200, json!({"configured":true,"binding_revision":revision}))
}

async fn fixture_user_discovery(
    State(broker): State<BrokerState>,
    headers: HeaderMap,
) -> Json<Value> {
    Json(if authorization(&headers, "alice-token") {
        json!({"owner":ALICE,"base_path":format!("/inference/{}/v1",broker.namespace),
            "api_key":MODEL_TOKEN,"models":[{"id":broker.model,"kind":"asr","endpoints":["audio/transcriptions"],"capabilities":["asr"]}]})
    } else {
        json!({"owner":BOB,"models":[]})
    })
}

async fn fixture_stats(State(broker): State<BrokerState>) -> Json<Value> {
    let live = broker.live.lock().unwrap();
    Json(
        json!({"configured":live.binding.is_some(),"revision":live.binding.as_ref().map(|binding| &binding["binding_revision"]),
        "id":broker.model,"claims":live.claims}),
    )
}

async fn fixture_generation(
    State(broker): State<BrokerState>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if let Some(generation) = body["generation"].as_str() {
        broker.live.lock().unwrap().generation = generation.to_owned();
    }
    Json(json!({"ok":true}))
}

async fn request(
    client: &Client,
    url: String,
    body: Option<Value>,
    key: Option<&str>,
) -> (u16, Value) {
    let mut request = match body {
        Some(body) => client
            .post(url)
            .header("Idempotency-Key", Uuid::new_v4().to_string())
            .json(&body),
        None => client.get(url),
    };
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let Ok(response) = request.send().await else {
        return (0, Value::Null);
    };
    (
        response.status().as_u16(),
        response.json().await.unwrap_or(Value::Null),
    )
}

async fn fixture_compute(broker: BrokerState, inherited: Option<HeaderMap>) -> Reply {
    let binding = {
        let live = broker.live.lock().unwrap();
        live.binding
            .as_ref()
            .filter(|binding| binding["model_generations"][&broker.model] == live.generation)
            .cloned()
    };
    let Some(binding) = binding else {
        return reply(503, json!({}));
    };
    let key = binding["token"].as_str().unwrap();
    let (permit, proof, executor) = if let Some(headers) = inherited.as_ref() {
        if !authorization(headers, MODEL_TOKEN) {
            return reply(401, json!({}));
        }
        let header = |name| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        let executor = header("x-vscheduler-executor-id");
        if binding["gateway_executors"][&broker.model] != executor {
            return reply(403, json!({}));
        }
        (
            header("x-vscheduler-permit-id"),
            header("x-vscheduler-execution-token"),
            executor,
        )
    } else {
        let executor = binding["models"][&broker.model]
            .as_str()
            .unwrap()
            .to_owned();
        let proof = fixture_secret();
        let (status, result) = request(&broker.client,format!("{CONTROLLER}/api/v1/permits"),
            Some(json!({"executor_id":executor,"upstream_url":broker.origin,"model_id":broker.model,"execution_token":proof})),
            Some(key)).await;
        if status != 200 {
            return reply(status.max(400), json!({}));
        }
        (
            result["data"]["permit_id"].as_str().unwrap().to_owned(),
            proof,
            executor,
        )
    };
    let (status, _) = request(
        &broker.client,
        format!("{CONTROLLER}/api/v1/permits/{permit}/verify"),
        Some(
            json!({"executor_id":executor,"upstream_url":broker.origin,"model_id":broker.model,
            "execution_token":proof,"execution_id":Uuid::new_v4().to_string(),"claim":true}),
        ),
        Some(key),
    )
    .await;
    if status != 200 {
        return reply(status.max(400), json!({}));
    }
    if inherited.is_some() {
        broker.live.lock().unwrap().claims += 1;
    } else {
        let (status, _) = request(
            &broker.client,
            format!("{CONTROLLER}/api/v1/permits/{permit}/release"),
            Some(json!({"stopped":true,"evidence":"isolated_fixture_no_model_process"})),
            Some(key),
        )
        .await;
        if status != 200 {
            return reply(status.max(400), json!({}));
        }
    }
    reply(200, json!({"text":"fixture transcript"}))
}

#[tokio::test]
#[ignore = "private HTTP fixture launched by vsub_binding_acceptance"]
async fn vsub_binding_fixture() {
    assert_eq!(env::var("SCHEDULER_VSUB_PEER").as_deref(), Ok("1"));
    let namespace = format!("{:x}", Sha256::digest(format!("v-sub\0{ALICE}")));
    let broker = Arc::new(Broker {
        client: client(),
        model: format!("v-sub-{}/{NATIVE_MODEL}", &namespace[..12]),
        origin: format!("http://v-sub-backend:7090/inference/{namespace}/v1"),
        namespace,
        live: Mutex::new(Live {
            binding: None,
            generation: "a".repeat(32),
            claims: 0,
        }),
    });
    let app = Router::new()
        .route("/v1000/oauth2/userinfo", get(fixture_user))
        .route("/v1000/app/detail", get(fixture_installation))
        .route("/api/v1/scheduler/discovery", get(fixture_discovery))
        .route("/api/v1/scheduler/binding", post(fixture_bind))
        .route("/api/v1/discovery", get(fixture_user_discovery))
        .route("/stats", get(fixture_stats))
        .route("/state", post(fixture_generation))
        .route(
            "/direct",
            post(|State(broker): State<BrokerState>| fixture_compute(broker, None)),
        )
        .route(
            "/inference/{namespace}/v1/audio/transcriptions",
            post(
                |State(broker): State<BrokerState>,
                 RoutePath(namespace): RoutePath<String>,
                 headers: HeaderMap| async move {
                    if namespace != broker.namespace {
                        return reply(404, json!({}));
                    }
                    fixture_compute(broker, Some(headers)).await
                },
            ),
        )
        .with_state(broker);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:7090").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .build()
        .unwrap()
}

fn sql(database: &str, statement: &str) -> u64 {
    docker(&[
        "exec",
        database,
        "psql",
        "-U",
        "postgres",
        "-d",
        "test",
        "-At",
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        statement,
    ])
    .parse()
    .unwrap()
}

async fn wait_revision(client: &Client, peer: &str, after: u64) -> Value {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let (_, stats) = request(client, format!("{peer}/stats"), None, None).await;
            if stats["revision"]
                .as_u64()
                .is_some_and(|revision| revision > after)
            {
                return stats;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("V-Sub peer did not receive a new binding")
}

#[tokio::test]
#[ignore = "requires Docker with a preloaded PostgreSQL and Scheduler runtime image"]
async fn vsub_binding_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME")
        .expect("set SCHEDULER_TEST_RUNTIME to a compatible local image");
    let mut lab = Lab::create("vsub");
    let (database, password) = lab.postgres().await;
    let fixture = env::current_exe().unwrap();
    let peer = lab.start(
        "peer",
        &[
            "--network-alias",
            "v-sub-backend",
            "--env",
            "SCHEDULER_VSUB_PEER=1",
            "-v",
            &mount(&fixture, "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--ignored",
            "--exact",
            "vsub_binding_fixture",
        ],
    );
    let peer = format!("http://{}:7090", lab.ip(&peer));
    let client = client();
    wait_status(&client, &format!("{peer}/stats"), None, 200).await;

    let worker = fixture_secret();
    let config = lab.private_file("config/controller.json",json!({
        "principals":[{"token":fixture_secret(),"role":"admin","app_id":"test"},
            {"token":worker,"role":"worker","node_id":"local","app_id":"test-worker"}],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":4500,"memory_mib":8192}}],"executors":[],
        "local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]}
    }).to_string());
    let approvals = json!({"protocol_version":1,"credential_epoch":1,"approvals":[{
        "architecture":std::env::consts::ARCH,"profile":"l4t","hardware":[],"native_model":NATIVE_MODEL,
        "execution_settings":{"profile":"l4t","runtime":"isolated-fixture"},"resources":{"cpu_millicores":4500,"memory_mib":2048},
        "max_input_bytes":8192,"model_limits":{"input_bytes":8192,"duration_seconds":20,"prompt_characters":0},
        "limits":{},"evidence":{"id":"isolated-fixture-only","confirmed_stopped":true,"peak_memory_mib":800,"observed_peak_cpu_millicores":4021}
    }]});
    lab.private_file("config/vsub-approvals.json", approvals.to_string());
    let context = lab.private_file("context/access-token", CONTEXT_TOKEN);
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let controller_env = lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nSCHEDULER_VOS_URL=http://v-sub-backend:7090\nVOS_APP_VERSION=isolated-vsub-test\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_SCHEDULER_REQUIRED=true\nV_ROUTER_CONTROLLER_URL={CONTROLLER}\nV_ROUTER_DISCOVERY_INTERVAL=1s\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_V_SUB_URLS=http://v-sub-backend:7090\nV_ROUTER_MODEL_HUB_URL=\nV_SCHEDULER_OLLAMA_QA_URL=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"
    ));
    let scheduler = env::var_os("SCHEDULER_TEST_BINARY")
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
            controller_env.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config"),
            "-v",
            &mount(context.parent().unwrap(), "/var/lib/vos-context:ro"),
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
    );
    let ip = lab.ip(&controller);
    let api = format!("http://{ip}:38120");
    let gateway = format!("http://{ip}:8080");
    wait_status(&client, &format!("{api}/health"), None, 200).await;
    let heartbeat = tokio::spawn({
        let client = client.clone();
        let url = format!("{api}/api/v1/workers/local/heartbeat");
        async move {
            loop {
                let body = json!({"session_id":"fixture","report":{"observed_at":chrono::Utc::now(),
                    "cpu_logical_count":8,"cpu_used_percent":0,"memory_total_mib":16384,"memory_available_mib":12288,"gpus":[]}});
                request(&client, url.clone(), Some(body), Some(&worker)).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
    let stats = wait_revision(&client, &peer, 0).await;
    let id = stats["id"].as_str().unwrap();
    let qualified = format!("v-sub/{id}");
    let state = || -> Value {
        serde_json::from_slice(&fs::read(lab.root.join("config/app-bindings/v-sub.json")).unwrap())
            .unwrap()
    };
    let original = state();
    let models = |token| request(&client, format!("{gateway}/v1/models"), None, Some(token));
    let has_model = |response: Value| {
        response["data"]
            .as_array()
            .is_some_and(|models| models.iter().any(|model| model["id"] == qualified))
    };
    assert!(
        has_model(models("alice-token").await.1),
        "private model not visible to owner"
    );
    assert!(
        !has_model(models("bob-token").await.1),
        "private model leaked into another account"
    );
    let count = "SELECT count(*) FROM vrs_permits";
    let before = sql(&database, count);
    let (status, result) = request(
        &client,
        format!("{gateway}/v1/audio/transcriptions"),
        Some(json!({"model":qualified,"input":"fixture"})),
        Some("alice-token"),
    )
    .await;
    assert_eq!(status, 200, "gateway transcription fixture failed");
    assert_eq!(result["text"], "fixture transcript");
    tokio::time::timeout(Duration::from_secs(30), async {
        while sql(
            &database,
            "SELECT count(*) FROM vrs_permits WHERE state<>'released'",
        ) != 0
        {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("gateway permit not released");
    assert_eq!(sql(&database, count), before + 1);
    assert_eq!(
        request(&client, format!("{peer}/stats"), None, None)
            .await
            .1["claims"],
        1
    );
    assert_eq!(
        request(&client, format!("{peer}/direct"), Some(json!({})), None)
            .await
            .0,
        200
    );
    assert_eq!(sql(&database, count), before + 2);

    let key = original["gateway"]["token"].as_str().unwrap();
    let (status, held) = request(&client,format!("{api}/api/v1/permits"),Some(json!({
        "executor_id":original["binding"]["gateway_executors"][id],"upstream_url":original["binding"]["upstreams"][id],"model_id":id
    })),Some(key)).await;
    assert_eq!(
        status, 200,
        "fixture could not reserve the original executor"
    );
    let revision = stats["revision"].as_u64().unwrap();
    assert_eq!(
        request(
            &client,
            format!("{peer}/state"),
            Some(json!({"generation":"b".repeat(32)})),
            None
        )
        .await
        .0,
        200
    );
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(
        request(&client, format!("{peer}/stats"), None, None)
            .await
            .1["revision"],
        revision
    );
    assert_eq!(
        request(&client, format!("{peer}/direct"), Some(json!({})), None)
            .await
            .0,
        503
    );
    let permit = held["data"]["permit_id"].as_str().unwrap();
    assert_eq!(
        request(
            &client,
            format!("{api}/api/v1/permits/{permit}/release"),
            Some(json!({"stopped":true,"evidence":"fixture_held_admission_without_compute"})),
            Some(key)
        )
        .await
        .0,
        200
    );
    wait_revision(&client, &peer, revision).await;
    assert_ne!(
        state()["binding"]["models"][id],
        original["binding"]["models"][id]
    );
    assert_eq!(
        request(&client, format!("{peer}/direct"), Some(json!({})), None)
            .await
            .0,
        200
    );
    heartbeat.abort();
    println!("VSUB_BINDING_PROTOCOL_ACCEPTANCE_PASSED");
}
