mod backups;
mod migrations;
mod allocations;
mod scheduling;
mod integrations;
mod inference_queue;
mod app_bindings;
mod gateway_identity;
mod management;
mod managed_nodes;
mod model_budget;
mod compute_catalog;
pub(crate) use compute_catalog::prepare_image_catalog_config;
mod backend_deployments;
mod backend_transfers;
mod backend_models;
mod compute_agents;
mod deployment_policy;
mod modelinfer_discovery;
mod modelinfer_migration;
mod modelinfer_runtime;
mod ollama;
pub(crate) mod ollama_nodes;
mod vsub_bindings;
mod status;
use crate::model::*;
use anyhow::{Context, ensure};
use axum::extract::FromRef;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgPoolOptions};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::Arc};
use tower_http::services::ServeDir;
use uuid::Uuid;
#[derive(Clone)]
struct App {
    db: PgPool,
    config: Arc<Config>,
    voice_config: crate::voice::Runtime,
}
#[derive(Clone)]
struct SharedApp {
    app: App,
    config: crate::voice::Runtime,
}
impl FromRef<SharedApp> for App {
    fn from_ref(shared: &SharedApp) -> Self {
        Self {
            db: shared.app.db.clone(),
            config: shared.config.snapshot(),
            voice_config: shared.config.clone(),
        }
    }
}
struct Error(StatusCode, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        crate::contract::failure(self.0, self.1, self.1, false)
    }
}
type Api<T> = Result<T, Error>;
fn envelope(data: Value, code: &str) -> Value {
    crate::contract::envelope(data, code, code)
}
fn ok(v: Value) -> Json<Value> {
    Json(envelope(v, "OK"))
}
fn invalid() -> Error {
    Error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_REQUEST")
}
fn unavailable(_: sqlx::Error) -> Error {
    Error(StatusCode::SERVICE_UNAVAILABLE, "TEMPORARILY_UNAVAILABLE")
}
async fn auth(a: &App, h: &HeaderMap) -> Api<Principal> {
    let token =
        crate::identity::bearer(h).ok_or(Error(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED"))?;
    let digest = Sha256::digest(token.as_bytes());
    if let Some(p) = a
        .config
        .principals
        .iter()
        .find(|p| Sha256::digest(p.token.as_bytes()) == digest)
    {
        if p.role == "worker" {
            let enabled: Option<bool> =
                sqlx::query_scalar("SELECT management_enabled FROM vrs_nodes WHERE id=$1")
                    .bind(&p.node_id)
                    .fetch_optional(&a.db)
                    .await
                    .map_err(unavailable)?;
            if enabled == Some(false) {
                return Err(Error(StatusCode::UNAUTHORIZED, "CREDENTIAL_REVOKED"));
            }
        }
        return Ok(p.clone());
    }
    if let Some(p) = management::authenticate(a, token).await? {
        return Ok(p);
    }
    crate::identity::verify(h).await.map_err(|status| {
        Error(
            status,
            if status == StatusCode::FORBIDDEN {
                "FORBIDDEN"
            } else {
                "UNAUTHENTICATED"
            },
        )
    })
}
fn require(p: &Principal, role: &str) -> Api<()> {
    if p.role == role || p.role == "admin" {
        Ok(())
    } else {
        Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"))
    }
}
fn worker(p: &Principal, node: &str) -> Api<()> {
    if p.role == "worker" && p.node_id == node {
        Ok(())
    } else {
        Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"))
    }
}
fn visible(p: &Principal, app: &str) -> bool {
    p.role == "admin" || (p.role == "submitter" && p.app_id == app)
}
fn voice_admission(a: &App, executor: &str) -> Api<()> {
    if (executor.starts_with("v-voice.auto.") || executor.starts_with("v-scheduler.voice."))
        && !a
            .voice_config
            .snapshot()
            .executors
            .iter()
            .any(|entry| entry.id == executor)
    {
        return Err(Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "APPLICATION_BINDING_UNAVAILABLE",
        ));
    }
    Ok(())
}
fn timestamp_fresh(value: &Value, seconds: i64) -> bool {
    value
        .as_str()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| {
            (0..seconds).contains(&(Utc::now() - at.with_timezone(&Utc)).num_seconds())
        })
}
fn report_fresh(report: &Value) -> bool {
    report["observed_at"].is_null() || timestamp_fresh(&report["observed_at"], 30)
}
fn probe_ready(report: &Value, executor: &str) -> bool {
    if executor.starts_with(backend_models::EXECUTOR_PREFIX) {
        return report["application_backend_dispatch"] == true;
    }
    if (executor.starts_with("v-voice.auto.") || executor.starts_with("v-scheduler.voice."))
        && report["executor_health"][executor].is_null()
    {
        return false;
    }
    report["executor_health"][executor].is_null()
        || (report["executor_health"][executor]["healthy"] == true
            && timestamp_fresh(&report["executor_health"][executor]["observed_at"], 15))
}
fn node_state(view: &Value) -> &'static str {
    if view["management_enabled"] == false {
        return "revoked";
    }
    if view["managed"] == false {
        return "observing";
    }
    if view["draining"] == true {
        return "draining";
    }
    let fresh = timestamp_fresh(&view["heartbeat"], 12);
    if !fresh {
        return "unavailable";
    }
    let report = &view["report"];
    let degraded_probe = report["executor_health"]
        .as_object()
        .is_some_and(|probes| probes.iter().any(|(id, _)| !probe_ready(report, id)));
    let gpu_unknown = view["capacities"]["gpu_slots"].as_i64().unwrap_or(0) > 0
        && !report["gpus"]
            .as_array()
            .and_then(|g| g.first())
            .is_some_and(|g| g["memory_type"] == "unified" || g["memory_type"] == "dedicated");
    if degraded_probe
        || gpu_unknown
        || !report_fresh(report)
        || view["vos_metrics"]["fresh"] == false
    {
        "degraded"
    } else {
        "ready"
    }
}
fn wait_reason(node: &Value, used: &Resources, executor: Option<&Executor>) -> &'static str {
    if node["draining"] == true {
        return "WAIT_NODE_DRAINING";
    }
    let fresh = timestamp_fresh(&node["heartbeat"], 12);
    if !fresh {
        return "WAIT_NODE_OFFLINE";
    }
    if !report_fresh(&node["report"]) {
        return "WAIT_TELEMETRY_STALE";
    }
    let Some(executor) = executor else {
        return "WAIT_EXECUTOR_UNAVAILABLE";
    };
    if !probe_ready(&node["report"], &executor.id) {
        return "WAIT_EXECUTOR_UNHEALTHY";
    }
    let capacity: Resources =
        serde_json::from_value(node["capacities"].clone()).unwrap_or_default();
    let mut committed = used.clone();
    committed.add(
        &serde_json::from_value::<Resources>(node["resident_baseline"].clone()).unwrap_or_default(),
    );
    if !executor.resources.fits(&committed, &capacity) {
        return "WAIT_CAPACITY";
    }
    let reserve =
        serde_json::from_value::<Resources>(node["safety_reserve"].clone()).unwrap_or_default();
    if !executor
        .resources
        .fits_guarded(&committed, &node["report"], &reserve)
    {
        return "WAIT_OBSERVED_PRESSURE";
    }
    "WAIT_PRIOR_EXECUTION"
}
fn task_value(r: &sqlx::postgres::PgRow) -> Value {
    let status: String = r.get("status");
    let body: Value = r.get("body");
    let policy = &body["_scheduler_policy"];
    let can_retry = status == "failed"
        && policy["retry_mode"] == "idempotent"
        && r.get::<i64, _>("fence") < policy["max_attempts"].as_i64().unwrap_or(1);
    json!({"task_id":r.get::<String,_>("id"),"app_task_id":body["app_task_id"],"executor_id":body["executor"]["id"],"scheduling":body["scheduling"],"preemption":body["_scheduler_preemption"],"can_retry":can_retry,"attempt_count":r.get::<i64,_>("fence"),"app_id":r.get::<String,_>("app"),"status":status,"version":r.get::<i64,_>("version"),"attempt_id":r.get::<Option<String>,_>("attempt"),"node_id":r.get::<Option<String>,_>("node"),"fence":r.get::<i64,_>("fence"),"progress":r.get::<Value,_>("progress"),"result":r.get::<Value,_>("result"),"created_at":r.get::<DateTime<Utc>,_>("created_at"),"wait_reasons":if status=="queued" {json!(["WAIT_RESOURCE_OR_NODE"])} else if status=="retry_wait" {json!(["WAIT_RETRY_BACKOFF"])} else {json!([])}})
}
async fn task_values(a: &App, rows: &[sqlx::postgres::PgRow]) -> Api<Vec<Value>> {
    let mut values: Vec<Value> = rows.iter().map(task_value).collect();
    if !rows
        .iter()
        .any(|r| r.get::<String, _>("status") == "queued")
    {
        return Ok(values);
    }
    let nodes = sqlx::query("SELECT id,capacities,resident_baseline,safety_reserve,report,heartbeat,draining FROM vrs_nodes").fetch_all(&a.db).await.map_err(unavailable)?;
    let mut node_map = HashMap::new();
    for node in nodes {
        let id: String = node.get("id");
        node_map.insert(id, json!({"capacities":node.get::<Value,_>("capacities"),"resident_baseline":node.get::<Value,_>("resident_baseline"),"safety_reserve":node.get::<Value,_>("safety_reserve"),"report":node.get::<Value,_>("report"),"heartbeat":node.get::<Option<DateTime<Utc>>,_>("heartbeat"),"draining":node.get::<bool,_>("draining")}));
    }
    let reservations = sqlx::query("SELECT node,resources FROM vrs_reservations WHERE state<>'released' UNION ALL SELECT node,resources FROM vrs_permits WHERE state<>'released' UNION ALL SELECT x.node_id AS node,x.resources FROM vrs_permit_placements x JOIN vrs_permits p ON p.id=x.permit_id WHERE p.state<>'released'").fetch_all(&a.db).await.map_err(unavailable)?;
    let mut used = HashMap::<String, Resources>::new();
    for row in reservations {
        let resources: Resources =
            serde_json::from_value(row.get("resources")).map_err(|_| invalid())?;
        used.entry(row.get("node")).or_default().add(&resources);
    }
    for (row, value) in rows.iter().zip(&mut values) {
        if row.get::<String, _>("status") != "queued" {
            continue;
        }
        let Some(node_id) = row.get::<Option<String>, _>("node") else {
            continue;
        };
        let Some(node) = node_map.get(&node_id) else {
            continue;
        };
        let executor_id = value["executor_id"].as_str().unwrap_or_default();
        let executor = a
            .config
            .executors
            .iter()
            .find(|e| e.node_id == node_id && e.id == executor_id);
        value["wait_reasons"] = json!([wait_reason(
            node,
            used.get(&node_id).unwrap_or(&Resources::default()),
            executor
        )]);
    }
    Ok(values)
}
async fn event(tx: &mut Transaction<'_, Postgres>, id: &str) -> Api<()> {
    sqlx::query("INSERT INTO vrs_events(task,app,status,version,progress) SELECT id,app,status,version,progress FROM vrs_tasks WHERE id=$1").bind(id).execute(&mut **tx).await.map_err(unavailable)?;
    Ok(())
}
async fn expire(a: &App) -> Api<()> {
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let rows=sqlx::query("UPDATE vrs_tasks t SET status='recovering',version=version+1,updated_at=now() FROM vrs_reservations r WHERE r.task=t.id AND r.state IN ('held','active') AND r.lease_until<now() AND t.status IN ('assigned','running','cancelling') RETURNING t.id").fetch_all(&mut *tx).await.map_err(unavailable)?;
    sqlx::query("UPDATE vrs_reservations SET state='suspect' WHERE state IN ('held','active') AND lease_until<now()").execute(&mut *tx).await.map_err(unavailable)?;
    for r in rows {
        event(&mut tx, &r.get::<String, _>("id")).await?;
    }
    sqlx::query(
        "UPDATE vrs_permits p SET state='suspect' WHERE p.state='active' AND (p.lease_until<now() OR (EXISTS(SELECT 1 FROM vrs_permit_placements x WHERE x.permit_id=p.id) AND EXISTS(SELECT 1 FROM vrs_nodes n WHERE (n.id=p.node OR EXISTS(SELECT 1 FROM vrs_permit_placements x WHERE x.permit_id=p.id AND x.node_id=n.id)) AND (n.heartbeat IS NULL OR n.heartbeat<now()-interval '12 seconds'))))",
    )
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    sqlx::query("UPDATE vrs_reservations r SET state='released' WHERE state<>'released' AND EXISTS(SELECT 1 FROM vrs_attempts a WHERE a.id=r.attempt AND a.stopped_at IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM vrs_permits p WHERE p.parent_attempt=r.attempt AND p.state<>'released')").execute(&mut *tx).await.map_err(unavailable)?;
    for row in sqlx::query("UPDATE vrs_tasks t SET status='failed',result=jsonb_build_object('reason','DEPENDENCY_FAILED'),version=version+1,updated_at=now()
        WHERE t.group_id IS NOT NULL AND t.status='queued' AND EXISTS(SELECT 1 FROM vrs_tasks p WHERE p.group_id=t.group_id
        AND p.status IN ('failed','cancelled') AND (t.body->'_depends_on') ? p.business_task_id) RETURNING t.id")
        .fetch_all(&mut *tx).await.map_err(unavailable)? {
        event(&mut tx,&row.get::<String,_>("id")).await?;
    }
    let ready=sqlx::query("SELECT id,node,body FROM vrs_tasks t WHERE status='retry_wait' AND retry_at<=now() AND NOT EXISTS(SELECT 1 FROM vrs_reservations r WHERE r.task=t.id AND r.state<>'released') ORDER BY retry_at LIMIT 64 FOR UPDATE SKIP LOCKED").fetch_all(&mut *tx).await.map_err(unavailable)?;
    for row in ready {
        let id:String=row.get("id");
        let body:Value=row.get("body");
        let mut node:String=row.get("node");
        if let Some(e)=a.config.executors.iter().find(|e|e.id==body["executor"]["id"] && !e.candidate_nodes.is_empty()){
            let inputs:Vec<String>=serde_json::from_value(body["input_nodes"].clone()).unwrap_or_default();
            match select_node(&mut tx,e,&inputs,Some(&node)).await {
                Ok(target)=>node=target,
                Err(Error(_, "WAIT_RESOURCE_OR_NODE"|"INPUT_NOT_REACHABLE"))=>{
                    sqlx::query("UPDATE vrs_tasks SET retry_at=now()+interval '5 seconds' WHERE id=$1").bind(&id).execute(&mut *tx).await.map_err(unavailable)?;
                    continue;
                }
                Err(e)=>return Err(e)
            }
        }
        sqlx::query("UPDATE vrs_tasks SET status='queued',node=$2,version=version+1,updated_at=now() WHERE id=$1").bind(&id).bind(node).execute(&mut *tx).await.map_err(unavailable)?;
        event(&mut tx, &id).await?;
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(())
}
pub async fn serve(
    path: PathBuf,
    url: String,
    listen: String,
    ui: Option<PathBuf>,
    gateway: Option<&crate::router::Runtime>,
    managed_database: bool,
) -> anyhow::Result<()> {
    let socket = tokio::net::TcpListener::bind(&listen).await?;
    let db = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect(&url)
        .await
        .context("database connection failed")?;
    if managed_database {
        // Commit provisioning before the controller writes any application data.
        crate::bootstrap::finish(&path, &url)?;
    }
    let embedded = crate::local::prepare(&path, &listen).await?;
    let config: Config = serde_json::from_slice(&std::fs::read(&path)?)?;
    let runtime = crate::voice::Runtime::restore(&path, config)?;
    let config = runtime.snapshot();
    ensure!(
        !config.principals.is_empty(),
        "at least one principal is required"
    );
    for p in &config.principals {
        ensure!(
            p.token.len() >= 32 && !p.token.contains("REPLACE"),
            "principal token must be at least 32 characters and non-placeholder"
        );
        ensure!(
            ["admin", "submitter", "worker"].contains(&p.role.as_str()),
            "invalid role"
        );
    }
    for n in &config.nodes {
        ensure!(n.capacities.valid(), "invalid capacity");
        ensure!(
            n.resident_baseline
                .fits(&Resources::default(), &n.capacities),
            "resident baseline exceeds node capacity"
        );
        ensure!((1..=32).contains(&n.execution_lanes),"invalid execution lanes");
        ensure!(n.safety_reserve.valid(), "invalid system safety reserve");
    }
    for e in &config.executors {
        ensure!(
            e.resources.cpu_millicores > 0 && e.resources.memory_mib > 0,
            "compute executor requires nonzero CPU and host-memory budgets"
        );
        ensure!(
            e.resources.gpu_memory_mib == 0 || e.resources.gpu_slots > 0,
            "GPU memory budget requires a GPU slot"
        );
        ensure!(
            (1..=10).contains(&e.max_attempts),
            "max_attempts must be 1..10"
        );
        ensure!(
            ["", "none", "idempotent"].contains(&e.retry_mode.as_str()),
            "invalid retry policy"
        );
        ensure!(
            e.valid_placements() && e.valid_cv_options(),
            "invalid distributed inference placements"
        );
        for part in &e.placements {
            let node = config
                .nodes
                .iter()
                .find(|node| node.id == part.node_id)
                .context("unknown placement node")?;
            ensure!(
                part.resources
                    .fits(&node.resident_baseline, &node.capacities),
                "placement exceeds node capacity"
            );
        }
        let n = config
            .nodes
            .iter()
            .find(|n| n.id == e.node_id)
            .context("unknown executor node")?;
        ensure!(
            e.resources.fits(&n.resident_baseline, &n.capacities),
            "executor exceeds node capacity"
        );
    }
    for p in &config.principals {
        for executor in &p.delegated_executors {
            ensure!(
                p.role == "submitter" && config.executors.iter().any(|e| e.id == *executor),
                "invalid delegated executor approval"
            );
        }
    }
    migrations::run(&db).await?;
    for n in &config.nodes {
        sqlx::query("INSERT INTO vrs_nodes(id,capacities,resident_baseline,safety_reserve,execution_lanes) VALUES($1,$2,$3,$4,$5) ON CONFLICT(id) DO UPDATE SET capacities=excluded.capacities,resident_baseline=excluded.resident_baseline,safety_reserve=excluded.safety_reserve,execution_lanes=excluded.execution_lanes").bind(&n.id).bind(json!(n.capacities)).bind(json!(n.resident_baseline)).bind(json!(n.safety_reserve)).bind(n.execution_lanes.max(1)).execute(&db).await?;
    }
    runtime.restore_management(management::load(&db).await?)?;
    let config = runtime.snapshot();
    let a = App {
        db,
        config,
        voice_config: runtime.clone(),
    };
    crate::vos::spawn(a.db.clone(), a.config.clone())?;
    crate::local::start(embedded);
    let shared = SharedApp {
        app: a.clone(),
        config: runtime.clone(),
    };
    app_bindings::start(shared.clone(), path.clone());
    gateway_identity::start(path.clone());
    vsub_bindings::start(shared.clone(), path.clone());
    crate::voice::start(path, runtime, a.db.clone());
    ollama::start(shared.clone());
    modelinfer_discovery::start();
    integrations::controls::start_loop(shared.clone());
    backend_deployments::run(a.db.clone());
    compute_agents::run(a.clone());
    ollama_nodes::run(a.db.clone());
    let ticker_state = shared.clone();
    tokio::spawn(async move {
        loop {
            let ticker = App::from_ref(&ticker_state);
            let _ = expire(&ticker).await;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
    let api = Router::<SharedApp>::new()
        .route("/setup", get(|| async { crate::bootstrap::status(true, None) }))
        .route("/discovery", get(discovery))
        .route(
            "/openapi.json",
            get(|| async {
                Json(
                    serde_json::from_str::<Value>(include_str!("../../api/openapi-v1.json"))
                        .expect("validated OpenAPI"),
                )
            }),
        )
        .route("/integrations", get(integrations::list).post(integrations::register).delete(integrations::unregister))
        .route("/integrations/heartbeat", post(integrations::heartbeat))
        .route("/integrations/executions", post(integrations::controls::start_execution))
        .route("/permits/{id}/stop", post(integrations::request_stop))
        .route("/permits/{id}/stopped", post(integrations::stopped))
        .route("/backups", get(backups::index).post(backups::start))
        .route("/backups/{id}", get(backups::download).put(backups::chunk).delete(backups::remove))
        .route("/management", get(management::overview))
        .route("/node-sources/modelinfer/{id}", post(management::source_settings))
        .route("/node-sources/modelinfer/{id}/control", post(management::source_control))
        .route("/ollama-nodes", get(ollama_nodes::list))
        .route("/ollama-nodes/{id}", get(ollama_nodes::status).put(ollama_nodes::deploy).delete(ollama_nodes::remove))
        .route("/ollama-nodes/{id}/transfers", get(ollama_nodes::transfers::list).post(ollama_nodes::transfers::enqueue))
        .route("/ollama-nodes/{id}/transfers/{job_id}/retry", post(ollama_nodes::transfers::retry))
        .route("/ollama-nodes/{id}/models", get(ollama_nodes::management).delete(ollama_nodes::management))
        .route("/ollama-nodes/{id}/models/files", get(ollama_nodes::management))
        .route("/ollama-nodes/{id}/models/update", post(ollama_nodes::management))
        .route("/ollama-nodes/{id}/models/check-update", post(ollama_nodes::management))
        .route("/ollama-nodes/{id}/downloads", get(ollama_nodes::management).post(ollama_nodes::management))
        .route("/ollama-nodes/{id}/downloads/{task_id}", get(ollama_nodes::management))
        .route("/ollama-nodes/{id}/runtime", get(ollama_nodes::management))
        .route("/ollama-nodes/{id}/ocr", post(ollama_nodes::ocr))
        .route("/ollama-nodes/{id}/runtime/{role}/{action}", post(ollama_nodes::management))
        .route("/managed-nodes", get(managed_nodes::forward).post(managed_nodes::forward))
        .route("/managed-nodes/{id}", axum::routing::put(managed_nodes::forward).delete(managed_nodes::forward))
        .route("/managed-nodes/model-hub-check", post(managed_nodes::forward))
        .route("/managed-nodes/{id}/model-hub-check", post(managed_nodes::forward))
        .route("/managed-nodes/{id}/rescan", post(managed_nodes::forward))
        .route("/managed-nodes/{id}/runtime", post(managed_nodes::forward))
        .route("/backend-deployment-access", get(backend_deployments::list_access))
        .route("/backend-deployment-access/{app_id}", get(backend_deployments::get_access).put(backend_deployments::set_access))
        .route("/deployment-policies", get(deployment_policy::list).put(deployment_policy::edit))
        .route("/deployment-policies/{id}/history", get(deployment_policy::history))
        .route("/backend-deployments", get(backend_deployments::list).post(backend_deployments::create))
        .route("/backend-deployments/{id}", get(backend_deployments::detail).delete(backend_deployments::remove))
        .route("/backend-deployments/{id}/start", post(backend_deployments::start))
        .route("/backend-deployments/{id}/stop", post(backend_deployments::stop))
        .route("/backend-deployments/{id}/models", get(backend_models::list).post(backend_models::register))
        .route("/backend-deployments/{id}/models/{model_id}", axum::routing::delete(backend_models::remove))
        .route("/backend-deployments/{id}/model-hub", get(backend_transfers::model_hub))
        .route("/backend-deployments/{id}/model-hub/downloads", get(backend_transfers::target_downloads).post(backend_transfers::target_download))
        .route("/backend-deployments/{id}/model-hub/models", get(backend_transfers::target_models))
        .route("/backend-deployments/{id}/model-hub/models/{model_id}/manifest", get(backend_transfers::local_manifest))
        .route("/backend-deployments/{id}/executions/{attempt_id}/{action}", post(backend_models::execute))
        .route(
            "/backend-deployments/{id}/executions/{attempt_id}/inputs/reference",
            axum::routing::put(backend_models::reference)
                .layer(axum::extract::DefaultBodyLimit::max(backend_transfers::wire::MAX_CHUNK_BYTES)),
        )
        .route("/backend-deployments/{id}/executions/{attempt_id}/outputs/{file_id}", get(backend_models::output))
        .route("/workers/{id}/application-executions/{attempt_id}/{action}", post(backend_models::dispatch))
        .route("/backend-deployments/{id}/transfers", post(backend_transfers::create))
        .route("/backend-deployments/{id}/transfers/{transfer_id}", get(backend_transfers::read))
        .route(
            "/backend-deployments/{id}/transfers/{transfer_id}/files/{file_id}",
            axum::routing::put(backend_transfers::write)
                .layer(axum::extract::DefaultBodyLimit::max(backend_transfers::wire::MAX_CHUNK_BYTES)),
        )
        .route("/backend-deployments/{id}/transfers/{transfer_id}/complete", post(backend_transfers::complete))
        .route("/compute-profiles", get(compute_catalog::list_profiles).post(compute_catalog::register_profile))
        .route("/inference/images", get(compute_catalog::list_images).post(compute_catalog::register_image))
        .route("/inference/images/catalog", get(compute_catalog::live_images))
        .route("/inference/images/nodes/{id}", post(compute_catalog::node_images))
        .route("/inference/migration/preview", get(modelinfer_migration::preview))
        .route("/inference/migration/import", post(modelinfer_migration::import))
        .route("/inference/runtime/health", get(modelinfer_runtime::health))
        .route("/inference/runtime/service-health", get(modelinfer_runtime::service_health))
        .route(
            "/inference/runtime/{*path}",
            get(modelinfer_runtime::forward)
                .post(modelinfer_runtime::forward)
                .put(modelinfer_runtime::forward)
                .delete(modelinfer_runtime::forward),
        )
        .route(
            "/cluster/runtime/{*path}",
            get(modelinfer_runtime::cluster)
                .post(modelinfer_runtime::cluster)
                .put(modelinfer_runtime::cluster)
                .delete(modelinfer_runtime::cluster),
        )
        .route(
            "/image-hub/runtime/{*path}",
            get(modelinfer_runtime::image_hub)
                .post(modelinfer_runtime::image_hub)
                .put(modelinfer_runtime::image_hub)
                .delete(modelinfer_runtime::image_hub),
        )
        .route("/model-budgets", get(model_budget::list))
        .route("/model-budgets/calibrate", post(model_budget::calibrate))
        .route("/model-budgets/restore", post(model_budget::restore))
        .route("/enrollments", post(management::enrollment))
        .route("/enrollments/{id}/revoke", post(management::revoke_enrollment))
        .route("/workers/register", post(management::register))
        .route("/workers/{id}/executors", post(management::propose_executors))
        .route("/service-identities", post(management::create_identity))
        .route("/service-identities/{id}/revoke", post(management::revoke_identity))
        .route("/executors/{id}", post(management::update_executor))
        .route("/nodes/{id}", post(management::update_node))
        .route("/nodes/{id}/approve", post(management::approve_node))
        .route("/nodes/{id}/revoke", post(management::revoke_node))
        .route("/executors", get(executors))
        .route("/statistics", get(statistics))
        .route("/tasks", post(submit).get(tasks))
        .route("/tasks/status", post(status::report).get(status::list))
        .route("/tasks/status/{id}", get(status::get))
        .route("/tasks/{id}", get(detail).delete(delete_task))
        .route("/tasks/{id}/retry", post(retry_task))
        .route("/tasks/{id}/attempts", get(attempts))
        .route("/tasks/{id}/events", get(task_events))
        .route("/tasks/{id}/cancel", post(cancel))
        .route("/events", get(events))
        .route("/permits", post(permit_acquire).get(permits))
        .route("/inference-waiters", post(inference_queue::update))
        .route("/permits/wait", post(inference_queue::acquire))
        .route("/permits/{id}/renew", post(permit_renew))
        .route("/permits/{id}/reuse-resident", post(permit_reuse_resident))
        .route("/permits/{id}/park-resident", post(permit_park_resident))
        .route("/permits/inspect", post(permit_inspect))
        .route("/permits/{id}/verify", post(permit_verify))
        .route("/permits/{id}/release", post(permit_release))
        .route("/permits/{id}/delegate", post(permit_delegate))
        .route("/permits/{id}/confirm-stopped", post(permit_confirm))
        .route("/delegations/verify", post(delegation_verify))
        .route("/nodes", get(nodes))
        .route("/nodes/{id}/drain", post(drain))
        .route("/reservations", get(reservations))
        .route("/workers/{id}/heartbeat", post(heartbeat))
        .route("/workers/{id}/resources", get(worker_resources))
        .route("/workers/{id}/commands/claim", post(claim))
        .route("/attempts/{id}/renew", post(renew))
        .route("/attempts/{id}/report", post(report));
    let mut router = Router::new()
        .route("/health", get(|| async { Json(json!({"status":"ok"})) }))
        .nest("/api/v1", api.clone())
        .nest("/scheduler/api/v1", api)
        .layer(axum::extract::DefaultBodyLimit::max(262144))
        .with_state(shared);
    if let Some(path) = ui.as_ref() {
        if let Some(parent) = path.parent() {
            router = router.nest_service(
                "/inference/",
                ServeDir::new(parent.join("inference-ui")).append_index_html_on_directories(true),
            );
        }
        if crate::image_hub_runtime::enabled()
            && let Some(parent) = path.parent()
        {
            let directory = parent.join("image-hub-ui");
            let script = directory.join("image-hub.sh");
            router = router.route("/image-hub/image-hub.sh", get(move |uri, headers| {
                let script = script.clone();
                async move { crate::image_hub_client::bootstrap(&script, uri, headers).await }
            }));
            router = router.nest_service(
                "/image-hub/",
                ServeDir::new(directory).append_index_html_on_directories(true),
            );
        }
        router = router.fallback_service(ServeDir::new(path));
    }
    let router = router.layer(axum::middleware::from_fn(crate::contract::normalize_errors));
    if let Some(gateway) = gateway {
        gateway.set_controller(router.clone(), true);
    }
    eprintln!("V-Scheduler controller listening on {listen}");
    axum::serve(socket, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
async fn discovery() -> Json<Value> {
    ok(
        json!({"protocol_version":1,"implementation_version":"0.1.0","features":["native-admission-queue-v1","shared-native-runtime-lane-v1","priority-scheduling-v1","cooperative-preemption-v1","admin-force-admission-v1","application-lifecycle-v1","cooperative-model-stop","dialogue-residency-v1","tasks","idempotency","reservations","events","static-executors","dynamic-enrollment","node-management","modelinfer-discovery","vos-app-source-metrics","source-budget-planning","multi-node-permits","executor-approval","service-identities","agent-image-studio","permits","backend-permit-verification","permit-history","statistics","permit-release-times","interactive-inference-queue","managed-ollama-residency","model-service-linkage","task-timeline","delegated-permits","safety-headroom","retry","manual-delete","attempt-history","cv-status-v1","task-shards-v1","continuous-tasks-v1"],"unsupported":["artifacts","ha","vos-remote-control"],"authentication":"scoped-bearer","max_body_bytes":262144,"openapi_url":"openapi.json"}),
    )
}
async fn executors(State(a): State<App>, h: HeaderMap) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    Ok(ok(json!(
        a.config
            .executors
            .iter()
            .filter(|e| visible(&p, &e.app_id))
            .collect::<Vec<_>>()
    )))
}
/// 动态选址：在执行器声明的候选节点中按硬约束、排队深度与剩余容量择一。
/// 硬约束不满足时给出等待原因，不猜测归属，也不静默改用主节点。
async fn select_node(tx: &mut Transaction<'_, Postgres>, e: &Executor, inputs:&[String], avoid:Option<&str>) -> Api<String> {
    let mut candidates=e.candidates();
    if !inputs.is_empty() {
        candidates.retain(|id|inputs.contains(id));
        if candidates.is_empty(){return Err(Error(StatusCode::UNPROCESSABLE_ENTITY,"INPUT_NOT_REACHABLE"));}
    }
    if e.candidate_nodes.is_empty() {
        sqlx::query("SELECT id FROM vrs_nodes WHERE id=$1 FOR UPDATE")
            .bind(&e.node_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(unavailable)?;
        return Ok(e.node_id.clone());
    }
    let rows = sqlx::query(
        "SELECT id,capacities,resident_baseline,safety_reserve,report,management_enabled,draining,
                heartbeat>now()-interval '12 seconds' AS fresh
         FROM vrs_nodes WHERE id=ANY($1) ORDER BY id FOR UPDATE",
    )
    .bind(&candidates)
    .fetch_all(&mut **tx)
    .await
    .map_err(unavailable)?;
    // 各节点当前的待处理任务数：排队与在途都要计入，否则新任务会全部堆到同一个节点。
    let pending: HashMap<String, i64> = sqlx::query(
        "SELECT node,count(*) AS total FROM vrs_tasks
         WHERE node=ANY($1) AND status IN ('queued','assigned','running','cancelling','recovering')
         GROUP BY node",
    )
    .bind(&candidates)
    .fetch_all(&mut **tx)
    .await
    .map_err(unavailable)?
    .into_iter()
    .map(|row| (row.get::<String, _>("node"), row.get::<i64, _>("total")))
    .collect();
    let mut best: Option<(String, i64, i64, f64)> = None;
    for row in &rows {
        let id = row.get::<String, _>("id");
        if !row.get::<bool, _>("management_enabled") || row.get::<bool, _>("draining") {
            continue;
        }
        if !row.get::<Option<bool>, _>("fresh").unwrap_or(false) {
            continue;
        }
        let report: Value = row.get("report");
        if !report_fresh(&report) || !probe_ready(&report,&e.id) || report["executor_health"][&e.id].is_null() {
            continue;
        }
        let capacity: Resources =
            serde_json::from_value(row.get("capacities")).map_err(|_| invalid())?;
        let mut used: Resources =
            serde_json::from_value(row.get("resident_baseline")).map_err(|_| invalid())?;
        used.add(&serde_json::from_value(row.get("safety_reserve")).map_err(|_|invalid())?);
        for reservation in sqlx::query(allocations::RESOURCES_SQL)
            .bind(&id)
            .fetch_all(&mut **tx)
            .await
            .map_err(unavailable)?
        {
            used.add(&serde_json::from_value(reservation.get("resources")).map_err(|_| invalid())?);
        }
        if !e.resources.fits(&used, &capacity) {
            continue;
        }
        // 剩余资源最贴近需求，其次压力更低，最后用节点 ID 确定性打破平局。
        let slack = capacity
            .memory_mib
            .saturating_sub(used.memory_mib)
            .saturating_sub(e.resources.memory_mib);
        let pressure = report["cpu_used_percent"].as_f64().unwrap_or(0.0);
        let depth = pending.get(&id).copied().unwrap_or(0);
        best = match best {
            None => Some((id, depth, slack, pressure)),
            Some(current) => {
                // 排队深度最浅的节点优先，其次剩余容量更充裕的节点，再次节点压力，
                // 最后用节点 ID 确定性打破平局。
                let better = if (avoid==Some(id.as_str())) != (avoid==Some(current.0.as_str())) {
                    avoid!=Some(id.as_str())
                } else if depth != current.1 {
                    depth < current.1
                } else if slack != current.2 {
                    slack > current.2
                } else if pressure != current.3 {
                    pressure < current.3
                } else {
                    id < current.0
                };
                if better {
                    Some((id, depth, slack, pressure))
                } else {
                    Some(current)
                }
            }
        };
    }
    best.map(|(id, _, _, _)| id)
        .ok_or(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_RESOURCE_OR_NODE"))
}

/// 离线分片：一个业务批次展开为多个可独立排队的子任务，父批次只做聚合视图。
async fn submit_shards(
    _a: &App,
    p: &Principal,
    body: &TaskSubmit,
    e: &Executor,
    key: &str,
    mut tx: Transaction<'_, Postgres>,
) -> Api<Response> {
    let algorithm_id = body.algorithm_id.clone().unwrap_or_default();
    let hash=format!("{:x}",Sha256::digest(serde_json::to_vec(body).map_err(|_|invalid())?));
    if let Some(row)=sqlx::query("SELECT id,request_hash,idem FROM vrs_task_groups WHERE app=$1 AND (idem=$2 OR (algorithm_id=$3 AND business_task_id=$4))")
        .bind(&p.app_id).bind(key).bind(&algorithm_id).bind(&body.app_task_id)
        .fetch_optional(&mut *tx).await.map_err(unavailable)? {
        if row.get::<String,_>("request_hash")!=hash || row.get::<String,_>("idem")!=key {
            return Err(Error(StatusCode::CONFLICT,"IDEMPOTENCY_CONFLICT"));
        }
        let group:String=row.get("id");
        let rows=sqlx::query("SELECT * FROM vrs_tasks WHERE group_id=$1 ORDER BY shard_index").bind(&group).fetch_all(&mut *tx).await.map_err(unavailable)?;
        return Ok((StatusCode::ACCEPTED,ok(json!({"group_id":group,"task_id":group,"algorithm_id":algorithm_id,"shard_count":rows.len(),"shards":rows.iter().map(task_value).collect::<Vec<_>>()}))).into_response());
    }
    let group_id=Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO vrs_task_groups(id,app,algorithm_id,business_task_id,shard_count,request_hash,idem) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(&group_id).bind(&p.app_id).bind(&algorithm_id).bind(&body.app_task_id).bind(body.shards.len() as i64).bind(hash).bind(key)
        .execute(&mut *tx).await.map_err(unavailable)?;
    let mut shards: Vec<Value> = Vec::new();
    for (index, shard) in body.shards.iter().enumerate() {
        let node_id = select_node(&mut tx, e,&body.input_nodes,None).await?;
        let mut value = json!(body);
        value["parameters"] = shard.parameters.clone();
        value["_depends_on"]=json!(shard.depends_on);
        value["app_task_id"]=json!(shard.business_task_id);
        value["_scheduler_policy"] =
            json!({"retry_mode": e.retry_mode, "max_attempts": e.max_attempts});
        value["_scheduler_shard"] = json!({"index": index, "group": group_id});
        if let Some(object) = value.as_object_mut() {
            object.remove("shards");
        }
        let hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&value).map_err(|_| invalid())?)
        );
        let id = Uuid::new_v4().to_string();
        let row = sqlx::query(
            "INSERT INTO vrs_tasks(id,app,idem,hash,body,node,group_id,shard_index,algorithm_id,business_task_id)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             ON CONFLICT(app,idem) DO NOTHING RETURNING *",
        )
        .bind(&id)
        .bind(&p.app_id)
        .bind(format!("{group_id}#{index}"))
        .bind(&hash)
        .bind(&value)
        .bind(&node_id)
        .bind(&group_id)
        .bind(index as i64)
        .bind(&algorithm_id)
        .bind(&shard.business_task_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if let Some(row) = row {
            event(&mut tx, &row.get::<String, _>("id")).await?;
            shards.push(task_value(&row));
        }
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM vrs_tasks WHERE app=$1 AND status IN ('queued','assigned','running','cancelling','recovering')",
    )
    .bind(&p.app_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if count > 1000 {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "QUOTA_EXCEEDED"));
    }
    tx.commit().await.map_err(unavailable)?;
    Ok((
        StatusCode::ACCEPTED,
        ok(json!({
            "group_id": group_id,
            "task_id": group_id,
            "algorithm_id": algorithm_id,
            "shard_count": body.shards.len(),
            "shards": shards,
        })),
    )
        .into_response())
}
async fn submit(State(a): State<App>, h: HeaderMap, Json(body): Json<TaskSubmit>) -> Api<Response> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let key = h
        .get("idempotency-key")
        .and_then(|x| x.to_str().ok())
        .ok_or(invalid())?;
    if key.is_empty()
        || key.len() > 256
        || body.idempotency_key.as_ref().is_some_and(|v| v != key)
        || body.protocol_version != 1
        || body.app_task_id.is_empty()
        || !body.parameters.is_object()
        || !body.inputs.is_empty()
        || body.input_nodes.len()>64 || body.input_nodes.iter().any(|n|n.is_empty()||n.len()>128)
        || (body.continuous && !body.shards.is_empty())
    {
        return Err(invalid());
    }
    if !body.shards.is_empty() {
        if body.shards.len() > 64 {
            return Err(invalid());
        }
        let mut seen: HashSet<String> = HashSet::new();
        for shard in &body.shards {
            if shard.business_task_id.is_empty()
                || shard.business_task_id.len() > 256
                || !shard.parameters.is_object()
                || shard.depends_on.len()>64
                || shard.depends_on.iter().any(|dep|!seen.contains(dep))
                || !seen.insert(shard.business_task_id.clone())
            {
                return Err(invalid());
            }
        }
    }
    let e = a
        .config
        .executors
        .iter()
        .find(|e| {
            e.id == body.executor.id
                && e.contract_version == body.executor.contract_version
                && e.task_type == body.executor.task_type
                && e.app_id == p.app_id
        })
        .ok_or(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"))?;
    if e.task_type == "model.infer" {
        return Err(invalid());
    }
    if body.continuous && (e.retry_mode!="idempotent" || e.max_attempts<2 || e.heartbeat_interval_seconds<1) {
        return Err(Error(StatusCode::UNPROCESSABLE_ENTITY,"STREAM_RESTART_NOT_SUPPORTED"));
    }
    if body.scheduling.preemptible && (e.retry_mode != "idempotent" || e.max_attempts < 2) {
        return Err(Error(StatusCode::UNPROCESSABLE_ENTITY, "EXECUTOR_RESTART_NOT_SUPPORTED"));
    }
    backend_models::check_task_parameters(e, &body.parameters)?;
    voice_admission(&a, &e.id)?;
    let mut value = json!(body);
    let hash = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&value).map_err(|_| invalid())?)
    );
    value["_scheduler_policy"] = json!({"retry_mode":e.retry_mode,"max_attempts":e.max_attempts});
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(&p.app_id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    let id = Uuid::new_v4().to_string();
    // 动态选址：执行器声明候选节点时按硬约束与压力择一，否则绑定主节点。
    let force_actor = scheduling::authorize(&a, &p, &h, &body.scheduling).await?;
    management::admit(&mut tx, e, &p).await?;
    integrations::admit(&mut tx,e).await?;
    backend_models::admit(&mut tx, e).await?;
    if !body.shards.is_empty() {
        return submit_shards(&a, &p, &body, e, key, tx).await;
    }
    let node_id = select_node(&mut tx, e,&body.input_nodes,None).await?;
    let insert=sqlx::query("INSERT INTO vrs_tasks(id,app,idem,hash,body,node,business_task_id,algorithm_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(app,idem) DO NOTHING RETURNING *").bind(&id).bind(&p.app_id).bind(key).bind(&hash).bind(value).bind(&node_id).bind(&body.app_task_id).bind(body.algorithm_id.as_deref().unwrap_or("")).fetch_optional(&mut *tx).await.map_err(unavailable)?;
    let fresh = insert.is_some();
    if fresh {
        if let Some(operator) = &force_actor {
            management::audit(&mut tx, operator, "scheduling.force", &id).await?;
        }
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM vrs_tasks WHERE app=$1 AND status IN ('queued','assigned','running','cancelling','recovering')").bind(&p.app_id).fetch_one(&mut *tx).await.map_err(unavailable)?;
        if count > 1000 {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "QUOTA_EXCEEDED"));
        }
    }
    let row = if let Some(r) = insert {
        event(&mut tx, &id).await?;
        r
    } else {
        let r = sqlx::query("SELECT * FROM vrs_tasks WHERE app=$1 AND idem=$2")
            .bind(&p.app_id)
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if r.get::<Option<DateTime<Utc>>, _>("deleted_at").is_some() {
            return Err(Error(StatusCode::CONFLICT, "TASK_DELETED"));
        }
        if r.get::<String, _>("hash") != hash {
            return Err(Error(StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT"));
        }
        r
    };
    tx.commit().await.map_err(unavailable)?;
    Ok((
        if fresh {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        ok(task_value(&row)),
    )
        .into_response())
}
#[derive(Deserialize, Default)]
struct Page {
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}
fn page(q: &Page) -> Api<(i64, i64)> {
    let offset = q
        .cursor
        .as_deref()
        .unwrap_or("0")
        .parse::<i64>()
        .map_err(|_| invalid())?;
    let limit = q.limit.unwrap_or(50);
    if offset < 0 || !(1..=200).contains(&limit) {
        return Err(invalid());
    }
    Ok((offset, limit))
}
async fn tasks(State(a): State<App>, h: HeaderMap, Query(q): Query<Page>) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let (offset, limit) = page(&q)?;
    let rs=sqlx::query("SELECT * FROM vrs_tasks WHERE deleted_at IS NULL AND ($1 OR app=$2) ORDER BY created_at DESC,id LIMIT $3 OFFSET $4").bind(p.role=="admin").bind(&p.app_id).bind(limit).bind(offset).fetch_all(&a.db).await.map_err(unavailable)?;
    let items = task_values(&a, &rs).await?;
    Ok(ok(
        json!({"items":items,"next_cursor":if rs.len()==limit as usize{Some((offset+limit).to_string())}else{None}}),
    ))
}
async fn get_task(a: &App, p: &Principal, id: &str) -> Api<sqlx::postgres::PgRow> {
    let r = sqlx::query("SELECT * FROM vrs_tasks WHERE id=$1 AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(&a.db)
        .await
        .map_err(unavailable)?
        .ok_or(Error(StatusCode::NOT_FOUND, "NOT_FOUND"))?;
    if !visible(p, &r.get::<String, _>("app")) {
        return Err(Error(StatusCode::NOT_FOUND, "NOT_FOUND"));
    }
    Ok(r)
}
async fn detail(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let row = get_task(&a, &p, &id).await?;
    Ok(ok(task_values(&a, &[row]).await?.remove(0)))
}
async fn cancel(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    get_task(&a, &p, &id).await?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let r=sqlx::query("UPDATE vrs_tasks SET body=body-'_scheduler_preemption',status=CASE WHEN status IN ('queued','retry_wait') THEN 'cancelled' ELSE 'cancelling' END,version=version+1,updated_at=now() WHERE id=$1 AND status IN ('queued','retry_wait','assigned','running','recovering','cancelling') RETURNING *").bind(&id).fetch_optional(&mut *tx).await.map_err(unavailable)?;
    if r.is_some() {
        event(&mut tx, &id).await?;
    }
    tx.commit().await.map_err(unavailable)?;
    let row = get_task(&a, &p, &id).await?;
    Ok(ok(task_values(&a, &[row]).await?.remove(0)))
}
async fn events(State(a): State<App>, h: HeaderMap, Query(q): Query<Page>) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let (c, l) = page(&q)?;
    let rs=sqlx::query("SELECT cursor,task,status,version,progress FROM vrs_events WHERE cursor>$1 AND ($2 OR app=$3) ORDER BY cursor LIMIT $4").bind(c).bind(p.role=="admin").bind(&p.app_id).bind(l).fetch_all(&a.db).await.map_err(unavailable)?;
    let cursor = rs.last().map(|r| r.get::<i64, _>("cursor")).unwrap_or(c);
    Ok(ok(
        json!({"items":rs.iter().map(|r|json!({"cursor":r.get::<i64,_>("cursor"),"task_id":r.get::<String,_>("task"),"status":r.get::<String,_>("status"),"version":r.get::<i64,_>("version"),"progress":r.get::<Value,_>("progress")})).collect::<Vec<_>>(),"next_cursor":cursor.to_string()}),
    ))
}
async fn task_events(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Page>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    get_task(&a, &p, &id).await?;
    let (before, limit) = page(&q)?;
    let rows = sqlx::query("SELECT cursor,status,version,progress,created_at FROM vrs_events WHERE task=$1 AND ($2=0 OR cursor<$2) ORDER BY cursor DESC LIMIT $3")
        .bind(&id).bind(before).bind(limit).fetch_all(&a.db).await.map_err(unavailable)?;
    let next = if rows.len() == limit as usize {
        rows.last().map(|r| r.get::<i64, _>("cursor").to_string())
    } else {
        None
    };
    Ok(ok(
        json!({"items":rows.iter().map(|r|json!({"cursor":r.get::<i64,_>("cursor"),"task_id":id,"status":r.get::<String,_>("status"),"version":r.get::<i64,_>("version"),"progress":r.get::<Value,_>("progress"),"created_at":r.get::<DateTime<Utc>,_>("created_at")})).collect::<Vec<_>>(),"next_cursor":next}),
    ))
}
async fn nodes(State(a): State<App>, h: HeaderMap) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "admin")?;
    if p.app_id == "vos-administrator" {
        if a.config.vos_cluster.is_none() {
            tokio::join!(
                crate::vos::refresh_platform_inventory(&a.db, &h),
                crate::modelinfer::refresh(&a.db, &h)
            );
        } else {
            crate::modelinfer::refresh(&a.db, &h).await;
        }
    }
    let rs = sqlx::query("SELECT * FROM vrs_nodes ORDER BY id")
        .fetch_all(&a.db)
        .await
        .map_err(unavailable)?;
    let mut views: Vec<Value> = rs.iter().map(|r|json!({"id":r.get::<String,_>("id"),"capacities":r.get::<Value,_>("capacities"),"resident_baseline":r.get::<Value,_>("resident_baseline"),"safety_reserve":r.get::<Value,_>("safety_reserve"),"report":r.get::<Value,_>("report"),"management_enabled":r.get::<bool,_>("management_enabled"),"draining":r.get::<bool,_>("draining"),"heartbeat":r.get::<Option<DateTime<Utc>>,_>("heartbeat")})).collect();
    crate::vos::decorate(&a.db, &a.config, &mut views)
        .await
        .map_err(unavailable)?;
    crate::modelinfer::decorate(&a.db, &a.config, &mut views)
        .await
        .map_err(unavailable)?;
    management::decorate(&a, &mut views).await?;
    for view in &mut views {
        if a.config.local_agent.as_ref().and_then(|agent| agent["node_id"].as_str())
            .is_some_and(|id| view["id"] == id)
        {
            view["primary"] = json!(true);
        }
        view["health_state"] = json!(node_state(view));
        let reserve: Resources =
            serde_json::from_value(view["safety_reserve"].clone()).unwrap_or_default();
        view["effective_safety_reserve"] = json!(reserve.safety_floor(&view["report"]));
    }
    Ok(ok(json!(views)))
}
async fn reservations(State(a): State<App>, h: HeaderMap) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "admin")?;
    let rs =
        sqlx::query("SELECT attempt,task,node,resources,state,lease_until,created_at FROM vrs_reservations WHERE state<>'released' UNION ALL SELECT id AS attempt, 'permit:' || id AS task,node,resources,state,lease_until,created_at FROM vrs_permits WHERE state<>'released' UNION ALL SELECT p.id AS attempt,'permit:' || p.id AS task,x.node_id AS node,x.resources,p.state,p.lease_until,p.created_at FROM vrs_permit_placements x JOIN vrs_permits p ON p.id=x.permit_id WHERE p.state<>'released' ORDER BY created_at")
            .fetch_all(&a.db)
            .await
            .map_err(unavailable)?;
    Ok(ok(json!(rs.iter().map(|r|json!({"attempt_id":r.get::<String,_>("attempt"),"task_id":r.get::<String,_>("task"),"node_id":r.get::<String,_>("node"),"resources":r.get::<Value,_>("resources"),"state":r.get::<String,_>("state"),"lease_until":r.get::<DateTime<Utc>,_>("lease_until")})).collect::<Vec<_>>())))
}
async fn drain(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "admin")?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let d = body
        .get("draining")
        .and_then(Value::as_bool)
        .ok_or(invalid())?;
    let changed =
        sqlx::query("UPDATE vrs_nodes SET draining=$2 WHERE id=$1 AND management_enabled=true")
            .bind(&id)
            .bind(d)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?
            .rows_affected();
    if changed == 0 {
        return Err(Error(StatusCode::CONFLICT, "NODE_NOT_APPROVED"));
    }
    management::audit(
        &mut tx,
        &p,
        if d { "node.draining" } else { "node.resumed" },
        &id,
    )
    .await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!({"draining":d})))
}
async fn worker_resources(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    if p.role != "admin" {
        worker(&p, &id)?;
    }
    let query = format!(
        "SELECT capacities,resident_baseline,safety_reserve,report,heartbeat,draining,
         ARRAY({}) AS reservations FROM vrs_nodes WHERE id=$1 AND management_enabled",
        allocations::RESOURCES_SQL
    );
    let row = sqlx::query(&query).bind(&id).fetch_optional(&a.db).await
        .map_err(unavailable)?.ok_or(Error(StatusCode::NOT_FOUND, "NODE_NOT_APPROVED"))?;
    let capacity: Resources = serde_json::from_value(row.get("capacities")).map_err(|_| invalid())?;
    let baseline: Resources = serde_json::from_value(row.get("resident_baseline")).map_err(|_| invalid())?;
    let reserve: Resources = serde_json::from_value(row.get("safety_reserve")).map_err(|_| invalid())?;
    let mut reserved = Resources::default();
    for value in row.get::<Vec<Value>, _>("reservations") {
        reserved.add(&serde_json::from_value(value).map_err(|_| invalid())?);
    }
    let mut committed = baseline.clone();
    committed.add(&reserved);
    let remaining = Resources {
        cpu_millicores: capacity.cpu_millicores.saturating_sub(committed.cpu_millicores).max(0),
        memory_mib: capacity.memory_mib.saturating_sub(committed.memory_mib).max(0),
        gpu_slots: capacity.gpu_slots.saturating_sub(committed.gpu_slots).max(0),
        gpu_memory_mib: capacity.gpu_memory_mib.saturating_sub(committed.gpu_memory_mib).max(0),
        codec_slots: capacity.codec_slots.saturating_sub(committed.codec_slots).max(0),
        npu_slots: capacity.npu_slots.saturating_sub(committed.npu_slots).max(0),
        input_bandwidth_mbps: capacity
            .input_bandwidth_mbps
            .saturating_sub(committed.input_bandwidth_mbps)
            .max(0),
    };
    let report: Value = row.get("report");
    let heartbeat: Option<DateTime<Utc>> = row.get("heartbeat");
    let fresh = timestamp_fresh(&json!(heartbeat), 12) && timestamp_fresh(&report["observed_at"], 30);
    Ok(ok(json!({
        "node_id":id, "capacities":capacity, "resident_baseline":baseline, "reserved":reserved,
        "remaining_budget":remaining, "effective_safety_reserve":reserve.safety_floor(&report),
        "heartbeat":heartbeat, "draining":row.get::<bool,_>("draining"), "telemetry_fresh":fresh,
        "report":if fresh { report } else { Value::Null }
    })))
}

