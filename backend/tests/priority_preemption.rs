//! Real controller/PostgreSQL protocol tests with a synthetic worker and stop receipts.
#![cfg(target_os = "linux")]

mod support;

use chrono::{TimeDelta, Utc};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    env, fs,
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use support::{Lab, fixture_secret, wait_status};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

const BATCH: &str = "batch.fixture";
const NATIVE: &str = "batch.infer";
const ORIGIN: &str = "http://fixture:9999/v1";

struct Protocol {
    client: Client,
    base: String,
    admin: String,
    batch: String,
    worker: String,
}

impl Protocol {
    async fn call(
        &self,
        path: &str,
        token: &str,
        body: Option<Value>,
        label: Option<&str>,
        force: bool,
    ) -> (u16, Value) {
        let mut request = self
            .client
            .request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                format!("{}/api/v1{path}", self.base),
            )
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(label) = label {
            request = request.header("Idempotency-Key", label);
        }
        if force {
            request = request.header(
                "X-VScheduler-Admin-Authorization",
                format!("Bearer {}", self.admin),
            );
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap())
    }

    async fn batch(&self, route: &str, body: Value) -> (u16, Value) {
        self.call(route, &self.batch, Some(body), None, false).await
    }

    async fn submit(&self, name: &str, executor: &str, policy: Value, force: bool) -> (u16, Value) {
        self.call("/tasks",&self.batch,Some(json!({
            "protocol_version":1,"app_task_id":name,"executor":{"id":executor,"contract_version":"1","task_type":"batch.test"},
            "parameters":{},"inputs":[],"scheduling":policy
        })),Some(name),force).await
    }

    async fn task(&self, name: &str, policy: Value) -> Value {
        let (status, value) = self.submit(name, BATCH, policy, false).await;
        assert_eq!(status, 202, "submit {name}");
        value["data"].clone()
    }

    async fn commands(&self) -> Vec<Value> {
        let (status, value) = self
            .call(
                "/workers/local/commands/claim",
                &self.worker,
                Some(json!({"session_id":"priority-fixture"})),
                None,
                false,
            )
            .await;
        assert_eq!(status, 200);
        value["data"]["commands"].as_array().unwrap().clone()
    }

    async fn claim(&self) -> Value {
        let commands = self.commands().await;
        assert_eq!(commands.len(), 1);
        commands.into_iter().next().unwrap()
    }

    async fn report(&self, command: &Value, status: &str, stopped: bool) -> (u16, Value) {
        self.call(&format!("/attempts/{}/report",identifier(command,"attempt_id")),&self.worker,Some(json!({
            "session_id":"priority-fixture","fence":command["fence"],"status":status,"stopped":stopped,"result":{}
        })),None,false).await
    }

    async fn finish(&self, command: &Value) {
        assert_eq!(self.report(command, "succeeded", true).await.0, 200);
    }

    async fn cancel(&self, task: &Value) {
        assert_eq!(
            self.batch(
                &format!("/tasks/{}/cancel", identifier(task, "task_id")),
                json!({})
            )
            .await
            .0,
            200
        );
    }

    async fn permit(&self, label: &str, policy: Value, force: bool) -> (u16, Value) {
        self.call(
            "/permits",
            &self.batch,
            Some(json!({"executor_id":NATIVE,"upstream_url":ORIGIN,
            "model_id":"fixture","execution_token":self.batch,"scheduling":policy})),
            Some(label),
            force,
        )
        .await
    }

    async fn release(&self, permit: &Value) {
        let permit = identifier(&permit["data"], "permit_id");
        assert_eq!(
            self.batch(
                &format!("/permits/{permit}/release"),
                json!({"stopped":true,"evidence":"fixture native exit"})
            )
            .await
            .0,
            200
        );
    }
}

fn identifier<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

async fn scalar(db: &PgPool, query: &str) -> i64 {
    sqlx::query_scalar(query).fetch_one(db).await.unwrap()
}

