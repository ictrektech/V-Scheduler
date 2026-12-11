//! Application registration, telemetry, and native stop-proof acceptance against PostgreSQL.
#![cfg(target_os = "linux")]

mod support;

use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{env, path::PathBuf, time::Duration};
use support::{Lab, docker, fixture_secret, mount, wait_status};

const EXECUTOR: &str = "batch.infer";
const UPSTREAM: &str = "http://fixture:9999/v1";

struct Controller {
    client: Client,
    url: String,
    app_token: String,
}

impl Controller {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        idem: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut request = self
            .client
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(token);
        if let Some(idem) = idem {
            request = request.header("Idempotency-Key", idem);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str, token: &str) -> (u16, Value) {
        self.send(Method::GET, path, token, None, None).await
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send(Method::POST, path, &self.app_token, None, Some(body))
            .await
    }

    async fn assert_post(&self, path: &str, body: Value, expected: u16) -> Value {
        let (status, response) = self.post(path, body).await;
        assert_eq!(status, expected, "POST {path}");
        response["data"].clone()
    }

    async fn heartbeat(&self) -> Value {
        self.assert_post("/integrations/heartbeat", json!({"revision":1}), 200)
            .await
    }

    async fn worker_heartbeat(&self, token: &str) {
        let (status, _) = self
            .send(
                Method::POST,
                "/workers/local/heartbeat",
                token,
                None,
                Some(json!({"session_id":"lifecycle-fixture","report":{
                    "observed_at":chrono::Utc::now(),"cpu_logical_count":4,"cpu_used_percent":0,
                    "memory_total_mib":16384,"memory_available_mib":12288,"gpus":[]
                }})),
            )
            .await;
        assert_eq!(status, 200);
    }

    async fn acquire(&self, idem: &str, body: &Value, expected: u16) -> Value {
        let (status, result) = self
            .send(
                Method::POST,
                "/permits",
                &self.app_token,
                Some(idem),
                Some(body.clone()),
            )
            .await;
        assert_eq!(status, expected, "{idem}");
        result["data"].clone()
    }

    async fn unregister(&self, expected: u16) {
        let (status, _) = self
            .send(Method::DELETE, "/integrations", &self.app_token, None, None)
            .await;
        assert_eq!(status, expected);
    }
}

async fn sql(db: &PgPool, query: &str) {
    sqlx::query(query).execute(db).await.unwrap();
}

