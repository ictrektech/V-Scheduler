// ML Server exposes inference, but no native scheduler adapter. The gateway
// owns the permit, including completion tracking for video jobs.
use super::*;

const ML: Application = Application {
    slug: "ml-server",
    id: "com.ictrek.ml-server",
    origin: "http://ml-server:3003",
    upstream: "app-ml-server",
    discovery: "/openapi.json",
    asynchronous: true,
    native_permit_only: false,
};

fn plan(node: &str, ids: &[String], cost: &Resources, token: &str) -> Value {
    let owner = "v-scheduler.app-gateway.ml-server";
    let mut models = json!({});
    let mut executors = vec![];
    let mut permits = vec![];
    for model in ids {
        let fingerprint = json!([ML.origin, node, model, cost]);
        let digest = format!("{:x}", Sha256::digest(fingerprint.to_string().as_bytes()));
        let id = format!("app-gateway-ml-server-{}", &digest[..24]);
        models[format!("{}/{model}", ML.upstream)] = json!({
            "executor_id":id, "upstream_url":ML.origin, "mode":"permit",
            "completion":if model=="video-structure" {"asynchronous"} else {"synchronous"},
            "max_input_bytes":33554432
        });
        executors.push(
            json!({"id":id,"app_id":owner,"node_id":node,"contract_version":"1",
            "task_type":"model.infer","resources":cost,"upstream_urls":[ML.origin],
            "placements":[],"retry_mode":"none","max_attempts":1}),
        );
        permits.push(id);
    }
    json!({"executors":executors,"principals":[{"app_id":owner,"token":token,"permit_executors":permits}],
        "gateway":{"url":CONTROLLER,"token":token,"require_model_policy":true,"models":models}})
}

pub(super) async fn reconcile(shared: &SharedApp, client: &reqwest::Client) -> anyhow::Result<()> {
    let root = ollama::directory();
    if std::env::var("V_ROUTER_SCHEDULER_CONFIG").is_ok_and(|s| !s.is_empty())
        || root.join("scheduler.local.json").exists()
    {
        return Ok(());
    }
    let Ok(response) = client.get(format!("{}/", ML.origin)).send().await else {
        return Ok(());
    };
    let info = bounded_json(response).await?;
    ensure!(
        info["service"] == "immich-ml-server" && info["status"] == "running",
        "ML Server unavailable"
    );
    installation(client, ML).await?;
    let spec = bounded_json(
        client
            .get(format!("{}{}", ML.origin, ML.discovery))
            .send()
            .await?,
    )
    .await?;
    let ids = crate::router::ml_model_ids(&spec);
    ensure!(!ids.is_empty(), "no ML Server models");
    let _guard = shared.config.management_lock.lock().await;
    let a = App::from_ref(shared);
    let node = a
        .config
        .local_agent
        .as_ref()
        .and_then(|v| v["node_id"].as_str())
        .context("missing local node")?;
    let budget = ollama::node_budget(&a, node).await?;
    // Initial reservation, not a measured footprint. Serialize on the node;
    // resource overrides are applied by the permit handler at admission.
    let cost = ollama::default_cost(
        &budget.capacity,
        &budget.baseline,
        &budget.reserve,
        &budget.report,
        1536 << 20,
    )?;
    let path = root.join("app-bindings/ml-server.json");
    let old = if path.try_exists()? {
        Some(read_private(&path)?)
    } else {
        None
    };
    let token = match &old {
        Some(value) => value["token"]
            .as_str()
            .filter(|v| v.len() >= 32)
            .context("invalid ML binding")?
            .to_owned(),
        None => format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
    };
    let state = plan(node, &ids, &cost, &token);
    if old.as_ref() != Some(&state["gateway"]) {
        persist(&a, ML, &state, None).await?;
        save_private(&path, &state["gateway"])?;
    }
    Ok(())
}

#[test]
fn discovered_models_get_scoped_permits() {
    let ids = crate::router::ml_model_ids(
        &json!({"paths":{"/predict":{},"/api/v1/video/structure":{},"/api/v1/video/structure/tasks/{task_id}":{}}}),
    );
    let state = plan("local", &ids, &Resources::default(), "test");
    assert_eq!(ids.len(), 6);
    for model in ids {
        let policy = &state["gateway"]["models"][format!("app-ml-server/{model}")];
        assert_eq!(policy["mode"], "permit");
        assert!(
            state["principals"][0]["permit_executors"]
                .as_array()
                .unwrap()
                .contains(&policy["executor_id"])
        );
    }
}