#[tokio::test]
#[ignore = "requires Docker and a preloaded PostgreSQL image"]
async fn priority_preemption_preserves_native_proofs_and_resource_budgets() {
    let mut lab = Lab::create("priority");
    let (database, password) = lab.postgres().await;
    let db_url = format!(
        "postgres://postgres:{password}@{}:5432/test",
        lab.ip(&database)
    );
    let db = PgPool::connect(&db_url).await.unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let gateway_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = port.local_addr().unwrap();
    let gateway = gateway_port.local_addr().unwrap();
    let api = Protocol {
        client: Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap(),
        base: format!("http://{addr}"),
        admin: fixture_secret(),
        batch: fixture_secret(),
        worker: fixture_secret(),
    };
    let resources = json!({"cpu_millicores":1000,"memory_mib":128});
    let config = lab.private_file("controller.json",json!({
        "principals":[{"token":api.admin,"role":"admin","app_id":"test"},{"token":api.batch,"role":"submitter","app_id":"batch"},
            {"token":api.worker,"role":"worker","node_id":"local","app_id":"worker"}],
        "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],
        "executors":[
            {"id":BATCH,"contract_version":"1","task_type":"batch.test","node_id":"local","app_id":"batch","resources":resources,"retry_mode":"idempotent","max_attempts":3},
            {"id":"batch.legacy","contract_version":"1","task_type":"batch.test","node_id":"local","app_id":"batch","resources":resources,"retry_mode":"none","max_attempts":1},
            {"id":NATIVE,"contract_version":"1","task_type":"model.infer","node_id":"local","app_id":"batch","resources":resources,"upstream_urls":[ORIGIN]}
        ],
    }).to_string());
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let log = fs::File::create(lab.private_file("controller.log", "")).unwrap();
    drop((port, gateway_port));
    let mut controller = Command::new(binary)
        .args([
            "controller",
            "--config",
            config.to_str().unwrap(),
            "--listen",
            &addr.to_string(),
        ])
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("TMPDIR", &lab.root)
        .env("SCHEDULER_DATABASE_URL", db_url)
        .env("SCHEDULER_EMBEDDED_AGENT", "false")
        .env("SCHEDULER_EMBEDDED_MODEL_HUB", "false")
        .env("SCHEDULER_GATEWAY_DATA", &lab.root)
        .env("V_ROUTER_ADDR", gateway.to_string())
        .env("V_ROUTER_STATE_PATH", lab.root.join("gateway.json"))
        .env("V_ROUTER_USAGE_PATH", lab.root.join("usage.jsonl"))
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_status(&api.client, &format!("{}/health", api.base), None, 200).await;
    let memory = Arc::new(AtomicU64::new(12288));
    let stale = Arc::new(AtomicBool::new(false));
    let heartbeat = tokio::spawn({
        let client = api.client.clone();
        let base = api.base.clone();
        let worker = api.worker.clone();
        let memory = memory.clone();
        let stale = stale.clone();
        async move {
            loop {
                let observed_at =
                    Utc::now() - TimeDelta::seconds(if stale.load(Relaxed) { 60 } else { 0 });
                let _ = client.post(format!("{base}/api/v1/workers/local/heartbeat")).bearer_auth(&worker)
                    .json(&json!({"session_id":"priority-fixture","report":{"observed_at":observed_at.to_rfc3339(),
                        "cpu_logical_count":4,"cpu_used_percent":0,"memory_total_mib":16384,
                        "memory_available_mib":memory.load(Relaxed),"gpus":[]}})).send().await;
                sleep(Duration::from_millis(500)).await;
            }
        }
    });
    let observed = async |expected: u64, stale: bool| {
        timeout(Duration::from_secs(20), async {
            loop {
                let (status, value) = api.call("/nodes", &api.admin, None, None, false).await;
                assert_eq!(status, 200);
                let report = &value["data"][0]["report"];
                let stale_report = report["observed_at"]
                    .as_str()
                    .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
                    .is_some_and(|time| {
                        Utc::now().signed_duration_since(time) > TimeDelta::seconds(30)
                    });
                if report["memory_available_mib"].as_u64() == Some(expected)
                    && stale == stale_report
                {
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("controller did not accept the fixture telemetry");
    };
    observed(12288, false).await;
    let plain = json!({});
    let urgent = json!({"priority":"high"});
    let preempt = json!({"priority":"high","allow_preemption":true});
    let preemptible = json!({"preemptible":true});
    let low = api.task("fifo-low", plain.clone()).await;
    let high = api.task("fifo-high", urgent.clone()).await;
    for task in [high, low] {
        let command = api.claim().await;
        assert_eq!(command["task_id"], task["task_id"]);
        api.finish(&command).await;
    }
    for (label, low_policy, high_policy) in [
        ("protected", plain.clone(), preempt.clone()),
        ("not-requested", preemptible.clone(), urgent),
    ] {
        let low = api.task(&format!("{label}-low"), low_policy).await;
        api.claim().await;
        let high = api.task(&format!("{label}-high"), high_policy).await;
        let command = api.claim().await;
        assert_eq!(command["task_id"], low["task_id"]);
        assert_eq!(command["cancel"], false);
        api.cancel(&high).await;
        api.finish(&command).await;
    }
    let held = || {
        scalar(
            &db,
            "SELECT count(*) FROM vrs_reservations WHERE state<>'released'",
        )
    };
    let low = api.task("restart-low", preemptible.clone()).await;
    let old = api.claim().await;
    let high = api.task("restart-high", preempt.clone()).await;
    let command = api.claim().await;
    assert_eq!(command["task_id"], low["task_id"]);
    assert_eq!(command["cancel"], true);
    assert_eq!(command["preempted"], true);
    assert_eq!(held().await, 1);
    assert_eq!(api.report(&command, "cancelled", false).await.0, 409);
    assert_eq!(held().await, 1);
    assert_eq!(
        api.report(&command, "cancelled", true).await.1["data"]["status"],
        "queued"
    );
    assert_eq!(held().await, 0);
    let command = api.claim().await;
    assert_eq!(command["task_id"], high["task_id"]);
    api.finish(&command).await;
    let restarted = api.claim().await;
    assert_eq!(restarted["task_id"], low["task_id"]);
    assert_ne!(restarted["attempt_id"], old["attempt_id"]);
    assert!(restarted["fence"].as_u64().unwrap() > old["fence"].as_u64().unwrap());
    assert_ne!(restarted["preempted"], true);
    api.finish(&restarted).await;

    for (label, outcome) in [("cancel-race", "cancelled"), ("success-race", "succeeded")] {
        let low = api.task(&format!("{label}-low"), preemptible.clone()).await;
        api.claim().await;
        api.task(&format!("{label}-high"), preempt.clone()).await;
        let command = api.claim().await;
        if outcome == "cancelled" {
            api.cancel(&low).await;
        }
        assert_eq!(
            api.report(&command, outcome, true).await.1["data"]["status"],
            outcome
        );
        api.finish(&api.claim().await).await;
        assert!(api.commands().await.is_empty());
    }
    assert_eq!(
        api.submit(
            "unsupported-restart",
            "batch.legacy",
            preemptible.clone(),
            false
        )
        .await
        .0,
        422
    );
    let aged = api.task("aged-low", preemptible.clone()).await;
    sqlx::query("UPDATE vrs_tasks SET created_at=now()-interval '90 seconds' WHERE id=$1")
        .bind(identifier(&aged, "task_id"))
        .execute(&db)
        .await
        .unwrap();
    api.task("aged-high", preempt.clone()).await;
    let command = api.claim().await;
    assert_eq!(command["task_id"], aged["task_id"]);
    assert_eq!(api.claim().await["cancel"], false);
    api.finish(&command).await;
    api.finish(&api.claim().await).await;

    assert_eq!(
        api.batch(
            "/integrations",
            json!({"protocol_version":1,"revision":0,
        "executors":[NATIVE],"stop_protocol":"permit-native-exit-v1"})
        )
        .await
        .0,
        200
    );
    let (status, low) = api.permit("sync-low", preemptible, false).await;
    assert_eq!(status, 200);
    let permit = identifier(&low["data"], "permit_id");
    assert_eq!(api.batch(&format!("/permits/{permit}/verify"),json!({"executor_id":NATIVE,"upstream_url":ORIGIN,
        "model_id":"fixture","execution_token":api.batch,"execution_id":"native-priority","claim":true})).await.0,200);
    assert_eq!(
        api.permit("sync-high", preempt.clone(), false).await.1["code"],
        "WAIT_STOP_CONFIRMATION"
    );
    let (_, snapshot) = api
        .batch("/integrations/heartbeat", json!({"revision":1}))
        .await;
    let requests = snapshot["data"]["stop_requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    let mut proof = json!({"nonce":requests[0]["nonce"],"execution_id":"native-priority","execution_token":api.batch,
        "native_exit_barrier":true,"model_unloaded":false,"evidence":"fixture native exit and unload"});
    let stopped = format!("/permits/{permit}/stopped");
    assert_eq!(api.batch(&stopped, proof.clone()).await.0, 422);
    proof["model_unloaded"] = json!(true);
    assert_eq!(api.batch(&stopped, proof).await.0, 200);
    let (status, high) = api.permit("sync-high", preempt, false).await;
    assert_eq!(status, 200);
    api.release(&high).await;

    let force = json!({"force_admission":true});
    assert_eq!(
        api.permit("force-denied", force.clone(), false).await.0,
        403
    );
    memory.store(1800, Relaxed);
    observed(1800, false).await;
    assert_eq!(
        api.permit("soft-pressure", plain, false).await.1["code"],
        "WAIT_MEMORY_HEADROOM"
    );
    assert_eq!(
        api.submit("force-async", BATCH, force.clone(), false)
            .await
            .0,
        403
    );
    let (status, accepted) = api.submit("force-async", BATCH, force.clone(), true).await;
    assert_eq!(status, 202);
    assert_eq!(
        api.submit("force-async", BATCH, force.clone(), false)
            .await
            .0,
        200
    );
    let command = api.claim().await;
    assert_eq!(command["task_id"], accepted["data"]["task_id"]);
    api.finish(&command).await;
    let (status, forced) = api.permit("force-admin", force.clone(), true).await;
    assert_eq!(status, 200);
    assert_eq!(
        api.permit("force-capacity", force.clone(), true).await.0,
        429
    );
    api.release(&forced).await;
    memory.store(1100, Relaxed);
    observed(1100, false).await;
    assert_eq!(
        api.permit("force-hard-floor", force.clone(), true).await.0,
        429
    );
    memory.store(12288, Relaxed);
    stale.store(true, Relaxed);
    observed(12288, true).await;
    assert_eq!(api.permit("force-stale", force, true).await.0, 429);
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM vrs_permits WHERE state<>'released'"
        )
        .await,
        0
    );
    assert_eq!(held().await, 0);
    assert!(
        scalar(
            &db,
            "SELECT count(*) FROM vrs_management_events WHERE action='scheduling.force'"
        )
        .await
            >= 1
    );
    heartbeat.abort();
    controller.kill().await.unwrap();
    println!("PRIORITY_PREEMPTION_ACCEPTANCE_PASSED");
}
