use super::*;

const LIFE: &str = "/api/v1/model-lifecycle";
const REPOSITORY: &str = "hf://fixture/weights";
const MANAGED_ALIAS: &str = "v-scheduler-ollama-qa";

async fn model(s: &Scenario, id: &str) -> Value {
    let value = s.api(Method::GET, LIFE, None).await.expect(200).value;
    value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["model_id"] == id)
        .unwrap()
        .clone()
}

pub async fn links(s: &Scenario) {
    let ollama = model(s, "ollama://chat:latest").await;
    assert_eq!(ollama["deployments"][0]["configured_callable"], true);
    let repo = model(s, REPOSITORY).await;
    assert_eq!(repo["blockers"], json!(["NO_LINKED_GATEWAY_SERVICE"]));
    assert_eq!(repo["selected_files"], json!(["weights.gguf"]));
    let base = s.peer.replace(":11434", ":11535");
    let service = json!({"service_id":"external-fixture","name":"External fixture","kind":"openai_compatible",
        "base_url":base,"gateway_url":base,"api_contract":{"health_path":"/api/version","models_path":"/v1/models"},
        "metadata":{"model_bindings":{(QA):REPOSITORY}}});
    s.api(
        Method::POST,
        &format!("{HUB}/inference-services/register"),
        Some(service),
    )
    .await
    .expect(200);
    let registration = json!({"service_id":"external-fixture","name":"External fixture",
        "base_url":format!("{base}/v1"),"protocol":"chat_completions","model":QA,
        "model_kind":"chat","endpoints":["chat/completions"],"visibility":"public"});
    s.api(Method::POST, "/api/v1/registrations", Some(registration))
        .await
        .expect(200);
    let repo = model(s, REPOSITORY).await;
    assert!(
        repo["deployments"][0]["blockers"]
            .as_array()
            .unwrap()
            .contains(&json!("SCHEDULER_BINDING_PENDING"))
    );
}

async fn drain(s: &Scenario, value: bool) {
    s.request(
        &s.origin,
        &s.admin,
        Method::POST,
        "/api/v1/nodes/local/drain",
        Some(json!({"draining":value})),
        None,
    )
    .await
    .expect(200);
}

pub async fn proof_and_restart(s: &Scenario) {
    s.residency(30).await;
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    let before = s.stats().await["calls"].clone();
    s.request(
        &s.peer,
        "",
        Method::POST,
        "/proof-mode",
        Some(json!({"valid":false})),
        None,
    )
    .await
    .expect(200);
    s.set_available(2047).await;
    s.chat(
        OTHER,
        false,
        "hello",
        Inference::Wait {
            id: "unconfirmed-switch",
            priority: "interactive",
        },
        None,
    )
    .await
    .expect(429);
    assert_eq!(s.stats().await["calls"], before);
    assert!(s.permit_count("state='suspect'").await >= 1);
    s.request(
        &s.peer,
        "",
        Method::POST,
        "/proof-mode",
        Some(json!({"valid":true})),
        None,
    )
    .await
    .expect(200);
    s.set_available(12_288).await;
    until("unconfirmed stop recovered", || async {
        s.permit_count("state<>'released'").await == 0
    })
    .await;
    s.chat(OTHER, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    drain(s, true).await;
    let unavailable = model(s, "ollama://chat:latest").await;
    assert!(
        unavailable["deployments"][0]["blockers"]
            .as_array()
            .unwrap()
            .contains(&json!("EXECUTION_NODE_UNAVAILABLE"))
    );
    drain(s, false).await;
    s.api(Method::PUT, RESIDENCY, Some(json!({"idle_seconds":-1})))
        .await
        .expect(422);
    s.request(&s.gateway, "bob", Method::GET, RESIDENCY, None, None)
        .await
        .expect(403);
    s.residency(2).await;
    until("idle model released before restart", || async {
        s.permit_count("state<>'released'").await == 0
    })
    .await;
    docker(&["restart", &s.controller]);
    wait_status(&s.client, &format!("{}/health", s.origin), None, 200).await;
    wait_status(
        &s.client,
        &format!("{}{RESIDENCY}", s.gateway),
        Some(&s.gateway_key),
        200,
    )
    .await;
    assert_eq!(
        s.api(Method::GET, RESIDENCY, None).await.expect(200).value["idle_seconds"],
        2
    );
    until("built-in catalog after restart", || async {
        s.has_builtin_models().await
    })
    .await;
    let base = format!("{HUB}/inference-services/{MANAGED_ALIAS}/models");
    let warmed = s
        .api(
            Method::POST,
            &format!("{base}/start"),
            Some(json!({"model":QA})),
        )
        .await
        .expect(200)
        .value;
    assert_eq!(warmed["managed"], true);
    assert_eq!(warmed["confirmed"], true);
    let stopped = s
        .api(
            Method::POST,
            &format!("{base}/stop"),
            Some(json!({"model":QA})),
        )
        .await
        .expect(200)
        .value;
    assert_eq!(stopped["confirmed"], true);
    assert_eq!(s.permit_count("state<>'released'").await, 0);
}

pub async fn mutations(s: &Scenario) {
    s.residency(30).await;
    let path = format!("{HUB}/models?model_id=ollama%3A%2F%2Fchat%3Alatest");
    let assert_busy = async {
        until("active model prevents deletion", || async {
            s.stats().await["active"] == 1
        })
        .await;
        s.api(Method::DELETE, &path, None).await.expect(409);
        assert_eq!(s.stats().await["mutations"], json!([]));
    };
    let (response, ()) = tokio::join!(
        s.chat(QA, false, "hold", Inference::Immediate, None),
        assert_busy
    );
    response.expect(200);
    let update = s
        .api(
            Method::POST,
            &format!("{HUB}/models/pull"),
            Some(json!({
        "source":"ollama","model_id":"ollama://chat:latest","force":true})),
        )
        .await
        .expect(200)
        .value;
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(409);
    let path_check = format!("{HUB}/tasks/detail/{}", update["task_id"].as_str().unwrap());
    until("weight task ready", || async {
        s.api(Method::GET, &path_check, None).await.value["phase"] == "READY"
    })
    .await;
    assert!(
        s.stats().await["mutations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|mutation| mutation["active"] == 0 && mutation["loaded"] == json!([]))
    );
    until("updated weight admitted", || async {
        s.chat(QA, false, "hello", Inference::Immediate, None)
            .await
            .status
            == 200
    })
    .await;
    assert_eq!(s.permit_count("state='suspect'").await, 0);
    s.api(Method::DELETE, &path, None).await.expect(200);
    assert_eq!(s.permit_count("state<>'released'").await, 0);
    let models = s
        .api(Method::GET, "/v1/models", None)
        .await
        .expect(200)
        .value;
    assert!(models["data"].as_array().unwrap().iter().all(|entry| {
        !entry["id"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/chat:latest")
    }));
}
