use crate::{Api, EXECUTOR, INFER, MODEL, NODE, UPSTREAM, docker, list, text, until_state, with};
use reqwest::Method;
use serde_json::{Value, json};

const WORKER: &str = "/workers/protocol-node";
const SESSION: &str = "protocol-session";

async fn beat(worker: Api<'_>, report: Value) {
    worker
        .post(
            &format!("{WORKER}/heartbeat"),
            json!({"session_id":SESSION,"report":report}),
            200,
        )
        .await;
}

async fn healthy(worker: Api<'_>, available: bool) {
    beat(
        worker,
        json!({"memory_available_mib":8192,"memory_total_mib":8192,
        "executor_health":{(EXECUTOR):{"healthy":available,"observed_at":chrono::Utc::now()}}}),
    )
    .await;
}

async fn commands(worker: Api<'_>) -> Value {
    worker
        .post(
            &format!("{WORKER}/commands/claim"),
            json!({"session_id":SESSION}),
            200,
        )
        .await["commands"]
        .clone()
}

async fn claim(worker: Api<'_>) -> Value {
    healthy(worker, true).await;
    let entries = commands(worker).await;
    assert!(
        !list(&entries).is_empty(),
        "healthy worker did not claim a queued task"
    );
    entries[0].clone()
}

async fn report(worker: Api<'_>, command: &Value, mut body: Value) {
    body["session_id"] = json!(SESSION);
    body["fence"] = command["fence"].clone();
    worker
        .post(
            &format!("/attempts/{}/report", text(&command["attempt_id"])),
            body,
            200,
        )
        .await;
}

async fn stop(worker: Api<'_>, command: &Value, retryable: bool) {
    report(
        worker,
        command,
        json!({"status":"failed","stopped":true,
        "result":{"retryable":retryable,"code":"TEST_TRANSIENT"}}),
    )
    .await;
}

async fn enqueue(api: Api<'_>, name: &str) -> String {
    let task = api
        .submit(
            "/tasks",
            &json!({"protocol_version":1,"app_task_id":name,
        "executor":{"id":EXECUTOR,"contract_version":"1","task_type":"protocol.test"},
        "parameters":{"owner_id":"test-owner"},"inputs":[]}),
            202,
            name,
        )
        .await;
    format!("/tasks/{}", text(&task["task_id"]))
}

async fn reason(api: Api<'_>, task: &str, expected: &str) {
    assert_eq!(api.get(task).await["wait_reasons"], json!([expected]));
}

async fn remove(api: Api<'_>, task: &str, status: u16) {
    api.check(Method::DELETE, task, None, status, None).await;
}

