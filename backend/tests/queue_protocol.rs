//! Scheduler queue, fault recovery, observer and delegated permit contracts.
use axum::{
    Json, Router,
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::any,
};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use std::{
    env,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[path = "queue_protocol/execution.rs"]
mod execution;
#[path = "queue_protocol/image_app.rs"]
mod image_app;
#[path = "support/scheduler_api.rs"]
mod scheduler_api;
mod support;
use scheduler_api::Api;
use support::{Lab, docker, fixture_secret, mount, wait_status};

const NODE: &str = "protocol-node";
const EXECUTOR: &str = "protocol-test";
const INFER: &str = "v-router.protocol.infer";
const MODEL: &str = "cpu-test";
const UPSTREAM: &str = "http://vos-fixture:8080/model";

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("API list")
}
fn text(value: &Value) -> &str {
    value.as_str().expect("API text")
}
fn with(value: &Value, key: &str, item: Value) -> Value {
    let mut result = value.clone();
    result[key] = item;
    result
}
async fn until_state(api: Api<'_>, path: &str, state: &str, timeout: u64) -> Value {
    tokio::time::timeout(Duration::from_secs(timeout), async {
        loop {
            let current = api.get(path).await;
            if current["status"] == state {
                return current;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{path} did not reach {state}"))
}

async fn vos(State(unavailable): State<Arc<AtomicBool>>, request: Request) -> Response {
    if request.uri().path() == "/ready" {
        return StatusCode::OK.into_response();
    }
    if request.uri().path() == "/fixture-source" && request.method() == Method::POST {
        unavailable.store(true, Ordering::Relaxed);
        return StatusCode::NO_CONTENT.into_response();
    }
    if unavailable.load(Ordering::Relaxed) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let data = match request.uri().path() {
        "/api/nodes" => json!({"nodes":[
            {"member_id":"member-bound","display_name":"Fixture GPU","role":"worker","node_ip":"192.0.2.30"},
            {"member_id":"member-observe","display_name":"Observe","role":"worker","node_ip":"192.0.2.31"}
        ]}),
        "/v1000/nas/device/info" => {
            json!({"cpu_logical_count":8,"memory":{"size":17179869184_i64,"unit":"B"}})
        }
        "/v1000/nas/device_usage" => {
            json!({"cpu":{"used":25},"ram":{"size":17179869184_i64,"used":2147483648_i64,"unit":"B"},"gpu":{"used":0}})
        }
        "/v1000/app/list" => {
            json!({"total":1,"data":[{"app_id":"org.scheduler.fixture","installed_app_id":"local-instance",
            "state":"installed","version":"test","owner_user_id":"must-not-copy"}]})
        }
        _ => json!({}),
    };
    Json(json!({"code":0,"data":data})).into_response()
}

#[tokio::test]
#[ignore = "private VOS inventory fixture for the queue protocol acceptance"]
async fn vos_queue_fixture() {
    let app = Router::new()
        .fallback(any(vos))
        .with_state(Arc::new(AtomicBool::new(false)));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

#[tokio::test]
#[ignore = "requires Docker with the application runtime and an isolated PostgreSQL image"]
async fn queue_protocol_acceptance() {
    let image = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("queue-protocol");
    let (db, password) = lab.postgres().await;
    let fixture = lab.start(
        "vos",
        &[
            "--network-alias",
            "vos-fixture",
            "--user",
            &user,
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &image,
            "--exact",
            "vos_queue_fixture",
            "--ignored",
        ],
    );
    let fixture_origin = format!("http://{}:8080", lab.ip(&fixture));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    wait_status(&client, &format!("{fixture_origin}/ready"), None, 200).await;
    let [
        admin_key,
        other_key,
        worker_key,
        router_key,
        backend_key,
        proof,
    ] = std::array::from_fn(|_| fixture_secret());
    let config=lab.private_file("config/controller.json",json!({
        "principals":[
            {"token":admin_key,"role":"admin","app_id":"admin"},
            {"token":other_key,"role":"submitter","app_id":"other"},
            {"token":worker_key,"role":"worker","app_id":"agent","node_id":NODE},
            {"token":router_key,"role":"submitter","app_id":"v-router","delegated_executors":[EXECUTOR]},
            {"token":backend_key,"role":"submitter","app_id":"fixture-backend","permit_executors":[INFER]},
        ],
        "nodes":[{"id":NODE,"capacities":{"cpu_millicores":1500,"memory_mib":4096},"resident_baseline":{"cpu_millicores":500},
            "vos":{"url":fixture_origin},"vos_member_id":"member-bound"}],
        "vos_cluster":{"url":fixture_origin},
        "executors":[
            {"id":EXECUTOR,"contract_version":"1","task_type":"protocol.test","node_id":NODE,"app_id":"other",
                "resources":{"cpu_millicores":1000,"memory_mib":128},"retry_mode":"idempotent","max_attempts":3},
            {"id":INFER,"contract_version":"1","task_type":"model.infer","node_id":NODE,"app_id":"v-router",
                "upstream_urls":[UPSTREAM],"resources":{"cpu_millicores":1000,"memory_mib":64}},
        ]
    }).to_string());
    let settings=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\n"
    ));
    std::fs::create_dir(lab.root.join("data")).unwrap();
    let controller = lab.start(
        "controller",
        &[
            "--user",
            &user,
            "--env-file",
            settings.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config:ro"),
            "-v",
            &mount(&lab.root.join("data"), "/data"),
            "-v",
            &mount(&binary, "/scheduler:ro"),
            "--entrypoint",
            "/scheduler",
            &image,
            "controller",
            "--config",
            "/config/controller.json",
            "--listen",
            "0.0.0.0:38120",
        ],
    );
    let origin = format!("http://{}:38120", lab.ip(&controller));
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    let base = format!("{origin}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_key,
    };
    let other = Api {
        auth: &other_key,
        ..admin
    };
    let worker = Api {
        auth: &worker_key,
        ..admin
    };
    let router = Api {
        auth: &router_key,
        ..admin
    };
    let backend = Api {
        auth: &backend_key,
        ..admin
    };
    let source = |nodes: &Value| {
        list(nodes)
            .iter()
            .find(|node| node["id"] == NODE)
            .expect("fixture node")
            .clone()
    };
    let nodes = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let nodes = admin.get("/nodes").await;
            if list(&nodes)
                .iter()
                .any(|node| node["id"] == "vos:member-observe" && node["managed"] == false)
                && source(&nodes)["vos_metrics"]["data"]["memory_used_mib"].as_f64() == Some(2048.0)
                && source(&nodes)["vos_applications"]["data"][0]["installed_app_id"]
                    == "local-instance"
            {
                return nodes;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("VOS observations were not collected");
    let node = source(&nodes);
    assert_eq!(
        node["vos_metrics"]["data"]["memory_used_mib"].as_f64(),
        Some(2048.0)
    );
    assert!(node["vos_metrics"]["data"]["gpu_usage"].is_null());
    assert_eq!(
        node["vos_applications"]["data"][0]["installed_app_id"],
        "local-instance"
    );
    assert!(!node.to_string().contains("must-not-copy"));
    execution::exercise(admin, other, worker, router, backend, &proof, &db).await;
    client
        .post(format!("{fixture_origin}/fixture-source"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    docker(&[
        "exec",
        &db,
        "psql",
        "-U",
        "postgres",
        "-d",
        "test",
        "-c",
        "UPDATE vrs_observations SET observed_at=now()-interval '2 minutes'",
    ]);
    let stale = source(&admin.get("/nodes").await);
    assert_eq!(stale["vos_metrics"]["fresh"], false);
    assert_eq!(
        stale["vos_metrics"]["data"]["memory_used_mib"].as_f64(),
        Some(2048.0)
    );
    println!("Queue status, VOS observations and delegated execution contracts passed.");
}
