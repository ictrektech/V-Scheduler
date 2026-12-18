use super::*;
pub(crate) mod transfers;
use axum::{
    body::to_bytes,
    extract::Request,
    http::{Method, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    net::Ipv4Addr,
    sync::{Mutex, OnceLock, RwLock},
    time::Duration,
};

#[path = "../../platform/shared/ollama_node.rs"]
mod wire;
use wire::{Bundle, Images, Placement, ROLES, Runtime};

#[derive(Clone)]
pub(crate) struct Source {
    pub node_id: String,
    pub name: String,
    pub role: &'static str,
    pub origin: String,
    pub scheduler_ready: bool,
}

impl Source {
    pub(crate) fn upstream_id(&self) -> String {
        format!("ollama-node-{}-{}", self.node_id, self.role)
    }

    pub(crate) fn upstream_url(&self) -> String {
        format!("{}/v1", self.origin)
    }
}

pub(crate) fn source_for_url(upstream: &str) -> Option<Source> {
    sources().into_iter().find(|source| source.scheduler_ready && source.upstream_url() == upstream)
}

pub(crate) fn loaded_digest<'a>(models: &'a Value, name: &str) -> Option<&'a str> {
    models["models"].as_array()?.iter()
        .find(|row| row["name"] == name || row["model"] == name)?
        ["digest"].as_str().filter(|digest| !digest.is_empty())
}

type Sources = Vec<Source>;
static CATALOG: OnceLock<RwLock<Sources>> = OnceLock::new();
static ACTIVE_OCR: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn ocr_active(id: &str) -> bool {
    ACTIVE_OCR.lock().unwrap().as_ref().is_some_and(|nodes| nodes.contains_key(id))
}

struct OcrGuard(String);
impl OcrGuard {
    fn begin(id: String) -> Self {
        *ACTIVE_OCR.lock().unwrap().get_or_insert_with(HashMap::new).entry(id.clone()).or_default() += 1;
        Self(id)
    }
}
impl Drop for OcrGuard {
    fn drop(&mut self) {
        let mut state = ACTIVE_OCR.lock().unwrap();
        let nodes = state.as_mut().unwrap();
        let count = nodes.get_mut(&self.0).unwrap();
        *count -= 1;
        if *count == 0 {
            nodes.remove(&self.0);
        }
    }
}

pub(crate) fn sources() -> Sources {
    CATALOG
        .get_or_init(Default::default)
        .read()
        .unwrap()
        .clone()
}

pub(super) fn withdraw(id: &str) {
    CATALOG.get_or_init(Default::default).write().unwrap().retain(|source| source.node_id != id);
}

pub(crate) fn routable(id: &str) -> bool {
    CATALOG
        .get_or_init(Default::default)
        .read()
        .unwrap()
        .iter()
        .any(|source| source.scheduler_ready && id == source.upstream_id())
}

#[derive(sqlx::FromRow)]
struct Node {
    node_id: String,
    owner: String,
    name: String,
    profile: String,
    images: Value,
    state: String,
    placement: Option<String>,
    nfs: bool,
    weight_reconfiguring: bool,
    delete_weights: bool,
    last_error: Option<String>,
    updated_at: DateTime<Utc>,
}

impl Node {
    fn origin(&self, role: &str) -> String {
        format!(
            "{}/nodes/{}/ollama-bundle/{}/{role}",
            crate::managed_nodes::origin(),
            self.node_id,
            self.owner
        )
    }

    fn view(&self) -> Value {
        json!({
            "node_id":self.node_id, "name":self.name, "profile":self.profile, "state":self.state,
            "placement":self.placement, "nfs_available":self.nfs,
            "weight_reconfiguring":self.weight_reconfiguring,
            "last_error":self.last_error,"updated_at":self.updated_at,
            "can_delete_weights":self.placement.as_deref()==Some("managed"),
            "roles": ROLES.map(|(role,port)|json!({
                "role":role,"port":(self.placement.as_deref()==Some("managed")).then_some(port),
                "upstream_id":format!("ollama-node-{}-{role}",self.node_id),
                "model_prefix":format!("ollama-node-{}-{role}",self.node_id),
                "endpoint":"http://v-scheduler:8080/v1"
            })),
        })
    }
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("Ollama node client")
    })
}