#[derive(Deserialize)]
struct Heartbeat {
    session_id: String,
    report: Value,
}
async fn heartbeat(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Heartbeat>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    worker(&p, &id)?;
    let changed=sqlx::query("UPDATE vrs_nodes SET heartbeat=now(),session=$2,report=$3 WHERE id=$1 AND (session IS NULL OR session=$2)").bind(&id).bind(b.session_id).bind(&b.report).execute(&a.db).await.map_err(unavailable)?.rows_affected();
    if changed == 0 {
        return Err(Error(StatusCode::CONFLICT, "WORKER_SESSION_CONFLICT"));
    }
    if a.config.local_agent.as_ref().is_some_and(|local| {
        local["node_id"].as_str() == Some(id.as_str()) && local["automatic_capacity"] == true
    }) {
        if let Some(resources) = crate::local::capacity(&b.report) {
            sqlx::query("UPDATE vrs_nodes SET capacities=$2 WHERE id=$1")
                .bind(&id)
                .bind(json!(resources))
                .execute(&a.db)
                .await
                .map_err(unavailable)?;
        }
    }
    Ok(ok(json!({"lease_seconds":30})))
}
#[derive(Deserialize)]
struct Session {
    session_id: String,
    #[serde(default)]
    application_backends_only: bool,
    /// Agent 声明的并行执行通道数。旧 Agent 不声明时按单通道处理。
    #[serde(default)]
    lanes: Option<i64>,
}
fn command(r: &sqlx::postgres::PgRow) -> Command {
    let body: Value = r.get("body");
    let attempt: String = r.get("attempt");
    Command {
        command_id: attempt.clone(),
        task_id: r.get("id"),
        attempt_id: attempt,
        fence: r.get("fence"),
        executor_id: body["executor"]["id"].as_str().unwrap_or("").into(),
        parameters: body["parameters"].clone(),
        lease_seconds: 30,
        cancel: r.get::<String, _>("status") == "cancelling",
        preempted: !body["_scheduler_preemption"].is_null(),
    }
}
async fn claim(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Session>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    worker(&p, &id)?;
    expire(&a).await?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let node=sqlx::query("SELECT *,heartbeat>now()-interval '12 seconds' AS fresh FROM vrs_nodes WHERE id=$1 FOR UPDATE").bind(&id).fetch_one(&mut *tx).await.map_err(unavailable)?;
    if node.get::<Option<String>, _>("session").as_deref() != Some(&b.session_id) {
        return Err(Error(StatusCode::CONFLICT, "WORKER_SESSION_CONFLICT"));
    }
    let prefix = b.application_backends_only.then_some(backend_models::EXECUTOR_PREFIX);
    let waiting=sqlx::query("SELECT id,body FROM vrs_ready_tasks WHERE node=$1 AND status='queued'
        AND ($2::text IS NULL OR starts_with(body->'executor'->>'id',$2))
        ORDER BY vrs_priority(body->'scheduling')+floor(extract(epoch FROM (now()-created_at))/30) DESC,created_at,id LIMIT 1")
        .bind(&id).bind(prefix).fetch_optional(&mut *tx).await.map_err(unavailable)?;
    if let Some(waiting) = waiting.filter(|_| node.get::<bool,_>("management_enabled") && !node.get::<bool,_>("draining") && node.get::<Option<bool>,_>("fresh").unwrap_or(false) && report_fresh(&node.get::<Value,_>("report"))) {
        let options = scheduling::task_options(&waiting.get("body"));
        let requester: String = waiting.get("id");
        if scheduling::preempt(&mut tx, &id, &requester, &options).await? {
            management::audit(&mut tx, &p, "scheduling.preempt-request", &requester).await?;
        }
    }
    let existing=sqlx::query("SELECT * FROM vrs_tasks WHERE node=$1 AND status IN ('assigned','running','cancelling','recovering') ORDER BY created_at").bind(&id).fetch_all(&mut *tx).await.map_err(unavailable)?;
    // 并发通道：节点配置的通道数与 Agent 声明的并发能力取小；旧 Agent 默认单通道。
    let node_lanes = node.get::<Option<i64>, _>("execution_lanes").unwrap_or(1).max(1);
    let lanes = node_lanes.min(b.lanes.unwrap_or(1).max(1));
    let mut executor_active: HashMap<String, i64> = HashMap::new();
    for row in &existing {
        let executor: String = row
            .get::<Value, _>("body")["executor"]["id"]
            .as_str()
            .unwrap_or("")
            .to_string();
        *executor_active.entry(executor).or_insert(0) += 1;
    }
    if (existing.len() as i64) >= lanes {
        // 通道已占满：只回在途命令，不再领取新任务，也不隐藏已占用的预约。
        tx.commit().await.map_err(unavailable)?;
        let commands = existing.iter().map(command)
            .filter(|command| prefix.is_none_or(|prefix| command.executor_id.starts_with(prefix)))
            .collect::<Vec<_>>();
        return Ok(ok(json!({"commands":commands})));
    }
    let lane_budget = lanes - existing.len() as i64;
    if !node.get::<bool, _>("management_enabled")
        || node.get::<bool, _>("draining")
        || !node.get::<Option<bool>, _>("fresh").unwrap_or(false)
        || !report_fresh(&node.get::<Value, _>("report"))
    {
        return Ok(ok(json!({"commands":[]})));
    }
    let capacity: Resources =
        serde_json::from_value(node.get("capacities")).map_err(|_| invalid())?;
    let mut used: Resources =
        serde_json::from_value(node.get("resident_baseline")).map_err(|_| invalid())?;
    for r in
        sqlx::query("SELECT resources FROM vrs_reservations WHERE node=$1 AND state<>'released' UNION ALL SELECT resources FROM vrs_permits WHERE node=$1 AND state<>'released' UNION ALL SELECT x.resources FROM vrs_permit_placements x JOIN vrs_permits p ON p.id=x.permit_id WHERE x.node_id=$1 AND p.state<>'released'")
            .bind(&id)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?
    {
        used.add(&serde_json::from_value(r.get("resources")).map_err(|_| invalid())?);
    }
    let queued=sqlx::query("SELECT * FROM vrs_ready_tasks WHERE node=$1 AND status='queued'
        AND ($2::text IS NULL OR starts_with(body->'executor'->>'id',$2))
        ORDER BY vrs_priority(body->'scheduling')+floor(extract(epoch FROM (now()-created_at))/30) DESC,created_at,id LIMIT 32 FOR UPDATE SKIP LOCKED")
        .bind(&id).bind(prefix).fetch_all(&mut *tx).await.map_err(unavailable)?;
    let mut memory_pressure = false;
    let mut assigned: Vec<sqlx::postgres::PgRow> = Vec::new();
    for r in queued {
        let created:DateTime<Utc>=r.get("created_at");
        let task_priority=scheduling::task_options(&r.get("body")).score()+(Utc::now()-created).num_seconds().max(0)/30;
        let ahead:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM vrs_inference_waiters WHERE node=$1 AND valid_until>now() AND vrs_wait_priority(priority,force_admission,arrived_at)>$2)")
            .bind(&id).bind(task_priority).fetch_one(&mut *tx).await.map_err(unavailable)?;
        if ahead {continue;}
        let prior: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM vrs_reservations WHERE task=$1 AND state<>'released')",
        )
        .bind(r.get::<String, _>("id"))
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if prior {
            continue;
        }
        let body: Value = r.get("body");
        let Some(e) = a
            .config
            .executors
            .iter()
            .find(|e| {
                e.id == body["executor"]["id"]
                    && (e.node_id == id || e.candidate_nodes.contains(&id))
            })
        else {
            continue;
        };
        // 单执行器的并发上限先于节点通道数生效。
        if executor_active.get(&e.id).copied().unwrap_or(0) >= e.concurrency_limit(lanes) {
            continue;
        }
        if management::admit(&mut tx, e, &p).await.is_err() || integrations::admit(&mut tx,e).await.is_err() {
            continue;
        }
        if backend_models::admit(&mut tx, e).await.is_err() {
            continue;
        }
        if backend_models::worker_busy(&mut tx, e).await? {
            continue;
        }
        if voice_admission(&a, &e.id).is_err() {
            continue;
        }
        if !probe_ready(&node.get::<Value, _>("report"), &e.id) {
            continue;
        }
        let (resources, deployment_direct) = deployment_policy::resolve(&mut tx,e).await?;
        if resources.cpu_millicores.saturating_add(used.cpu_millicores) > capacity.cpu_millicores
            || resources.gpu_slots.saturating_add(used.gpu_slots) > capacity.gpu_slots { continue; }
        if !resources.fits(&used, &capacity) {
            memory_pressure = true;
            continue;
        }
        let observed = ollama::idle_report(&mut tx, &id, &node.get("report"), None).await?;
        let reserve: Resources =
            serde_json::from_value(node.get("safety_reserve")).map_err(|_| invalid())?;
        let explicit_force = scheduling::task_options(&body).force_admission;
        // Consult the current override for queued work. It changes the soft
        // pressure gate for this deployment, without changing queue priority.
        let deployment_direct = !explicit_force && deployment_direct;
        if !resources.fits_guarded_with_policy(&used, &observed, &reserve, explicit_force || deployment_direct) {
            memory_pressure |= observed["cpu_used_percent"].as_f64().is_none_or(|v|v<95.0);
            continue;
        }
        let task: String = r.get("id");
        let attempt = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO vrs_reservations(attempt,task,node,resources) VALUES($1,$2,$3,$4)",
        )
        .bind(&attempt)
        .bind(&task)
        .bind(&id)
        .bind(json!(resources))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let row=sqlx::query("UPDATE vrs_tasks SET body=body-'_scheduler_preemption',status='assigned',attempt=$2,fence=fence+1,version=version+1,updated_at=now() WHERE id=$1 RETURNING *").bind(&task).bind(attempt).fetch_one(&mut *tx).await.map_err(unavailable)?;
        sqlx::query("INSERT INTO vrs_attempts(id,task,fence,node) VALUES($1,$2,$3,$4)")
            .bind(row.get::<String, _>("attempt"))
            .bind(&task)
            .bind(row.get::<i64, _>("fence"))
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        if deployment_direct {
            management::audit(&mut tx, &p, "scheduling.force.deployment_policy", &task).await?;
        }
        event(&mut tx, &task).await?;
        assigned.push(row);
        used.add(&resources);
        *executor_active.entry(e.id.clone()).or_insert(0) += 1;
        if assigned.len() as i64 >= lane_budget {
            break;
        }
    }
    tx.commit().await.map_err(unavailable)?;
    if memory_pressure && a.config.local_agent.as_ref().and_then(|agent|agent["node_id"].as_str()) == Some(id.as_str()) { crate::router::yield_idle_model().await; }
    let mut commands: Vec<Command> = existing
        .iter()
        .map(command)
        .filter(|command| prefix.is_none_or(|prefix| command.executor_id.starts_with(prefix)))
        .collect();
    commands.extend(assigned.iter().map(command));
    Ok(ok(json!({"commands":commands})))
}
#[derive(Deserialize)]
struct Renewal {
    session_id: String,
    fence: i64,
}
async fn renew(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Renewal>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    if p.role != "worker" {
        return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
    }
    let changed=sqlx::query("UPDATE vrs_reservations r SET lease_until=now()+interval '30 seconds' FROM vrs_tasks t,vrs_nodes n WHERE r.attempt=$1 AND t.attempt=r.attempt AND t.fence=$2 AND n.id=r.node AND n.session=$3 AND r.node=$4 AND r.state IN ('held','active') AND r.lease_until>now() AND t.status IN ('assigned','running')").bind(id).bind(b.fence).bind(b.session_id).bind(&p.node_id).execute(&a.db).await.map_err(unavailable)?.rows_affected();
    if p.role != "worker" {
        return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
    }
    if changed == 0 {
        return Err(Error(StatusCode::CONFLICT, "LEASE_NOT_RENEWABLE"));
    }
    Ok(ok(json!({"lease_seconds":30})))
}
#[derive(Deserialize)]
struct Report {
    session_id: String,
    fence: i64,
    status: String,
    #[serde(default)]
    stopped: bool,
    #[serde(default)]
    progress: Value,
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    result: Value,
}
fn reported_progress(
    mut progress: Value,
    stage: Option<&str>,
    message: Option<&str>,
) -> Api<Value> {
    if progress.is_null() {
        progress = json!({});
    }
    let fields = progress.as_object_mut().ok_or_else(invalid)?;
    if let Some(percent) = fields.get("percent") {
        let value = percent.as_f64().ok_or_else(invalid)?;
        if !(0.0..=1.0).contains(&value) {
            return Err(invalid());
        }
    }
    for (key, input, limit) in [("stage", stage, 128), ("message", message, 512)] {
        if let Some(value) = input {
            fields.insert(key.to_string(), json!(value));
        }
        if let Some(value) = fields.get(key) {
            let value = value.as_str().ok_or_else(invalid)?;
            if value.len() > limit {
                return Err(invalid());
            }
        }
    }
    Ok(progress)
}
async fn report(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Report>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    if p.role != "worker" {
        return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
    }
    if !["running", "succeeded", "failed", "cancelled", "unknown"].contains(&b.status.as_str()) {
        return Err(invalid());
    }
    let terminal = ["succeeded", "failed", "cancelled"].contains(&b.status.as_str());
    if terminal && !b.stopped {
        return Err(Error(StatusCode::CONFLICT, "STOP_NOT_CONFIRMED"));
    }
    let progress = reported_progress(b.progress, b.stage.as_deref(), b.message.as_deref())?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let r=sqlx::query("SELECT t.* FROM vrs_tasks t JOIN vrs_nodes n ON n.id=t.node WHERE t.attempt=$1 AND t.fence=$2 AND t.node=$3 AND n.session=$4 FOR UPDATE OF t").bind(&id).bind(b.fence).bind(&p.node_id).bind(b.session_id).fetch_optional(&mut *tx).await.map_err(unavailable)?.ok_or(Error(StatusCode::CONFLICT,"STALE_ATTEMPT"))?;
    let released: bool =
        sqlx::query_scalar("SELECT state='released' FROM vrs_reservations WHERE attempt=$1")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
    if released {
        return Ok(ok(task_value(&r)));
    }
    let old: String = r.get("status");
    let task: String = r.get("id");
    if ["succeeded", "failed", "cancelled"].contains(&old.as_str()) {
        return Ok(ok(task_value(&r)));
    }
    let body: Value = r.get("body");
    let executor = a
        .config
        .executors
        .iter()
        .find(|e| e.id == body["executor"]["id"]);
    // A continuous adapter exiting without a cancellation is an interruption,
    // including a clean EOF. A confirmed stop and released child permits are mandatory.
    let stream = body["continuous"]==true && old!="cancelling";
    let auto_retry = terminal
        && (stream || b.status == "failed")
        && old != "cancelling"
        && (stream || b.result["retryable"].as_bool().unwrap_or(false))
        && executor.is_some_and(|e| {
            e.retry_mode == "idempotent" && r.get::<i64, _>("fence") < e.max_attempts
        });
    let preempted_restart = terminal && b.status != "succeeded" && old == "cancelling"
        && !body["_scheduler_preemption"].is_null()
        && scheduling::task_options(&body).preemptible
        && executor.is_some_and(|e| e.retry_mode == "idempotent" && r.get::<i64,_>("fence") < e.max_attempts);
    let status = if preempted_restart {
        "queued"
    } else if terminal && b.status == "succeeded" && !body["_scheduler_preemption"].is_null() {
        "succeeded"
    } else if auto_retry {
        "retry_wait"
    } else if stream && terminal {
        "failed"
    } else if terminal && old == "cancelling" {
        "cancelled"
    } else if terminal {
        &b.status
    } else if old == "cancelling" {
        "cancelling"
    } else if b.status == "unknown" || old == "recovering" {
        "recovering"
    } else {
        "running"
    };
    sqlx::query("UPDATE vrs_tasks SET status=$2,progress=$3,result=$4,version=version+1,updated_at=now() WHERE id=$1").bind(&task).bind(status).bind(progress).bind(if preempted_restart {json!({"reason":"preempted_restart","requester":body["_scheduler_preemption"]["requester"]})}else if status=="cancelled" {json!({"reason":"cancelled"})}else{b.result.clone()}).execute(&mut *tx).await.map_err(unavailable)?;
    sqlx::query("UPDATE vrs_attempts SET status=$2,result=$3,stopped_at=CASE WHEN $4 THEN now() ELSE stopped_at END WHERE id=$1").bind(&id).bind(&b.status).bind(&b.result).bind(terminal).execute(&mut *tx).await.map_err(unavailable)?;
    if r.get::<Option<String>,_>("group_id").is_some() && !b.result["checkpoint"].is_null() && (auto_retry || status=="running") {
        let checkpoint=&b.result["checkpoint"];
        if checkpoint.to_string().len()>16384 {return Err(invalid());}
        sqlx::query("UPDATE vrs_tasks SET body=jsonb_set(body,'{parameters,resume_checkpoint}',$2) WHERE id=$1")
            .bind(&task).bind(checkpoint).execute(&mut *tx).await.map_err(unavailable)?;
    }
    if auto_retry {
        sqlx::query("UPDATE vrs_tasks SET retry_at=now()+interval '3 seconds' * power(2,least(fence-1,4)) WHERE id=$1").bind(&task).execute(&mut *tx).await.map_err(unavailable)?;
    }
    if terminal {
        sqlx::query(
            "UPDATE vrs_reservations SET state=CASE WHEN EXISTS(SELECT 1 FROM vrs_permits WHERE parent_attempt=$1 AND state<>'released') THEN 'suspect' ELSE 'released' END,stopped_at=now() WHERE attempt=$1",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    } else if status == "running" {
        sqlx::query("UPDATE vrs_reservations SET state='active' WHERE attempt=$1 AND state='held'")
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
    }
    event(&mut tx, &task).await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!({"status":status})))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PermitRequest {
    #[serde(default)]
    queue_id: Option<String>,
    executor_id: String,
    upstream_url: String,
    #[serde(default)]
    model_id: String,
    #[serde(default)]
    execution_token: String,
    #[serde(default)]
    scheduling: Scheduling,
}
fn approved_upstream(executor: &Executor, value: &str) -> bool {
    let canonical = |value: &str| -> Option<String> {
        let parsed = reqwest::Url::parse(value).ok()?;
        if !["http", "https"].contains(&parsed.scheme())
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return None;
        }
        Some(parsed.as_str().trim_end_matches('/').to_owned())
    };
    let Some(target) = canonical(value) else {
        return false;
    };
    executor
        .upstream_urls
        .iter()
        .any(|allowed| canonical(allowed).is_some_and(|allowed| {
            allowed == target || (executor.app_id == ollama::OWNER
                && crate::node_backend::same_builtin_ollama_gateway(&allowed, &target))
        }))
}
// Configuration inspection never creates a permit or promises free capacity.
async fn permit_inspect(
    State(a): State<App>,
    h: HeaderMap,
    Json(b): Json<PermitRequest>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let e = a
        .config
        .executors
        .iter()
        .find(|e| {
            e.id == b.executor_id
                && e.app_id == p.app_id
                && ["model.infer", "model.dialogue"].contains(&e.task_type.as_str())
        })
        .ok_or(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"))?;
    if !approved_upstream(e, &b.upstream_url) {
        return Err(Error(StatusCode::FORBIDDEN, "UPSTREAM_NOT_APPROVED"));
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let nodes = allocations::lock_nodes(&mut tx, e).await?;
    management::admit(&mut tx, e, &p).await?;
    integrations::admit(&mut tx,e).await?;
    voice_admission(&a, &e.id)?;
    let ready = nodes
        .iter()
        .all(|node| allocations::ready(node, &e.id).is_ok());
    let outstanding: i64 = sqlx::query_scalar("SELECT count(*) FROM vrs_permits WHERE app=$1 AND metadata->>'model_id'=$2 AND metadata->>'upstream_url'=$3 AND state<>'released'")
        .bind(&p.app_id).bind(&b.model_id).bind(&b.upstream_url)
        .fetch_one(&mut *tx).await.map_err(unavailable)?;
    Ok(ok(
        json!({"outstanding_permits":outstanding,"binding_ready":true,"node_ready":ready,"resource_admission":"checked-at-request-time"}),
    ))
}
fn native_singleton(upstream: &str) -> bool {
    matches!(upstream.trim_end_matches('/'), "http://v-voice-backend:7070/v1" | "http://v-music-backend:7080/v1" | "http://desensitize-backend:5000/v1")
        || (upstream.starts_with("http://v-sub-backend:7090/inference/") && upstream.ends_with("/v1"))
}
async fn permit_acquire(
    State(a): State<App>,
    h: HeaderMap,
    Json(b): Json<PermitRequest>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    acquire_for(&a,&p,&h,b,false).await
}
async fn acquire_for(a:&App,p:&Principal,h:&HeaderMap,b:PermitRequest,controlled:bool)->Api<Json<Value>> {
    require(p, "submitter")?;
    let force_actor = scheduling::authorize(a, p, h, &b.scheduling).await?;
    voice_admission(&a, &b.executor_id)?;
    if !b.execution_token.is_empty() && !(32..=128).contains(&b.execution_token.len()) {
        return Err(invalid());
    }
    let key = h
        .get("idempotency-key")
        .and_then(|s| s.to_str().ok())
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or(invalid())?;
    let mut executor = a
        .config
        .executors
        .iter()
        .find(|e| {
            e.id == b.executor_id
                && e.app_id == p.app_id
                && (controlled
                    || ["model.infer", "model.dialogue"].contains(&e.task_type.as_str()))
        })
        .cloned()
        .ok_or(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"))?;
    // Administrator calibration for an application-owned model changes only the
    // resources reserved for this model's permits, never the executor binding.
    if let Some(resources) = model_budget::admission_resources(&b.upstream_url, &b.model_id) {
        executor.resources = resources;
    }
    let e = &executor;
    if !approved_upstream(e, &b.upstream_url) || b.model_id.len() > 512
        || !ollama::remote_executor_matches(&a.config, e, &b.upstream_url)
    {
        return Err(Error(StatusCode::FORBIDDEN, "UPSTREAM_NOT_APPROVED"));
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let nodes = allocations::lock_nodes(&mut tx, e).await?;
    management::admit(&mut tx, e, &p).await?;
    integrations::admit(&mut tx,e).await?;
    voice_admission(&a, &e.id)?;
    if let Some(old) =
        sqlx::query("SELECT *,lease_until>now() AS valid FROM vrs_permits WHERE app=$1 AND idem=$2")
            .bind(&p.app_id)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?
    {
        let metadata: Value = old.get("metadata");
        if old.get::<String, _>("executor") != b.executor_id
            || metadata["upstream_url"] != b.upstream_url
            || metadata["model_id"] != b.model_id
            || scheduling::task_options(&metadata) != b.scheduling
            || (!b.execution_token.is_empty()
                && metadata["execution_token_hash"]
                    != format!("{:x}", Sha256::digest(b.execution_token.as_bytes())))
        {
            return Err(Error(StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT"));
        }
        if old.get::<String, _>("state") != "active" || !old.get::<bool, _>("valid") {
            return Err(Error(StatusCode::CONFLICT, "PERMIT_NOT_ACTIVE"));
        }
        return Ok(ok(
            json!({"permit_id":old.get::<String,_>("id"),"lease_seconds":30,"node_id":e.node_id}),
        ));
    }
    if native_singleton(&b.upstream_url) {
        let occupied: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM vrs_permits WHERE node=$1 AND state<>'released' AND metadata->>'upstream_url'=$2)")
            .bind(&e.node_id).bind(&b.upstream_url).fetch_one(&mut *tx).await.map_err(unavailable)?;
        if occupied {
            if scheduling::preempt(&mut tx, &e.node_id, &format!("permit:{}", key), &b.scheduling).await? {
                management::audit(&mut tx, &p, "scheduling.preempt-request", &e.node_id).await?;
                tx.commit().await.map_err(unavailable)?;
                return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_STOP_CONFIRMATION"));
            }
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_COMPUTE_RESOURCE"));
        }
    }
    if p.app_id == ollama::OWNER && !b.model_id.is_empty() {
        let outstanding = sqlx::query("SELECT state,lease_until>now() AS valid FROM vrs_permits WHERE app=$1 AND node=$2 AND state<>'released' AND metadata->>'upstream_url'=$3 AND metadata->>'model_id'=$4 LIMIT 1")
            .bind(&p.app_id).bind(&e.node_id).bind(&b.upstream_url).bind(&b.model_id).fetch_optional(&mut *tx).await.map_err(unavailable)?;
        if let Some(existing) = outstanding {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, if existing.get::<String, _>("state") == "active" && existing.get::<bool, _>("valid") { "WAIT_COMPUTE_RESOURCE" } else { "WAIT_STOP_CONFIRMATION" }));
        }
    }
    for part in e.allocations() {
        let node = nodes
            .iter()
            .find(|node| node.get::<String, _>("id") == part.node_id)
            .ok_or(invalid())?;
        let mut local_memory = if std::env::var("SCHEDULER_EMBEDDED_AGENT").as_deref() != Ok("false")
            && std::env::var_os("VOS_APP_VERSION").is_some()
            && a.config
                .local_agent
                .as_ref()
                .and_then(|agent| agent["node_id"].as_str())
                == Some(part.node_id.as_str())
        {
            crate::agent::available_memory_mib()
        } else {
            None
        };
        if p.app_id == ollama::OWNER && e.placements.is_empty() {
            let report = allocations::admission_report(&node.get("report"), local_memory);
            let report = ollama::resident_report(&b.upstream_url, &b.model_id, &part.resources, &report).await;
            local_memory = report["memory_available_mib"].as_i64();
        }
        if let Err(error) = allocations::room(&mut tx, node, &part.resources, &e.id, local_memory, b.queue_id.as_deref(), &p.app_id, &b.scheduling).await {
            if error.0 == StatusCode::TOO_MANY_REQUESTS && error.1 != "WAIT_TURN" && scheduling::preempt(&mut tx, &part.node_id, &format!("permit:{}", key), &b.scheduling).await? {
                management::audit(&mut tx, &p, "scheduling.preempt-request", &part.node_id).await?;
                tx.commit().await.map_err(unavailable)?;
                return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_STOP_CONFIRMATION"));
            }
            // Drop node locks before asking the native model to exit. Waiting
            // for a compute lane or queue turn must not evict idle weights.
            let reclaim = matches!(error.1, "WAIT_RESOURCE" | "WAIT_MEMORY_HEADROOM" | "WAIT_OBSERVED_PRESSURE");
            tx.rollback().await.map_err(unavailable)?;
            if reclaim && a.config.local_agent.as_ref().and_then(|agent|agent["node_id"].as_str()) == Some(part.node_id.as_str()) {
                crate::router::yield_idle_model().await;
            }
            return Err(error);
        }
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO vrs_permits(id,app,idem,executor,node,resources,metadata) VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(&id)
    .bind(&p.app_id)
    .bind(key)
    .bind(&e.id)
    .bind(&e.node_id)
    .bind(json!(e.resources))
    .bind(json!({"model_id":b.model_id,"upstream_url":b.upstream_url,"placements":e.placements,"scheduling":b.scheduling,"execution_token_hash":format!("{:x}",Sha256::digest(b.execution_token.as_bytes()))}))
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    if let Some(operator) = &force_actor {
        management::audit(&mut tx, operator, "scheduling.force", &id).await?;
    }
    for part in &e.placements {
        sqlx::query(
            "INSERT INTO vrs_permit_placements(permit_id,node_id,resources) VALUES($1,$2,$3)",
        )
        .bind(&id)
        .bind(&part.node_id)
        .bind(json!(part.resources))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(
        json!({"permit_id":id,"lease_seconds":30,"node_id":e.node_id,"node_ids":e.allocations().iter().map(|p|p.node_id.clone()).collect::<Vec<_>>()}),
    ))
}
#[derive(Deserialize)]
struct PermitPage {
    cursor: Option<String>,
    limit: Option<i64>,
    state: Option<String>,
}
async fn statistics(State(a): State<App>, h: HeaderMap) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    Ok(ok(crate::statistics::read(
        &a.db,
        p.role == "admin",
        &p.app_id,
    )
    .await
    .map_err(unavailable)?))
}
async fn permits(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<PermitPage>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let (offset, limit) = page(&Page {
        cursor: q.cursor,
        limit: q.limit,
    })?;
    if q.state
        .as_deref()
        .is_some_and(|state| !["active", "suspect", "released"].contains(&state))
    {
        return Err(invalid());
    }
    let rows=sqlx::query("SELECT * FROM vrs_permits WHERE ($1 OR app=$2) AND ($3::text IS NULL OR state=$3) ORDER BY created_at DESC,id LIMIT $4 OFFSET $5")
        .bind(p.role=="admin").bind(&p.app_id).bind(q.state.as_deref()).bind(limit).bind(offset).fetch_all(&a.db).await.map_err(unavailable)?;
    let items:Vec<Value>=rows.iter().map(|r|{
        let metadata:Value=r.get("metadata");
        json!({"permit_id":r.get::<String,_>("id"),"app_id":r.get::<String,_>("app"),"executor_id":r.get::<String,_>("executor"),"node_id":r.get::<String,_>("node"),"state":r.get::<String,_>("state"),"resources":r.get::<Value,_>("resources"),"delegated_resources":r.get::<Value,_>("delegated_resources"),"placements":metadata["placements"],"model_id":metadata["model_id"],"parent_task_id":metadata["parent_task_id"],"scheduling":metadata["scheduling"],"preempted_by":metadata["preempted_by"],"evidence":r.get::<Option<String>,_>("evidence"),"created_at":r.get::<DateTime<Utc>,_>("created_at"),"released_at":r.get::<Option<DateTime<Utc>>,_>("released_at"),"lease_until":r.get::<DateTime<Utc>,_>("lease_until")})
    }).collect();
    Ok(ok(
        json!({"items":items,"next_cursor":if rows.len()==limit as usize{Some((offset+limit).to_string())}else{None}}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermitVerify {
    executor_id: String,
    upstream_url: String,
    model_id: String,
    execution_token: String,
    execution_id: String,
    claim: bool,
}

async fn permit_verify(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<PermitVerify>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    if !(32..=128).contains(&b.execution_token.len())
        || b.execution_id.is_empty()
        || b.execution_id.len() > 128
    {
        return Err(invalid());
    }
    let executor = a
        .config
        .executors
        .iter()
        .find(|e| e.id == b.executor_id)
        .ok_or(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"))?;
    if (executor.app_id != p.app_id && !p.permit_executors.contains(&executor.id))
        || !approved_upstream(executor, &b.upstream_url)
    {
        return Err(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"));
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let row=sqlx::query("SELECT p.*,p.lease_until>now() AS valid FROM vrs_permits p WHERE id=$1 AND executor=$2 AND node=$3 AND (parent_attempt IS NULL OR EXISTS(SELECT 1 FROM vrs_tasks t JOIN vrs_reservations r ON r.attempt=t.attempt WHERE t.attempt=p.parent_attempt AND t.status='running' AND r.state='active' AND r.lease_until>now())) FOR UPDATE OF p")
        .bind(&id).bind(&executor.id).bind(&executor.node_id).fetch_optional(&mut *tx).await.map_err(unavailable)?
        .ok_or(Error(StatusCode::NOT_FOUND,"NOT_FOUND"))?;
    management::principal_active(&mut tx, &p).await?;
    let mut metadata: Value = row.get("metadata");
    if !["model.infer", "model.dialogue"].contains(&executor.task_type.as_str())
        && !metadata["managed_control"].is_object()
    {
        return Err(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"));
    }
    integrations::stop_pending(&mut tx,&id).await?;
    if row.get::<String, _>("state") != "active" || !row.get::<bool, _>("valid") {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_NOT_ACTIVE"));
    }
    if metadata["resident_parked"] == true {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_RESIDENT_IDLE"));
    }
    if metadata["upstream_url"] != b.upstream_url
        || metadata["model_id"] != b.model_id
        || metadata["execution_token_hash"]
            != format!("{:x}", Sha256::digest(b.execution_token.as_bytes()))
    {
        return Err(Error(StatusCode::FORBIDDEN, "PERMIT_BINDING_MISMATCH"));
    }
    // 首次调用原子认领；相同许可不能启动第二个执行。后续核验只确认原执行仍有租约。
    if b.claim {
        integrations::admit(&mut tx,executor).await?;
        if !metadata["execution_id"].is_null() {
            return Err(Error(StatusCode::CONFLICT, "PERMIT_ALREADY_CLAIMED"));
        }
        for part in executor.allocations() {
            let node=sqlx::query("SELECT *,heartbeat>now()-interval '12 seconds' AS fresh FROM vrs_nodes WHERE id=$1").bind(&part.node_id).fetch_one(&mut *tx).await.map_err(unavailable)?;
            allocations::ready(&node, &executor.id)?;
        }
        metadata["execution_id"] = json!(b.execution_id);
        sqlx::query("UPDATE vrs_permits SET metadata=$2 WHERE id=$1")
            .bind(&id)
            .bind(&metadata)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
    } else if metadata["execution_id"] != b.execution_id {
        return Err(Error(StatusCode::FORBIDDEN, "PERMIT_BINDING_MISMATCH"));
    }
    let until: DateTime<Utc> = row.get("lease_until");
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(
        json!({"permit_id":id,"executor_id":executor.id,"node_id":executor.node_id,"model_id":b.model_id,
        "state":"active","lease_seconds":(until-Utc::now()).num_seconds().max(0)}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResidentReuse {
    executor_id: String,
    upstream_url: String,
    model_id: String,
    execution_token: String,
    next_execution_token: String,
    #[serde(default)]
    scheduling: Scheduling,
    #[serde(default)]
    queue_id: Option<String>,
}
async fn permit_park_resident(
    State(a): State<App>, h: HeaderMap, Path(id): Path<String>, Json(b): Json<ResidentReuse>,
) -> Api<Json<Value>> { permit_resident_transition(a, h, id, b, true).await }
async fn permit_reuse_resident(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<ResidentReuse>,
) -> Api<Json<Value>> {
    permit_resident_transition(a, h, id, b, false).await
}
async fn permit_resident_transition(a: App, h: HeaderMap, id: String, b: ResidentReuse, park: bool) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let force_actor = if park { None } else { scheduling::authorize(&a, &p, &h, &b.scheduling).await? };
    if p.app_id != "com.ictrek.v-scheduler.ollama"
        || !(32..=128).contains(&b.next_execution_token.len())
        || b.execution_token == b.next_execution_token
    {
        return Err(Error(StatusCode::FORBIDDEN, "RESIDENT_REUSE_NOT_ALLOWED"));
    }
    let e = a
        .config
        .executors
        .iter()
        .find(|e| {
            e.id == b.executor_id
                && e.app_id == p.app_id
                && e.task_type == "model.infer"
                && e.placements.is_empty()
        })
        .ok_or(Error(StatusCode::FORBIDDEN, "EXECUTOR_NOT_ALLOWED"))?;
    if !approved_upstream(e, &b.upstream_url)
        || !(e.id.starts_with("builtin-ollama-auto-")
            || e.id.starts_with("builtin-ollama-calibrated-"))
        || !["qa", "embedding", "rerank"]
            .iter()
            .any(|role| crate::node_backend::is_ollama_gateway(role, &b.upstream_url))
    {
        return Err(Error(StatusCode::FORBIDDEN, "UPSTREAM_NOT_APPROVED"));
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let nodes = allocations::lock_nodes(&mut tx, e).await?;
    management::admit(&mut tx, e, &p).await?;
    integrations::admit(&mut tx,e).await?;
    for node in &nodes {
        allocations::ready(node, &e.id)?;
    }
    let row=sqlx::query("SELECT *,lease_until>now() AS valid FROM vrs_permits WHERE id=$1 AND app=$2 AND executor=$3 AND parent_attempt IS NULL FOR UPDATE")
        .bind(&id).bind(&p.app_id).bind(&e.id).fetch_optional(&mut *tx).await.map_err(unavailable)?
        .ok_or(Error(StatusCode::NOT_FOUND,"NOT_FOUND"))?;
    let mut metadata: Value = row.get("metadata");
    let was_parked = metadata["resident_parked"] == true;
    let current: Resources = if was_parked {
        if metadata["resident_active_resources"] != json!(e.resources) {
            return Err(Error(StatusCode::CONFLICT, "PERMIT_BINDING_MISMATCH"));
        }
        serde_json::from_value(metadata["resident_memory"].clone()).map_err(|_| invalid())?
    } else { e.resources.clone() };
    let parked = if park {
        ollama::parked_resources(&b.upstream_url, &b.model_id, &e.resources, &nodes[0].get("report")).await
            .ok_or(Error(StatusCode::CONFLICT, "NATIVE_RESIDENCY_NOT_CONFIRMED"))?
    } else { current.clone() };
    integrations::stop_pending(&mut tx,&id).await?;
    if row.get::<String, _>("state") != "active"
        || !row.get::<bool, _>("valid")
        || row.get::<String, _>("node") != e.node_id
        || row.get::<Value, _>("resources") != json!(current)
        || metadata["upstream_url"] != b.upstream_url
        || metadata["model_id"] != b.model_id
        || !metadata["execution_id"].is_null()
        || metadata["execution_token_hash"]
            != format!("{:x}", Sha256::digest(b.execution_token.as_bytes()))
    {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_BINDING_MISMATCH"));
    }
    if park && !ollama::native_idle(&b.upstream_url).await {
        return Err(Error(StatusCode::CONFLICT, "NATIVE_COMPUTE_NOT_IDLE"));
    }
    // Idle models retain freshly verified materialized memory. Every promotion
    // restores and rechecks the full execution budget before compute starts.
    if !park {
    // Residency retains the same reservation, but never exempts the next
    // inference from a fresh capacity/pressure check. Its observed footprint is
    // already absent from free RAM/VRAM; only the remaining budget needs room.
    for node in &nodes {
        let node_id: String = node.get("id");
        let capacity: Resources =
            serde_json::from_value(node.get("capacities")).map_err(|_| invalid())?;
        let mut used: Resources =
            serde_json::from_value(node.get("resident_baseline")).map_err(|_| invalid())?;
        for row in sqlx::query(allocations::RESOURCES_SQL)
            .bind(&node_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?
        {
            used.add(&serde_json::from_value(row.get("resources")).map_err(|_| invalid())?);
        }
        used.cpu_millicores += e.resources.cpu_millicores - current.cpu_millicores;
        used.gpu_slots += e.resources.gpu_slots - current.gpu_slots;
        used.memory_mib += e.resources.memory_mib - current.memory_mib;
        used.gpu_memory_mib += e.resources.gpu_memory_mib - current.gpu_memory_mib;
        let mut report: Value = node.get("report");
        if std::env::var_os("VOS_APP_VERSION").is_some()
            && std::env::var("SCHEDULER_EMBEDDED_AGENT").as_deref() != Ok("false")
            && a.config
                .local_agent
                .as_ref()
                .and_then(|v| v["node_id"].as_str())
                == Some(node_id.as_str())
        {
            if let Some(memory) = crate::agent::available_memory_mib() {
                report["memory_available_mib"] = json!(memory);
            }
        }
        let reserve: Resources =
            serde_json::from_value(node.get("safety_reserve")).map_err(|_| invalid())?;
        report = ollama::idle_report(&mut tx, &node_id, &report, Some(&id)).await?;
        report = ollama::resident_report(&b.upstream_url, &b.model_id, &e.resources, &report).await;
        if used.cpu_millicores > capacity.cpu_millicores || used.gpu_slots > capacity.gpu_slots
            || report["cpu_used_percent"].as_f64().is_some_and(|n| n >= 95.0) {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_COMPUTE_RESOURCE"));
        }
        if !Resources::default().fits(&used, &capacity)
            || !Resources::default().fits_guarded_with_policy(&used, &report, &reserve, b.scheduling.force_admission)
            || report["cpu_used_percent"]
                .as_f64()
                .is_some_and(|n| n >= 95.0)
        {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_RESOURCE"));
        }
    }
    // Warm reuse must not starve previously queued native background tasks.
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vrs_tasks WHERE node=$1 AND status='queued' AND vrs_priority(body->'scheduling')+floor(extract(epoch FROM (now()-created_at))/30)>=$2::bigint)",
    )
    .bind(&e.node_id)
    .bind(b.scheduling.score())
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if queued || inference_queue::ahead(&mut tx, &e.node_id, &p.app_id, b.queue_id.as_deref(), &e.id, b.scheduling.score()).await? {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_RESOURCE"));
    }
    }
    if !park {
        metadata["scheduling"] = json!(b.scheduling);
        metadata["request_started_at"] = json!(Utc::now());
        if let Some(operator) = &force_actor { management::audit(&mut tx, operator, "scheduling.force", &id).await?; }
    }
    metadata["resident_parked"] = json!(park);
    if park {
        metadata["resident_memory"] = json!(parked);
        metadata["resident_active_resources"] = json!(e.resources);
    }
    metadata["execution_token_hash"] = json!(format!(
        "{:x}",
        Sha256::digest(b.next_execution_token.as_bytes())
    ));
    if !park { metadata["resident_reuses"] = json!(metadata["resident_reuses"].as_u64().unwrap_or(0) + 1); }
    sqlx::query(
        "UPDATE vrs_permits SET metadata=$2,lease_until=now()+interval '30 seconds',resources=$3 WHERE id=$1",
    )
    .bind(&id)
    .bind(metadata)
    .bind(json!(if park { &parked } else { &e.resources }))
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!({"permit_id":id,"reused":true})))
}
async fn permit_renew(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let count=sqlx::query("UPDATE vrs_permits p SET lease_until=now()+interval '30 seconds' WHERE id=$1 AND app=$2 AND state='active' AND lease_until>now() AND NOT EXISTS(SELECT 1 FROM vrs_stop_requests s WHERE s.permit_id=p.id AND s.confirmed_at IS NULL) AND (parent_attempt IS NULL OR EXISTS(SELECT 1 FROM vrs_tasks t JOIN vrs_reservations r ON r.attempt=t.attempt WHERE t.attempt=p.parent_attempt AND t.status='running' AND r.state='active' AND r.lease_until>now()))").bind(id).bind(&p.app_id).execute(&a.db).await.map_err(unavailable)?.rows_affected();
    if count != 1 {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_NOT_ACTIVE"));
    }
    Ok(ok(json!({"lease_seconds":30})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermitRelease {
    stopped: bool,
    evidence: String,
}
async fn permit_release(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<PermitRelease>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    if b.evidence.is_empty() || b.evidence.len() > 512 {
        return Err(invalid());
    }
    let mut tx=a.db.begin().await.map_err(unavailable)?;
    let row=sqlx::query("SELECT state FROM vrs_permits WHERE id=$1 AND app=$2 FOR UPDATE").bind(&id).bind(&p.app_id).fetch_optional(&mut *tx).await.map_err(unavailable)?.ok_or(Error(StatusCode::NOT_FOUND,"NOT_FOUND"))?;
    if b.stopped && row.get::<String,_>("state")!="released" {
        integrations::stop_pending(&mut tx,&id).await?;
    }
    let state = if b.stopped { "released" } else { "suspect" };
    let count = sqlx::query(
        "UPDATE vrs_permits SET state=$3,evidence=$4,released_at=CASE WHEN $3='released' THEN COALESCE(released_at,now()) ELSE released_at END WHERE id=$1 AND app=$2 AND state<>'released' AND ($3<>'released' OR NOT EXISTS(SELECT 1 FROM vrs_stop_requests s WHERE s.permit_id=vrs_permits.id AND s.confirmed_at IS NULL))",
    )
    .bind(&id)
    .bind(&p.app_id)
    .bind(state)
    .bind(&b.evidence)
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?
    .rows_affected();
    if count == 0 {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM vrs_permits WHERE id=$1 AND app=$2)")
                .bind(&id)
                .bind(&p.app_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        if !exists {
            return Err(Error(StatusCode::NOT_FOUND, "NOT_FOUND"));
        }
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!({"permit_id":id,"state":state})))
}
async fn permit_confirm(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<PermitRelease>,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    if !b.stopped || b.evidence.trim().is_empty() {
        return Err(invalid());
    }
    sqlx::query(
        "UPDATE vrs_permits SET state='released',evidence=$2,released_at=COALESCE(released_at,now()) WHERE id=$1 AND state='suspect'",
    )
    .bind(&id)
    .bind(b.evidence)
    .execute(&a.db)
    .await
    .map_err(unavailable)?;
    Ok(ok(json!({"permit_id":id,"state":"released"})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermitDelegate {
    task_id: String,
    app_task_id: String,
}
// The gateway holds a bridge permit before asking an asynchronous application
// to create work. Transfer responsibility only to an approved, durable task on
// the same node; never treat the application's "delegated" label as evidence.
async fn permit_delegate(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<PermitDelegate>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let node_id: Option<String> =
        sqlx::query_scalar("SELECT node FROM vrs_permits WHERE id=$1 AND app=$2")
            .bind(&id)
            .bind(&p.app_id)
            .fetch_optional(&a.db)
            .await
            .map_err(unavailable)?;
    let node_id = node_id.ok_or(Error(StatusCode::NOT_FOUND, "NOT_FOUND"))?;
    let multi: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM vrs_permit_placements WHERE permit_id=$1)")
            .bind(&id)
            .fetch_one(&a.db)
            .await
            .map_err(unavailable)?;
    if multi {
        return Err(Error(
            StatusCode::CONFLICT,
            "MULTI_NODE_HANDOFF_NOT_SUPPORTED",
        ));
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    sqlx::query("SELECT id FROM vrs_nodes WHERE id=$1 FOR UPDATE")
        .bind(&node_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
    let permit = sqlx::query(
        "SELECT state,evidence,metadata FROM vrs_permits WHERE id=$1 AND app=$2 FOR UPDATE",
    )
    .bind(&id)
    .bind(&p.app_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if !permit.get::<Value, _>("metadata")["execution_id"].is_null() {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_ALREADY_CLAIMED"));
    }
    let task = sqlx::query(
        "SELECT body,node,app,status FROM vrs_tasks WHERE id=$1 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(&b.task_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(unavailable)?
    .ok_or(Error(StatusCode::FORBIDDEN, "DELEGATION_NOT_ALLOWED"))?;
    let body: Value = task.get("body");
    let executor = body["executor"]["id"].as_str().unwrap_or("");
    if !p.delegated_executors.iter().any(|e| e == executor)
        || body["app_task_id"] != b.app_task_id
        || task.get::<Option<String>, _>("node").as_deref() != Some(&node_id)
        || !a.config.executors.iter().any(|e| {
            e.id == executor && e.app_id == task.get::<String, _>("app") && e.node_id == node_id
        })
    {
        return Err(Error(StatusCode::FORBIDDEN, "DELEGATION_NOT_ALLOWED"));
    }
    let evidence = format!("delegated_task:{}", b.task_id);
    if permit.get::<String, _>("state") == "released"
        && permit.get::<String, _>("evidence") != evidence
    {
        return Err(Error(StatusCode::CONFLICT, "PERMIT_ALREADY_RELEASED"));
    }
    sqlx::query("UPDATE vrs_permits SET state='released',evidence=$2,released_at=COALESCE(released_at,now()) WHERE id=$1 AND state<>'released'")
        .bind(&id)
        .bind(&evidence)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(
        json!({"permit_id":id,"task_id":b.task_id,"state":"delegated"}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DelegationVerify {
    task_id: String,
    executor_id: String,
    owner_id: String,
    upstream_url: String,
    #[serde(default)]
    model_id: String,
    #[serde(default)]
    execution_token: String,
}
async fn delegation_verify(
    State(a): State<App>,
    h: HeaderMap,
    Json(b): Json<DelegationVerify>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    if !b.execution_token.is_empty() && !(32..=128).contains(&b.execution_token.len()) {
        return Err(invalid());
    }
    let infer = a
        .config
        .executors
        .iter()
        .find(|e| e.id == b.executor_id && e.app_id == p.app_id && e.task_type == "model.infer")
        .ok_or(Error(StatusCode::FORBIDDEN, "DELEGATION_NOT_ALLOWED"))?;
    if !infer.placements.is_empty() {
        return Err(Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "MULTI_NODE_HANDOFF_NOT_SUPPORTED",
        ));
    }
    if !approved_upstream(infer, &b.upstream_url) || b.model_id.len() > 512 {
        return Err(Error(StatusCode::FORBIDDEN, "UPSTREAM_NOT_APPROVED"));
    }
    let key = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or(invalid())?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let node = sqlx::query("SELECT *,heartbeat>now()-interval '12 seconds' AS fresh FROM vrs_nodes WHERE id=$1 FOR UPDATE")
        .bind(&infer.node_id).fetch_one(&mut *tx).await.map_err(unavailable)?;
    management::admit(&mut tx, infer, &p).await?;
    integrations::admit(&mut tx,infer).await?;
    let row = sqlx::query("SELECT t.body,t.node,t.attempt,r.resources FROM vrs_tasks t JOIN vrs_reservations r ON r.attempt=t.attempt WHERE t.id=$1 AND t.status='running' AND t.deleted_at IS NULL AND r.state='active' AND r.lease_until>now() FOR UPDATE OF t,r")
        .bind(&b.task_id).fetch_optional(&mut *tx).await.map_err(unavailable)?
        .ok_or(Error(StatusCode::FORBIDDEN, "DELEGATION_NOT_ALLOWED"))?;
    let body: Value = row.get("body");
    let resources: Resources =
        serde_json::from_value(row.get("resources")).map_err(|_| invalid())?;
    let owner = body["parameters"]["owner_id"]
        .as_str()
        .or_else(|| body["parameters"]["user_key"].as_str());
    if b.owner_id.is_empty()
        || owner != Some(b.owner_id.as_str())
        || !p
            .delegated_executors
            .iter()
            .any(|id| body["executor"]["id"] == *id)
        || row.get::<Option<String>, _>("node").as_deref() != Some(infer.node_id.as_str())
        || !infer.resources.fits(&Resources::default(), &resources)
    {
        return Err(Error(StatusCode::FORBIDDEN, "DELEGATION_NOT_ALLOWED"));
    }
    let attempt: String = row.get("attempt");
    if let Some(old) = sqlx::query("SELECT id,executor,parent_attempt,state,metadata,lease_until>now() AS valid FROM vrs_permits WHERE app=$1 AND idem=$2")
        .bind(&p.app_id).bind(key).fetch_optional(&mut *tx).await.map_err(unavailable)? {
        if old.get::<String,_>("executor")!=infer.id || old.get::<Option<String>,_>("parent_attempt").as_deref()!=Some(&attempt) {return Err(Error(StatusCode::CONFLICT,"IDEMPOTENCY_CONFLICT"));}
        let metadata:Value=old.get("metadata");
        if metadata["model_id"]!=b.model_id || metadata["upstream_url"]!=b.upstream_url
            || (!b.execution_token.is_empty() && metadata["execution_token_hash"]!=format!("{:x}",Sha256::digest(b.execution_token.as_bytes()))) {
            return Err(Error(StatusCode::CONFLICT,"IDEMPOTENCY_CONFLICT"));
        }
        if old.get::<String,_>("state")!="active"||!old.get::<bool,_>("valid"){return Err(Error(StatusCode::CONFLICT,"PERMIT_NOT_ACTIVE"));}
        return Ok(ok(json!({"permit_id":old.get::<String,_>("id"),"lease_seconds":30,"node_id":infer.node_id,"parent_task_id":b.task_id})));
    }
    let observed: Value = node.get("report");
    let reserve: Resources =
        serde_json::from_value(node.get("safety_reserve")).map_err(|_| invalid())?;
    if !node.get::<Option<bool>, _>("fresh").unwrap_or(false)
        || !report_fresh(&observed)
        || !probe_ready(&observed, &infer.id)
        || !infer
            .resources
            .fits_guarded(&Resources::default(), &observed, &reserve)
    {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "WAIT_RESOURCE"));
    }
    let mut children = Resources::default();
    for child in sqlx::query(
        "SELECT delegated_resources FROM vrs_permits WHERE parent_attempt=$1 AND state<>'released'",
    )
    .bind(&attempt)
    .fetch_all(&mut *tx)
    .await
    .map_err(unavailable)?
    {
        children
            .add(&serde_json::from_value(child.get("delegated_resources")).map_err(|_| invalid())?);
    }
    if !infer.resources.fits(&children, &resources) {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "DELEGATED_BUDGET_BUSY",
        ));
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO vrs_permits(id,app,idem,executor,node,resources,parent_attempt,delegated_resources,metadata) VALUES($1,$2,$3,$4,$5,'{}',$6,$7,$8)")
        .bind(&id).bind(&p.app_id).bind(key).bind(&infer.id).bind(&infer.node_id).bind(&attempt).bind(json!(infer.resources)).bind(json!({"model_id":b.model_id,"upstream_url":b.upstream_url,"parent_task_id":b.task_id,"execution_token_hash":format!("{:x}",Sha256::digest(b.execution_token.as_bytes()))})).execute(&mut *tx).await.map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(
        json!({"permit_id":id,"lease_seconds":30,"node_id":infer.node_id,"parent_task_id":b.task_id}),
    ))
}

async fn attempts(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    get_task(&a, &p, &id).await?;
    let rows = sqlx::query("SELECT * FROM vrs_attempts WHERE task=$1 ORDER BY fence")
        .bind(id)
        .fetch_all(&a.db)
        .await
        .map_err(unavailable)?;
    Ok(ok(json!(rows.iter().map(|r|json!({"attempt_id":r.get::<String,_>("id"),"fence":r.get::<i64,_>("fence"),"node_id":r.get::<String,_>("node"),"status":r.get::<String,_>("status"),"result":r.get::<Value,_>("result"),"created_at":r.get::<DateTime<Utc>,_>("created_at"),"stopped_at":r.get::<Option<DateTime<Utc>>,_>("stopped_at")})).collect::<Vec<_>>())))
}
async fn retry_task(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    get_task(&a, &p, &id).await?;
    let key = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or(invalid())?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let row = sqlx::query("SELECT * FROM vrs_tasks WHERE id=$1 FOR UPDATE")
        .bind(&id)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
    let seen: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vrs_actions WHERE task=$1 AND key=$2 AND action='retry')",
    )
    .bind(&id)
    .bind(key)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if seen {
        return Ok(ok(task_value(&row)));
    }
    let body: Value = row.get("body");
    let e = a
        .config
        .executors
        .iter()
        .find(|e| e.id == body["executor"]["id"])
        .ok_or(invalid())?;
    let occupied: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vrs_reservations WHERE task=$1 AND state<>'released')",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if occupied
        || row.get::<String, _>("status") != "failed"
        || e.retry_mode != "idempotent"
        || row.get::<i64, _>("fence") >= e.max_attempts
    {
        return Err(Error(StatusCode::CONFLICT, "RETRY_NOT_ALLOWED"));
    }
    sqlx::query("INSERT INTO vrs_actions(task,key,action) VALUES($1,$2,'retry')")
        .bind(&id)
        .bind(key)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    let new=sqlx::query("UPDATE vrs_tasks SET status='queued',retry_at=NULL,progress='{}',result='{}',version=version+1,updated_at=now() WHERE id=$1 RETURNING *").bind(&id).fetch_one(&mut *tx).await.map_err(unavailable)?;
    event(&mut tx, &id).await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(task_value(&new)))
}
async fn delete_task(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "submitter")?;
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let row = sqlx::query("SELECT * FROM vrs_tasks WHERE id=$1 FOR UPDATE")
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(Error(StatusCode::NOT_FOUND, "NOT_FOUND"))?;
    if !visible(&p, &row.get::<String, _>("app")) {
        return Err(Error(StatusCode::NOT_FOUND, "NOT_FOUND"));
    }
    if row.get::<Option<DateTime<Utc>>, _>("deleted_at").is_some() {
        return Ok(ok(json!({"task_id":id,"deleted":true})));
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM vrs_reservations WHERE task=$1 AND state<>'released')",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    if active
        || !["failed", "cancelled", "succeeded"].contains(&row.get::<String, _>("status").as_str())
    {
        return Err(Error(StatusCode::CONFLICT, "TASK_NOT_STOPPED"));
    }
    sqlx::query("UPDATE vrs_tasks SET status='deleted',deleted_at=now(),version=version+1,updated_at=now() WHERE id=$1").bind(&id).execute(&mut *tx).await.map_err(unavailable)?;
    event(&mut tx, &id).await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(
        json!({"task_id":id,"deleted":true,"outputs_deleted":false,"audit_retained":true}),
    ))
}

#[cfg(test)]
mod status_progress_tests {
    use super::*;

    #[test]
    fn accepts_optional_stage_and_message_without_requiring_percent() {
        let progress = reported_progress(Value::Null, Some("decode"), Some("segment 2/4"));
        assert_eq!(
            progress.ok(),
            Some(json!({"stage":"decode","message":"segment 2/4"}))
        );
    }

    #[test]
    fn preserves_existing_progress_and_rejects_invalid_percent() {
        let progress = reported_progress(
            json!({"percent":0.5,"stage":"old","step":2}),
            Some("new"),
            None,
        );
        assert_eq!(
            progress.ok(),
            Some(json!({"percent":0.5,"stage":"new","step":2}))
        );
        assert!(reported_progress(json!({"percent":75}), None, None).is_err());
        assert!(reported_progress(json!([1, 2]), None, None).is_err());
    }
}