async fn linked_retry(
    admin: Api<'_>,
    other: Api<'_>,
    worker: Api<'_>,
    router: Api<'_>,
    backend: Api<'_>,
    proof: &str,
) {
    let task = enqueue(other, "retry-proof").await;
    let task_id = task.trim_start_matches("/tasks/");
    reason(admin, &task, "WAIT_NODE_OFFLINE").await;
    admin
        .post("/nodes/protocol-node/drain", json!({"draining":true}), 200)
        .await;
    reason(admin, &task, "WAIT_NODE_DRAINING").await;
    admin
        .post("/nodes/protocol-node/drain", json!({"draining":false}), 200)
        .await;
    healthy(worker, false).await;
    let assert_health = |nodes: &Value, value: &str| {
        assert_eq!(
            list(nodes).iter().find(|node| node["id"] == NODE).unwrap()["health_state"],
            value
        );
    };
    assert_health(&admin.get("/nodes").await, "degraded");
    reason(admin, &task, "WAIT_EXECUTOR_UNHEALTHY").await;
    assert!(list(&commands(worker).await).is_empty());
    beat(worker,json!({"observed_at":chrono::Utc::now()-chrono::TimeDelta::minutes(1),"memory_available_mib":512})).await;
    reason(admin, &task, "WAIT_TELEMETRY_STALE").await;
    assert!(list(&commands(worker).await).is_empty());
    let command = claim(worker).await;
    remove(other, &task, 409).await;
    let queued = enqueue(other, "capacity-proof").await;
    reason(admin, &queued, "WAIT_CAPACITY").await;
    other
        .post(&format!("{queued}/cancel"), json!({}), 200)
        .await;
    remove(other, &queued, 200).await;

    report(
        worker,
        &command,
        json!({"status":"running","stopped":false,
        "progress":{"percent":0.5},"stage":"decode","message":"segment 2/4"}),
    )
    .await;
    let delegation = json!({"task_id":task_id,"executor_id":INFER,"owner_id":"test-owner",
        "upstream_url":UPSTREAM,"model_id":MODEL,"execution_token":proof});
    router
        .submit(
            "/delegations/verify",
            &with(&delegation, "owner_id", json!("wrong-owner")),
            403,
            "wrong-owner",
        )
        .await;
    router
        .submit(
            "/delegations/verify",
            &with(&delegation, "upstream_url", json!("http://127.0.0.1:1")),
            403,
            "wrong-url",
        )
        .await;
    let linked = router
        .submit("/delegations/verify", &delegation, 200, "linked-child")
        .await;
    let id = text(&linked["permit_id"]);
    let path = format!("/permits/{id}");
    assert_eq!(
        router
            .submit("/delegations/verify", &delegation, 200, "linked-child")
            .await["permit_id"],
        id
    );
    router
        .submit(
            "/delegations/verify",
            &with(
                &delegation,
                "execution_token",
                json!(crate::fixture_secret()),
            ),
            409,
            "linked-child",
        )
        .await;
    let verify = json!({"executor_id":INFER,"upstream_url":UPSTREAM,"model_id":MODEL,"execution_token":proof,
        "execution_id":"nested-backend-execution","claim":true});
    backend
        .post(&format!("{path}/verify"), verify.clone(), 200)
        .await;
    backend
        .post(&format!("{path}/verify"), verify.clone(), 409)
        .await;
    router
        .submit("/delegations/verify", &delegation, 429, "over-budget")
        .await;
    assert!(list(&other.get("/permits").await["items"]).is_empty());
    assert!(
        list(&router.get("/permits").await["items"])
            .iter()
            .any(|permit| permit["permit_id"] == id && permit["model_id"] == MODEL)
    );
    let progress = json!({"percent":0.5,"stage":"decode","message":"segment 2/4"});
    assert_eq!(admin.get(&task).await["progress"], progress);
    let events = other.get("/events").await;
    let progress_event = list(&events["items"])
        .iter()
        .find(|event| event["task_id"] == task_id && event["progress"] == progress)
        .expect("durable progress snapshot");
    stop(worker, &command, true).await;
    assert_eq!(admin.get(&task).await["status"], "retry_wait");
    assert!(
        list(&admin.get("/reservations").await)
            .iter()
            .any(|row| row["task_id"] == task_id && row["state"] == "suspect")
    );
    router.post(&format!("{path}/renew"), json!({}), 409).await;
    backend
        .post(
            &format!("{path}/verify"),
            with(&verify, "claim", json!(false)),
            404,
        )
        .await;
    healthy(worker, true).await;
    assert!(list(&commands(worker).await).is_empty());
    router
        .post(
            &format!("{path}/release"),
            json!({"stopped":true,"evidence":"fixture_child_stopped"}),
            200,
        )
        .await;
    until_state(admin, &task, "queued", 15).await;
    assert!(list(&admin.get("/reservations").await).is_empty());
    let events = other.get("/events").await;
    assert_eq!(
        list(&events["items"])
            .iter()
            .find(|event| event["cursor"] == progress_event["cursor"])
            .unwrap()["progress"],
        progress
    );
    let second = claim(worker).await;
    assert_eq!(second["fence"], 2);
    stop(worker, &second, false).await;
    for _ in 0..2 {
        other
            .submit(
                &format!("{task}/retry"),
                &json!({}),
                200,
                "manual-retry-once",
            )
            .await;
    }
    let third = claim(worker).await;
    assert_eq!(third["fence"], 3);
    stop(worker, &third, true).await;
    assert_eq!(admin.get(&task).await["status"], "failed");
    assert_eq!(list(&other.get(&format!("{task}/attempts")).await).len(), 3);
    remove(other, &task, 200).await;
    other.check(Method::GET, &task, None, 404, None).await;
    println!(
        "Queue blockers, delegated capacity, event snapshots, retries, fences and soft deletion passed."
    );
}