fn unavailable_node() -> Error {
    Error(StatusCode::SERVICE_UNAVAILABLE, "OLLAMA_NODE_UNAVAILABLE")
}

fn missing() -> Error {
    Error(StatusCode::NOT_FOUND, "OLLAMA_NODE_NOT_FOUND")
}

async fn get(db: &PgPool, id: &str) -> Api<Node> {
    sqlx::query_as("SELECT * FROM vrs_ollama_nodes WHERE node_id=$1 AND state<>'removed'")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(unavailable)?
        .ok_or_else(missing)
}

async fn manage(app: &App, headers: &HeaderMap) -> Api<()> {
    require(&auth(app, headers).await?, "admin")
}

async fn deployment_progress() -> Value {
    let response = client()
        .get(format!("{}/ollama-bundle-progress", crate::managed_nodes::origin()))
        .timeout(Duration::from_secs(2))
        .send()
        .await;
    match response.and_then(reqwest::Response::error_for_status) {
        Ok(response) => response.json().await.unwrap_or_default(),
        Err(_) => Value::Null,
    }
}

fn view_with_progress(node: &Node, progress: &Value) -> Value {
    let mut view = node.view();
    if node.state == "pending" {
        view["deployment_progress"] = progress.get(&node.node_id).cloned().unwrap_or_else(|| {
            json!({"phase":"queued","images_ready":0,"images_total":2,"image_step":null,"bytes_processed":null,"bytes_total":null})
        });
    }
    view
}

pub(super) async fn list(State(app): State<App>, headers: HeaderMap) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    let nodes: Vec<Node> = sqlx::query_as(
        "SELECT * FROM vrs_ollama_nodes WHERE state<>'removed' ORDER BY name, node_id LIMIT 200",
    )
    .fetch_all(&app.db)
    .await
    .map_err(unavailable)?;
    let progress = if nodes.iter().any(|node| node.state == "pending") {
        deployment_progress().await
    } else {
        Value::Null
    };
    Ok(ok(json!({"items":nodes.iter().map(|node| view_with_progress(node, &progress)).collect::<Vec<_>>()})))
}

pub(super) async fn status(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    let node = get(&app.db, &id).await?;
    let progress = if node.state == "pending" { deployment_progress().await } else { Value::Null };
    Ok(ok(view_with_progress(&node, &progress)))
}

#[derive(Deserialize)]
pub(super) struct DeployOptions {
    mode: Option<Placement>,
}

pub(super) async fn deploy(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(options): Query<DeployOptions>,
    headers: HeaderMap,
) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    if !crate::managed_nodes::enabled() {
        return Err(unavailable_node());
    }
    let inventory = super::backend_deployments::managed_inventory().await?;
    let node = inventory
        .iter()
        .find(|n| n["id"] == id)
        .ok_or_else(missing)?;
    let profile = node["profile"]
        .as_str()
        .filter(|profile| wire::PROFILES.contains(profile))
        .ok_or(Error(StatusCode::CONFLICT, "OLLAMA_NODE_USE_FIXED_PROFILE"))?;
    let host = node["host"]
        .as_str()
        .filter(|s| s.parse::<Ipv4Addr>().is_ok())
        .ok_or_else(invalid)?;
    let catalog: HashMap<String, Images> =
        serde_json::from_str(&std::env::var("SCHEDULER_OLLAMA_NODE_IMAGES").unwrap_or_default())
            .map_err(|_| {
                Error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "OLLAMA_NODE_IMAGE_CATALOG_MISSING",
                )
            })?;
    let images = catalog
        .get(profile)
        .ok_or(Error(StatusCode::CONFLICT, "OLLAMA_NODE_IMAGE_UNAVAILABLE"))?;
    let requested = options.mode.map(Placement::as_str);
    let result=sqlx::query("INSERT INTO vrs_ollama_nodes(node_id,owner,name,host,profile,images,state,placement)
          VALUES ($1,$2,$3,$4,$5,$6,'pending',coalesce($7,'managed'))
          ON CONFLICT(node_id) DO UPDATE SET state='pending',name=excluded.name,delete_weights=false,last_error=NULL,updated_at=now(),
            images=CASE WHEN vrs_ollama_nodes.state='removed' THEN excluded.images ELSE vrs_ollama_nodes.images END,
            placement=CASE WHEN vrs_ollama_nodes.state='removed' THEN excluded.placement
                ELSE coalesce(vrs_ollama_nodes.placement,excluded.placement) END
          WHERE (vrs_ollama_nodes.state IN ('failed','removed')
                OR (vrs_ollama_nodes.state='ready' AND vrs_ollama_nodes.last_error IS NOT NULL))
                AND vrs_ollama_nodes.profile=excluded.profile
                AND vrs_ollama_nodes.host=excluded.host
                AND ($7 IS NULL OR vrs_ollama_nodes.state='removed'
                     OR vrs_ollama_nodes.placement IS NULL OR vrs_ollama_nodes.placement=$7)")
        .bind(&id).bind(Uuid::new_v4().simple().to_string()).bind(node["name"].as_str().unwrap_or(&id))
        .bind(host).bind(profile).bind(json!(images)).bind(requested).execute(&app.db).await.map_err(unavailable)?;
    let row = get(&app.db, &id).await?;
    if requested.is_some_and(|mode| row.placement.as_deref().is_some_and(|current| current != mode)) {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_MODE_CONFLICT"));
    }
    if result.rows_affected() == 0 && !matches!(row.state.as_str(), "ready" | "pending") {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_BUSY"));
    }
    Ok(ok(row.view()))
}