#[tokio::test]
#[ignore = "requires Docker and preloaded Scheduler and PostgreSQL images"]
async fn registration_survives_restart_and_requires_proof_before_release() {
    let mut lab = Lab::create("app-lifecycle");
    let (postgres, password) = lab.postgres().await;
    let db = PgPool::connect(&format!(
        "postgres://postgres:{password}@{}:5432/test",
        lab.ip(&postgres)
    ))
    .await
    .unwrap();
    let worker = fixture_secret();
    let admin = fixture_secret();
    let app_token = fixture_secret();
    let gateway_token = fixture_secret();
    let other = fixture_secret();
    let setup = json!({
        "principals":[
            {"token":admin,"role":"admin","app_id":"test"},
            {"token":worker,"role":"worker","node_id":"local","app_id":"worker"},
            {"token":app_token,"role":"submitter","app_id":"batch"},
            {"token":other,"role":"submitter","app_id":"other"}
        ],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],
        "executors":[{"id":EXECUTOR,"contract_version":"1","task_type":"model.infer",
            "node_id":"local","app_id":"batch","upstream_urls":[UPSTREAM],
            "resources":{"cpu_millicores":1000,"memory_mib":128}}],
        "local_agent":{"node_id":"local","automatic_capacity":false,"executors":[]}
    });
    let config = lab.private_file("controller.json", setup.to_string());
    let env_path = lab.private_file(
        "controller.env",
        format!(
            "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\n\
         SCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\n\
         SCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_STATE_PATH=/data/state.json\n\
         V_ROUTER_USAGE_PATH=/data/usage.jsonl\nV_ROUTER_ADDR=:8080\n\
         V_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={gateway_token}\n"
        ),
    );
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("SCHEDULER_TEST_RUNTIME");
    let binary =
        PathBuf::from(env::var_os("SCHEDULER_TEST_BINARY").expect("SCHEDULER_TEST_BINARY"));
    let data = lab.root.join("data");
    std::fs::create_dir(&data).unwrap();
    let identity = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let container = lab.start(
        "controller",
        &[
            "--user",
            &identity,
            "--env-file",
            env_path.to_str().unwrap(),
            "-v",
            &mount(&config, "/config/controller.json:ro"),
            "-v",
            &mount(&binary, "/scheduler:ro"),
            "-v",
            &mount(&data, "/data"),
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
    let api = Controller {
        client: Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap(),
        url: format!("http://{}:38120", lab.ip(&container)),
        app_token,
    };
    let health = format!("{}/health", api.url);
    wait_status(&api.client, &health, None, 200).await;
    api.worker_heartbeat(&worker).await;

    let mut registration = json!({"protocol_version":1,"revision":0,
        "executors":[EXECUTOR],"stop_protocol":"permit-native-exit-v1"});
    let mut invalid = registration.clone();
    invalid["resources"] = json!({"memory_mib":1});
    api.assert_post("/integrations", invalid, 422).await;
    let mut unapproved = registration.clone();
    unapproved["executors"] = json!(["builtin-unknown"]);
    api.assert_post("/integrations", unapproved, 403).await;
    let registered = api
        .assert_post("/integrations", registration.clone(), 200)
        .await;
    assert_eq!(registered["revision"], 1);
    assert_eq!(registered["budget_granted"], false);
    registration["revision"] = json!(1);
    assert_eq!(
        api.assert_post("/integrations", registration.clone(), 200)
            .await["revision"],
        1
    );
    registration["revision"] = json!(0);
    api.assert_post("/integrations", registration, 409).await;

    let (status, view) = api.get("/integrations", &api.app_token).await;
    assert_eq!(status, 200);
    let items = view["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["executors"][0]["node"]["fresh"], true);
    assert!(matches!(
        api.get("/integrations", &gateway_token).await.0,
        401 | 403
    ));
    assert_eq!(
        api.get("/integrations", &other).await.1["data"]["items"],
        json!([])
    );
    assert_eq!(api.get("/integrations", &worker).await.0, 403);
    api.assert_post(
        "/integrations/heartbeat",
        json!({"revision":1,"report":{"memory_available_mib":999999}}),
        422,
    )
    .await;
    assert_eq!(api.heartbeat().await["complete_execution_snapshot"], true);

    sql(
        &db,
        "UPDATE vrs_integrations SET heartbeat=now()-interval '25 seconds'",
    )
    .await;
    let execution = fixture_secret();
    let body = json!({"executor_id":EXECUTOR,"upstream_url":UPSTREAM,"model_id":"fixture","execution_token":execution});
    api.acquire("stale", &body, 503).await;
    api.heartbeat().await;
    let permit = api.acquire("execution", &body, 200).await["permit_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let permit_path = format!("/permits/{permit}");
    let stop = format!("{permit_path}/stop");
    let verify = format!("{permit_path}/verify");
    let mut claim = body.clone();
    claim["claim"] = json!(true);
    claim["execution_id"] = json!("native-1");
    sql(
        &db,
        "UPDATE vrs_integrations SET heartbeat=now()-interval '25 seconds'",
    )
    .await;
    api.assert_post(&verify, claim.clone(), 503).await;
    api.heartbeat().await;
    api.assert_post(&verify, claim.clone(), 200).await;
    let snapshot = api.heartbeat().await;
    assert_eq!(snapshot["complete_execution_snapshot"], true);
    assert!(
        snapshot["executions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["permit_id"] == permit && entry["execution_id"] == "native-1")
    );
    assert!(!snapshot.to_string().contains("execution_token"));

    for (token, status) in [(&worker, 403), (&other, 404)] {
        assert_eq!(
            api.send(Method::POST, &stop, token, None, Some(json!({})))
                .await
                .0,
            status
        );
    }
    assert_eq!(
        api.assert_post(&stop, json!({}), 200).await["resources_released"],
        false
    );
    api.assert_post(
        &format!("{permit_path}/release"),
        json!({"stopped":true,"evidence":"HTTP completed"}),
        409,
    )
    .await;
    api.unregister(409).await;
    let command = api.heartbeat().await["stop_requests"][0].clone();
    assert_eq!(command["permit_id"], permit);
    assert_eq!(command["execution_id"], "native-1");
    assert_eq!(command["action"], "cancel-and-unload");
    docker(&["restart", &container]);
    wait_status(&api.client, &health, None, 200).await;
    assert_eq!(
        api.get("/integrations", &api.app_token).await.1["data"]["items"][0]["revision"],
        1
    );
    assert_eq!(
        api.heartbeat().await["stop_requests"][0]["nonce"],
        command["nonce"]
    );
    claim["claim"] = json!(false);
    api.assert_post(&verify, claim.clone(), 409).await;
    api.assert_post(&format!("{permit_path}/renew"), json!({}), 409)
        .await;

    let stopped = format!("{permit_path}/stopped");
    let ack = json!({"nonce":command["nonce"],"execution_id":"native-1",
        "execution_token":execution,"native_exit_barrier":true,"model_unloaded":true,
        "evidence":"fixture native process exited and weights unloaded"});
    for (name, value, status) in [
        ("nonce", json!("wrong"), 403),
        ("execution_id", json!("wrong"), 403),
        ("execution_token", json!("x".repeat(64)), 403),
        ("model_unloaded", json!(false), 422),
    ] {
        let mut invalid = ack.clone();
        invalid[name] = value;
        api.assert_post(&stopped, invalid, status).await;
    }
    let state: String = sqlx::query_scalar("SELECT state FROM vrs_permits WHERE id=$1")
        .bind(&permit)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(state, "released");
    api.assert_post(&stopped, ack.clone(), 200).await;
    api.assert_post(&stopped, ack.clone(), 200).await;
    let snapshot = api.heartbeat().await;
    assert_eq!(snapshot["stop_requests"], json!([]));
    assert!(
        !snapshot["executions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["permit_id"] == permit)
    );

    sql(
        &db,
        "UPDATE vrs_nodes SET heartbeat=now()-interval '20 seconds'",
    )
    .await;
    api.acquire("stale-node", &body, 429).await;
    api.worker_heartbeat(&worker).await;
    let unclaimed = api.acquire("unclaimed-stop", &body, 200).await;
    let path = format!("/permits/{}", unclaimed["permit_id"].as_str().unwrap());
    api.assert_post(&format!("{path}/stop"), json!({}), 200)
        .await;
    let pending = api.heartbeat().await["stop_requests"][0].clone();
    assert_eq!(pending["execution_id"], Value::Null);
    claim["claim"] = json!(true);
    claim["execution_id"] = json!("too-late");
    api.assert_post(&format!("{path}/verify"), claim, 409).await;
    let mut never_started = ack;
    never_started["nonce"] = pending["nonce"].clone();
    never_started["execution_id"] = Value::Null;
    api.assert_post(&format!("{path}/stopped"), never_started, 200)
        .await;
    api.acquire("after-stop", &body, 200).await;

    sql(
        &db,
        "UPDATE vrs_permits SET lease_until=now()-interval '1 minute' WHERE idem='after-stop'",
    )
    .await;
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            let state: String =
                sqlx::query_scalar("SELECT state FROM vrs_permits WHERE idem='after-stop'")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            if state == "suspect" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("expired permit remains reserved until the native outcome is known");
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM vrs_stop_requests WHERE confirmed_at IS NOT NULL")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(count, 2);
    sql(&db, "UPDATE vrs_permits SET state='released',evidence='fixture native exit confirmed' WHERE idem='after-stop'").await;
    api.unregister(200).await;
    api.unregister(200).await;
    api.assert_post("/integrations/heartbeat", json!({"revision":1}), 404)
        .await;
}