async fn recovering(admin: Api<'_>, other: Api<'_>, worker: Api<'_>, db: &str) {
    let lost = enqueue(other, "lease-proof").await;
    let command = claim(worker).await;
    let queued = enqueue(other, "held-proof").await;
    let id = lost.trim_start_matches("/tasks/");
    docker(&[
        "exec",
        db,
        "psql",
        "-U",
        "postgres",
        "-d",
        "test",
        "-c",
        &format!(
            "UPDATE vrs_nodes SET heartbeat=now()-interval '1 minute' WHERE id='{NODE}'; UPDATE vrs_reservations SET lease_until=now()-interval '1 second' WHERE task='{id}'"
        ),
    ]);
    until_state(admin, &lost, "recovering", 15).await;
    assert!(
        list(&admin.get("/reservations").await)
            .iter()
            .any(|row| row["task_id"] == id && row["state"] == "suspect")
    );
    reason(admin, &queued, "WAIT_NODE_OFFLINE").await;
    assert!(
        list(&admin.get("/nodes").await)
            .iter()
            .any(|node| node["id"] == NODE && node["health_state"] == "unavailable")
    );
    healthy(worker, true).await;
    assert_eq!(commands(worker).await[0]["task_id"], id);
    reason(admin, &queued, "WAIT_CAPACITY").await;
    stop(worker, &command, false).await;
    let next = claim(worker).await;
    assert_eq!(next["task_id"], queued.trim_start_matches("/tasks/"));
    stop(worker, &next, false).await;
    remove(other, &lost, 200).await;
    remove(other, &queued, 200).await;
    println!("Expired worker lease retained the suspect reservation until stop was reported.");
}

async fn bridge(
    admin: Api<'_>,
    other: Api<'_>,
    worker: Api<'_>,
    router: Api<'_>,
    backend: Api<'_>,
    proof: &str,
) {
    let permit = json!({"executor_id":INFER,"upstream_url":UPSTREAM,"model_id":MODEL});
    beat(worker,json!({"observed_at":chrono::Utc::now(),"memory_available_mib":2048,"memory_total_mib":8192})).await;
    router
        .submit("/permits", &permit, 429, "host-headroom")
        .await;
    beat(
        worker,
        json!({"observed_at":chrono::Utc::now(),"memory_available_mib":8192,"memory_total_mib":8192,
        "cpu_used_percent":95}),
    )
    .await;
    router
        .submit("/permits", &permit, 429, "cpu-pressure")
        .await;
    healthy(worker, true).await;
    let acquired = router
        .submit(
            "/permits",
            &with(&permit, "execution_token", json!(proof)),
            200,
            "backend-proof",
        )
        .await;
    let path = format!("/permits/{}", text(&acquired["permit_id"]));
    let verify = format!("{path}/verify");
    let mut check = permit.clone();
    check["execution_token"] = json!(proof);
    check["execution_id"] = json!("backend-execution-1");
    check["claim"] = json!(true);
    other.post(&verify, check.clone(), 403).await;
    backend
        .post(
            &verify,
            with(&check, "execution_token", json!(crate::fixture_secret())),
            403,
        )
        .await;
    backend
        .post(&verify, with(&check, "model_id", json!("wrong-model")), 403)
        .await;
    backend.post(&verify, check.clone(), 200).await;
    backend.post(&verify, check.clone(), 409).await;
    check["claim"] = json!(false);
    backend.post(&verify, check.clone(), 200).await;
    backend
        .post(&verify, with(&check, "execution_id", json!("replay")), 403)
        .await;
    let release = json!({"stopped":true,"evidence":"fixture_backend_confirmed_stopped"});
    backend
        .post(&format!("{path}/release"), release.clone(), 404)
        .await;
    router.post(&format!("{path}/release"), release, 200).await;
    backend.post(&verify, check, 409).await;
    let held = router.submit("/permits", &permit, 200, "bridge").await;
    let task = enqueue(other, "handoff-proof").await;
    let id = task.trim_start_matches("/tasks/");
    let delegate = format!("/permits/{}/delegate", text(&held["permit_id"]));
    router
        .post(&delegate, json!({"task_id":id,"app_task_id":"wrong"}), 403)
        .await;
    reason(admin, &task, "WAIT_CAPACITY").await;
    router
        .post(
            &delegate,
            json!({"task_id":id,"app_task_id":"handoff-proof"}),
            200,
        )
        .await;
    let command = claim(worker).await;
    assert_eq!(command["task_id"], id);
    report(
        worker,
        &command,
        json!({"status":"succeeded","stopped":true,"result":{}}),
    )
    .await;
    remove(other, &task, 200).await;
    println!("Resource pressure, authenticated permit proofs and durable handoff passed.");
}

pub(crate) async fn exercise(
    admin: Api<'_>,
    other: Api<'_>,
    worker: Api<'_>,
    router: Api<'_>,
    backend: Api<'_>,
    proof: &str,
    db: &str,
) {
    linked_retry(admin, other, worker, router, backend, proof).await;
    recovering(admin, other, worker, db).await;
    bridge(admin, other, worker, router, backend, proof).await;
}