#[derive(Deserialize)]
pub(super) struct Delete {
    delete_weights: Option<bool>,
}

pub(super) async fn remove(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(input): Query<Delete>,
    headers: HeaderMap,
) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    let row = get(&app.db, &id).await?;
    let purge = input.delete_weights.unwrap_or(row.delete_weights);
    if purge && row.placement.as_deref() != Some("managed") {
        return Err(Error(
            StatusCode::CONFLICT,
            "OLLAMA_NODE_WEIGHT_PURGE_UNSUPPORTED",
        ));
    }
    if matches!(row.state.as_str(), "pending" | "removing") {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_BUSY"));
    }
    let mut tx = app.db.begin().await.map_err(unavailable)?;
    let affected=sqlx::query("UPDATE vrs_ollama_nodes SET state='removing', delete_weights=$3, last_error=NULL,updated_at=now()
                                    WHERE node_id=$1 AND state=$2")
        .bind(&id).bind(&row.state).bind(purge).execute(&mut *tx).await.map_err(unavailable)?;
    if affected.rows_affected() == 0 {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_BUSY"));
    }
    drop_catalog(&id);
    // The gateway refuses new requests immediately. Existing work is checked again
    // in the reconciler before the worker receives a remove command.
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(get(&app.db, &id).await?.view()))
}

fn drop_catalog(id: &str) {
    CATALOG
        .get_or_init(Default::default)
        .write()
        .unwrap()
        .retain(|s| s.node_id != id);
}

async fn operation(row: &Node, action: &str) -> Result<Runtime, String> {
    let bundle = Bundle {
        owner: row.owner.clone(),
        profile: row.profile.clone(),
        images: serde_json::from_value(row.images.clone())
            .map_err(|_| "OLLAMA_NODE_IMAGE_UNAVAILABLE".to_owned())?,
        hf_mirror: std::env::var("HF_MIRROR_ENABLED")
            .is_ok_and(|value| matches!(value.as_str(), "true" | "1" | "yes"))
            .then(|| {
                std::env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://hf-mirror.com".into())
            }),
    };
    let endpoint = format!(
        "{}/nodes/{}/ollama-bundle",
        crate::managed_nodes::origin(),
        row.node_id
    );
    let response=client().post(endpoint).timeout(Duration::from_secs(if action=="deploy" {3900} else {105}))
        .json(&json!({"action":action,"bundle":bundle,"placement":row.placement,"delete_weights":row.delete_weights}))
        .send().await.map_err(|_|"OLLAMA_NODE_UNAVAILABLE".to_owned())?;
    let status = response.status();
    let value = response
        .json::<Value>()
        .await
        .map_err(|_| "OLLAMA_NODE_UNAVAILABLE".to_owned())?;
    if status.is_success() && value.get("placement").is_some() {
        return serde_json::from_value(value).map_err(|_| "OLLAMA_NODE_UNAVAILABLE".into());
    }
    let message = value["msg"].as_str().unwrap_or_default();
    Err(match message {
        "ollama_node_owned" => "OLLAMA_NODE_OWNERSHIP_CONFLICT",
        "ollama_node_port_busy" => "OLLAMA_NODE_PORT_IN_USE",
        "ollama_node_target_is_local" => "OLLAMA_NODE_TARGET_IS_LOCAL",
        "ollama_node_identity_check_failed" => "OLLAMA_NODE_IDENTITY_CHECK_FAILED",
        "ollama_node_start_failed" => "OLLAMA_NODE_START_FAILED",
        "ollama_node_profile_mismatch" => "OLLAMA_NODE_PROFILE_MISMATCH",
        "ollama_node_existing_unavailable" => "OLLAMA_NODE_EXISTING_UNAVAILABLE",
        "ollama_node_ambiguous" => "OLLAMA_NODE_EXISTING_AMBIGUOUS",
        "backend_image_pull_failed" => "OLLAMA_NODE_IMAGE_PULL_FAILED",
        _ => "OLLAMA_NODE_UNAVAILABLE",
    }
    .into())
}

async fn active(row: &Node) -> bool {
    let base = format!("ollama-node-{}-", row.node_id);
    if ocr_active(&row.node_id) || crate::router::remote_ollama_inflight(&base) {
        return true;
    }
    let tasks = client()
        .get(format!("{}/api/v1/tasks", row.origin("hub")))
        .timeout(Duration::from_secs(20))
        .send()
        .await;
    if let Ok(response) = tasks {
        if let Ok(value) = response.json::<Value>().await {
            if let Some(items) = value.as_array() {
                return items
                    .iter()
                    .any(|item| !matches!(item["phase"].as_str(), Some("READY" | "FAILED")));
            }
        }
    }
    false
}

async fn step(db: PgPool, row: Node) {
    if row.state == "ready" && row.weight_reconfiguring {
        withdraw(&row.node_id);
        if active(&row).await || transfers::active(&db, &row.node_id).await.unwrap_or(true) {
            let _ = sqlx::query("UPDATE vrs_ollama_nodes SET updated_at=now() WHERE node_id=$1 AND state='ready'")
                .bind(&row.node_id).execute(&db).await;
            return;
        }
        if operation(&row, "remove").await.is_ok() {
            let _ = sqlx::query("UPDATE vrs_ollama_nodes SET state='pending',nfs=false,last_error=NULL,updated_at=now()
                    WHERE node_id=$1 AND state='ready' AND weight_reconfiguring")
                .bind(&row.node_id).execute(&db).await;
        } else {
            let _ = sqlx::query("UPDATE vrs_ollama_nodes SET updated_at=now() WHERE node_id=$1 AND state='ready'")
                .bind(&row.node_id).execute(&db).await;
        }
        return;
    }
    let requested = match row.state.as_str() {
        "pending" => "deploy",
        "removing" => "remove",
        _ => "inspect",
    };
    let result = if requested == "remove"
        && (active(&row).await || transfers::active(&db, &row.node_id).await.unwrap_or(true))
    {
        Err("OLLAMA_NODE_TASKS_ACTIVE".into())
    } else {
        operation(&row, requested).await
    };
    let (state, placement, nfs, error) = match result {
        Ok(runtime) if requested == "remove" => ("removed", Some(runtime.placement), false, None),
        Ok(runtime) if runtime.running => ("ready", Some(runtime.placement), runtime.nfs, None),
        _ if requested == "inspect" => {
            ("ready", None, false, Some("OLLAMA_NODE_UNAVAILABLE".into()))
        }
        Err(error) => (
            if requested == "remove" {
                "remove_failed"
            } else {
                "failed"
            },
            None,
            false,
            Some(error),
        ),
        _ => (
            "failed",
            None,
            false,
            Some("OLLAMA_NODE_UNAVAILABLE".into()),
        ),
    };
    let placement = placement.map(Placement::as_str);
    let ollama_ready = state == "ready" && error.is_none();
    let scheduler_ready = if ollama_ready {
        let report: Option<Value> = sqlx::query_scalar(
            "SELECT n.report FROM vrs_node_settings d JOIN vrs_nodes n ON n.id=d.node_id
             WHERE d.definition->>'discovery_source'='modelinfer'
               AND d.definition->>'discovery_id'=$1 AND n.management_enabled AND NOT n.draining
               AND n.heartbeat > now()-interval '12 seconds'",
        )
        .bind(&row.node_id)
        .fetch_optional(&db)
        .await
        .ok()
        .flatten();
        report.is_some_and(|report| report["observed_at"].is_string() && report_fresh(&report))
    } else {
        false
    };
    let receipt=sqlx::query("UPDATE vrs_ollama_nodes SET state=$3,placement=coalesce($4,placement),nfs=$5,last_error=$6,updated_at=now(),
                             weight_reconfiguring=CASE WHEN state='pending' AND $3='ready' THEN false ELSE weight_reconfiguring END
                             WHERE node_id=$1 AND state=$2 AND weight_reconfiguring=$7")
        .bind(&row.node_id).bind(&row.state).bind(state).bind(placement).bind(nfs).bind(&error).bind(row.weight_reconfiguring)
        .execute(&db).await;
    if receipt.is_ok_and(|r| r.rows_affected() == 1) {
        let mut sources = CATALOG.get_or_init(Default::default).write().unwrap();
        sources.retain(|s| s.node_id != row.node_id);
        if ollama_ready {
            sources.extend(ROLES.map(|(role, _)| Source {
                node_id: row.node_id.clone(),
                name: row.name.clone(),
                role,
                origin: row.origin(role),
                scheduler_ready,
            }));
        }
    }
}

pub(super) fn run(db: PgPool) {
    transfers::run(db.clone());
    tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        let mut running = std::collections::HashSet::new();
        loop {
            while let Some(result) = tasks.try_join_next() {
                if let Ok(id) = result {
                    running.remove(&id);
                }
            }
            if running.len() < 4 {
                let rows: Vec<Node>=sqlx::query_as("SELECT * FROM vrs_ollama_nodes
                      WHERE state IN ('pending','removing') OR (state='ready' AND updated_at < now()-interval '30 seconds')
                      ORDER BY CASE WHEN state='ready' THEN 1 ELSE 0 END, updated_at LIMIT 40")
                    .fetch_all(&db).await.unwrap_or_default();
                for row in rows {
                    if running.len() >= 4 {
                        break;
                    }
                    if running.insert(row.node_id.clone()) {
                        let id = row.node_id.clone();
                        let db = db.clone();
                        tasks.spawn(async move {
                            step(db, row).await;
                            id
                        });
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OcrInput {
    model: String,
    image: String,
    prompt: String,
}

pub(super) async fn ocr(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Api<Json<Value>> {
    manage(&app, request.headers()).await?;
    let node = get(&app.db, &id).await?;
    if node.state != "ready" || node.last_error.is_some() || node.weight_reconfiguring {
        return Err(unavailable_node());
    }
    let _guard = OcrGuard::begin(id.clone());
    if transfers::active(&app.db, &id).await? {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_TRANSFER_BUSY"));
    }
    let bytes = to_bytes(request.into_body(), 14 << 20)
        .await
        .map_err(|_| Error(StatusCode::PAYLOAD_TOO_LARGE, "OLLAMA_OCR_IMAGE_TOO_LARGE"))?;
    let input: OcrInput = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if input.model.is_empty() || input.model.len() > 256 ||
        !input.model.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b)) ||
        input.prompt.trim().is_empty() || input.prompt.len() > 1024 {
        return Err(invalid());
    }
    let image = STANDARD.decode(&input.image).map_err(|_| invalid())?;
    if image.len() > 10 << 20 {
        return Err(Error(StatusCode::PAYLOAD_TOO_LARGE, "OLLAMA_OCR_IMAGE_TOO_LARGE"));
    }
    if !image.starts_with(b"\x89PNG\r\n\x1a\n") && !image.starts_with(b"\xff\xd8\xff")
        && !(image.starts_with(b"RIFF") && image.get(8..12) == Some(b"WEBP".as_slice())) {
        return Err(invalid());
    }
    let failed = || Error(StatusCode::BAD_GATEWAY, "OLLAMA_OCR_INFERENCE_FAILED");
    let output = client()
        .post(format!("{}/buffered-ocr", node.origin("qa")))
        .json(&json!({
            "model": input.model, "stream": false,
            "messages": [{"role": "user", "content": input.prompt, "images": [input.image]}],
            "options": {"num_ctx": 4096, "num_predict": 2048}
        }))
        .send().await.map_err(|_| failed())?;
    if !output.status().is_success() {
        return Err(failed());
    }
    let output: Value = output.json().await.map_err(|_| failed())?;
    let text = output["message"]["content"].as_str().ok_or_else(failed)?;
    Ok(ok(json!({"text": text})))
}

pub(super) async fn management(
    State(app): State<App>,
    Path(params): Path<HashMap<String, String>>,
    request: Request,
) -> Api<Response> {
    manage(&app, request.headers()).await?;
    let id = params.get("id").ok_or_else(invalid)?.clone();
    let path = request
        .uri()
        .path()
        .splitn(4, '/')
        .nth(3)
        .ok_or_else(invalid)?
        .to_owned();
    let row = get(&app.db, &id).await?;
    if row.state != "ready" || row.last_error.is_some() {
        return Err(unavailable_node());
    }
    if request.method() != Method::GET && transfers::active(&app.db, &id).await? {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_TRANSFER_BUSY"));
    }
    let (parts, body) = request.into_parts();
    let method = &parts.method;
    let target = match (method.as_str(), path.as_str()) {
        ("GET", "models") | ("DELETE", "models") => ("hub", "api/v1/models".to_owned()),
        ("GET", "models/files") => ("hub", "api/v1/models/files".to_owned()),
        ("GET", "downloads") => ("hub", "api/v1/tasks".to_owned()),
        ("POST", "downloads") => ("hub", "api/v1/models/pull".to_owned()),
        ("POST", "models/update") => ("hub", "api/v1/models/update".to_owned()),
        ("POST", "models/check-update") => ("hub", "api/v1/models/check-update".to_owned()),
        ("GET", "runtime") => ("hub", "api/v1/ollama/runtime".to_owned()),
        ("GET", path) if path.starts_with("downloads/") => (
            "hub",
            path.replacen("downloads/", "api/v1/tasks/detail/", 1),
        ),
        ("POST", path) if path.starts_with("runtime/") => {
            let (role, action) = path["runtime/".len()..]
                .split_once('/')
                .ok_or_else(invalid)?;
            if !ROLES.iter().any(|(allowed, _)| *allowed == role)
                || !matches!(action, "start" | "stop")
            {
                return Err(invalid());
            }
            (
                "hub",
                format!("api/v1/inference-services/v-scheduler-ollama-{role}/models/{action}"),
            )
        }
        _ => return Err(missing()),
    };
    if *method == Method::DELETE && active(&row).await {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_TASKS_ACTIVE"));
    }
    let bytes = to_bytes(body, 2 << 20).await.map_err(|_| invalid())?;
    let mut url = format!("{}/{}", row.origin(target.0), target.1);
    if let Some(query) = parts.uri.query() {
        url.push('?');
        url.push_str(query);
    }
    let request = client().request(parts.method, url);
    let request = if path.starts_with("runtime/") && path.ends_with("/start") {
        request
    } else {
        request.timeout(Duration::from_secs(100))
    };
    let response = request
        .header(header::CONTENT_TYPE, "application/json")
        .body(bytes)
        .send()
        .await
        .map_err(|_| unavailable_node())?;
    let status = response.status();
    if !status.is_success() {
        return Err(Error(status, "OLLAMA_NODE_MODEL_OPERATION_FAILED"));
    }
    let mut data: Value = response.json().await.map_err(|_| unavailable_node())?;
    if path == "runtime" {
        if let Some(runtimes) = data["runtimes"].as_array_mut() {
            for runtime in runtimes {
                if let Some(role) = runtime["id"].as_str() {
                    runtime["gateway_reachable"] = json!(crate::router::remote_ollama_reachable(&id, role));
                }
            }
        }
    }
    if path.starts_with("runtime/") {
        crate::router::refresh_remote_ollama().await;
    }
    Ok(ok(data).into_response())
}
