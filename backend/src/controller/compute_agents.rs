use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    sync::{Arc, OnceLock},
    time::Duration,
};

const IMAGE_STUDIO: &str = "com.ictrek.image-studio";
const DISCOVERY_SOURCE: &str = "modelinfer";
const GPU_PROFILES: [&str; 5] = [
    "amd-cuda",
    "arm-cuda",
    "jetson-orin",
    "jetson-thor",
    "dgx-spark",
];

#[derive(sqlx::FromRow)]
struct AgentRow {
    node_id: String,
    enrollment_id: Option<String>,
    state: String,
    last_error: Option<String>,
    retry_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct RegistrationRow {
    enrollment_id: String,
    node_id: String,
    state: String,
    version: i64,
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(600))
            .build()
            .expect("local node manager client")
    })
}

fn map_node_error(value: &Value) -> &'static str {
    match value["msg"].as_str().unwrap_or_default() {
        "compute_agent_config_missing" => "COMPUTE_AGENT_CONFIG_MISSING",
        "compute_agent_image_missing" => "COMPUTE_AGENT_IMAGE_MISSING",
        "compute_agent_image_unavailable" => "COMPUTE_AGENT_IMAGE_UNAVAILABLE",
        "compute_agent_conflict" => "COMPUTE_AGENT_CONFLICT",
        "compute_agent_controller_unavailable" => "COMPUTE_AGENT_CONTROLLER_UNAVAILABLE",
        "invalid_compute_agent_id" | "invalid_compute_agent_token"
        | "invalid_compute_agent_name" => "COMPUTE_AGENT_INVALID_REQUEST",
        "compute_agent_operation_failed" => "COMPUTE_AGENT_OPERATION_FAILED",
        _ => match value["code"].as_i64() {
            Some(20702) => "NODE_NOT_FOUND",
            Some(20704) => "NODE_SSH_UNREACHABLE",
            _ => "COMPUTE_AGENT_OPERATION_FAILED",
        },
    }
}

pub(super) fn dispatch_ready(report: &Value) -> bool {
    report_fresh(report) && report["application_backend_dispatch"] == true
        && report["arch"].is_string()
}

fn owns_registration(auto: &AgentRow, registration: &RegistrationRow) -> bool {
    auto.node_id == registration.node_id
        && auto.enrollment_id.as_deref() == Some(registration.enrollment_id.as_str())
}

fn may_auto_approve(last_error: Option<&str>) -> bool {
    last_error != Some("NODE_REVOKED")
}

#[derive(Debug, PartialEq, Eq)]
enum TicketState {
    Usable,
    Used,
    Revoked,
    Recreate,
}

fn ticket_state(ticket: Option<(bool, bool, bool)>) -> TicketState {
    match ticket {
        Some((_, true, _)) => TicketState::Revoked,
        Some((true, _, _)) => TicketState::Used,
        Some((false, false, true)) => TicketState::Usable,
        _ => TicketState::Recreate,
    }
}

fn approval_capacities(profile: &str, sample: &Value) -> Option<Resources> {
    let mut capacities = crate::local::capacity(sample)?;
    if GPU_PROFILES.contains(&profile) {
        if capacities.gpu_slots < 1 {
            return None;
        }
    } else {
        capacities.gpu_slots = 0;
        capacities.gpu_memory_mib = 0;
    }
    Some(capacities)
}

async fn node_manager(
    _app: &App,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, &'static str> {
    let mut request = client()
        .request(method, format!("{}{}", crate::managed_nodes::origin(), path));
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.map_err(|_| "NODE_MANAGER_UNAVAILABLE")?;
    let status = response.status();
    let value = response
        .json::<Value>()
        .await
        .map_err(|_| "NODE_MANAGER_INVALID_RESPONSE")?;
    if value["code"].as_i64().is_some_and(|code| code != 0) {
        return Err(map_node_error(&value));
    }
    if !status.is_success() {
        return Err("NODE_MANAGER_UNAVAILABLE");
    }
    Ok(value)
}

fn internal_principal() -> Principal {
    Principal {
        token: String::new(),
        role: "admin".into(),
        app_id: "v-scheduler.auto".into(),
        node_id: String::new(),
        delegated_executors: Vec::new(),
        permit_executors: Vec::new(),
    }
}

fn agent_node_id(target_id: &str) -> String {
    let direct = format!("compute-{target_id}");
    if direct.len() <= 48 {
        return direct;
    }
    let digest = format!("{:x}", Sha256::digest(target_id.as_bytes()));
    format!("compute-{}", &digest[..16])
}

fn bounded_text(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars().filter(|ch| !ch.is_control()) {
        if out.len() + ch.len_utf8() > 128 {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

fn display_name(name: &str, target_id: &str) -> String {
    let cleaned = bounded_text(name);
    if cleaned.is_empty() {
        bounded_text(target_id)
    } else {
        cleaned
    }
}

async fn node_names(app: &App) -> HashMap<String, String> {
    let Ok(Value::Array(items)) = node_manager(app, reqwest::Method::GET, "/nodes", None).await
    else {
        return HashMap::new();
    };
    items
        .into_iter()
        .filter_map(|node| {
            let id = node["id"].as_str()?.to_owned();
            let name = node["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&id)
                .to_owned();
            Some((id, name))
        })
        .collect()
}

async fn set_state(
    app: &App,
    target_id: &str,
    state: &str,
    error: Option<&str>,
    retry_seconds: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE vrs_compute_agents
         SET state=$2,last_error=$3,updated_at=now(),retry_at=now()+$4*interval '1 second'
         WHERE target_id=$1",
    )
    .bind(target_id)
    .bind(state)
    .bind(error)
    .bind(retry_seconds)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn fail(app: &App, target_id: &str, error: &str, retry_seconds: i64) -> anyhow::Result<()> {
    set_state(app, target_id, "failed", Some(error), retry_seconds).await
}

async fn registration(app: &App, target_id: &str) -> anyhow::Result<Option<RegistrationRow>> {
    sqlx::query_as::<_, RegistrationRow>(
        "SELECT r.enrollment_id,r.node_id,r.state,r.version
         FROM vrs_worker_registrations r
         JOIN vrs_enrollments e ON e.id=r.enrollment_id
         WHERE e.discovery_source=$1 AND e.discovery_id=$2
         ORDER BY (r.state='revoked'),r.updated_at DESC
         LIMIT 1",
    )
    .bind(DISCOVERY_SOURCE)
    .bind(target_id)
    .fetch_optional(&app.db)
    .await
    .map_err(Into::into)
}

async fn issue_invitation(
    app: &App,
    target_id: &str,
    node_id: &str,
) -> Result<management::IssuedEnrollment, &'static str> {
    management::issue_enrollment(
        app,
        &internal_principal(),
        node_id,
        3600,
        DISCOVERY_SOURCE,
        target_id,
        false,
    )
    .await
    .map_err(|error| error.1)
}

async fn fail_agent_row(
    app: &App,
    target_id: &str,
    node_id: &str,
    error: &str,
    retry_seconds: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO vrs_compute_agents(target_id,node_id,state,last_error,retry_at)
         VALUES($1,$2,'failed',$3,now()+$4*interval '1 second')
         ON CONFLICT(target_id) DO UPDATE SET
           node_id=excluded.node_id,state='failed',last_error=excluded.last_error,
           retry_at=excluded.retry_at,updated_at=now()",
    )
    .bind(target_id)
    .bind(node_id)
    .bind(error)
    .bind(retry_seconds)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn ensure_agent(
    app: &App,
    target_id: &str,
    node_id: &str,
    name: &str,
    enrollment_token: Option<&str>,
) -> Result<(), &'static str> {
    node_manager(
        app,
        reqwest::Method::POST,
        &format!("/nodes/{target_id}/compute-agent"),
        Some(json!({
            "action": "ensure",
            "agent_id": node_id,
            "display_name": name,
            "enrollment_token": enrollment_token,
        })),
    )
    .await
    .map(|_| ())
}

async fn start_new_enrollment(
    app: &App,
    target_id: &str,
    node_id: &str,
    name: &str,
) -> anyhow::Result<()> {
    let issued = match issue_invitation(app, target_id, node_id).await {
        Ok(issued) => issued,
        Err(code) => {
            fail_agent_row(app, target_id, node_id, code, 30).await?;
            return Ok(());
        }
    };
    sqlx::query(
        "INSERT INTO vrs_compute_agents(target_id,node_id,enrollment_id,state,last_error,retry_at)
         VALUES($1,$2,$3,'deploying',NULL,now())
         ON CONFLICT(target_id) DO UPDATE SET
           node_id=excluded.node_id,enrollment_id=excluded.enrollment_id,
           state='deploying',last_error=NULL,retry_at=now(),updated_at=now()",
    )
    .bind(target_id)
    .bind(node_id)
    .bind(&issued.id)
    .execute(&app.db)
    .await?;
    match ensure_agent(app, target_id, node_id, name, Some(&issued.enrollment_token)).await {
        Ok(()) => set_state(app, target_id, "waiting", None, 5).await?,
        Err(code) => fail(app, target_id, code, 15).await?,
    }
    Ok(())
}

async fn reconcile_target(
    app: &App,
    target_id: &str,
    name: &str,
    profile: &str,
) -> anyhow::Result<()> {
    let auto = sqlx::query_as::<_, AgentRow>(
        "SELECT node_id,enrollment_id,state,last_error,retry_at
         FROM vrs_compute_agents WHERE target_id=$1",
    )
    .bind(target_id)
    .fetch_optional(&app.db)
    .await?;
    let registration = registration(app, target_id).await?;
    if let Some(registration) = registration {
        match auto {
            None => {
                if registration.state == "revoked" {
                    fail_agent_row(
                        app,
                        target_id,
                        &registration.node_id,
                        "NODE_REVOKED",
                        60,
                    )
                    .await?;
                }
                return Ok(());
            }
            Some(auto) if !owns_registration(&auto, &registration) => {
                if registration.state == "revoked" {
                    fail(app, target_id, "NODE_REVOKED", 60).await?;
                } else {
                    // A manually enrolled Agent owns this target; drop stale auto state.
                    sqlx::query("DELETE FROM vrs_compute_agents WHERE target_id=$1")
                        .bind(target_id)
                        .execute(&app.db)
                        .await?;
                }
                return Ok(());
            }
            Some(auto) => {
                return reconcile_registration(app, target_id, name, profile, auto, registration)
                    .await;
            }
        }
    }

    let Some(auto) = auto else {
        let node_id = agent_node_id(target_id);
        start_new_enrollment(app, target_id, &node_id, &display_name(name, target_id)).await?;
        return Ok(());
    };
    if auto.last_error.as_deref() == Some("NODE_REVOKED") {
        return Ok(());
    }
    if auto.state == "failed"
        && auto
            .retry_at
            .is_some_and(|retry_at| retry_at > Utc::now())
    {
        return Ok(());
    }
    if matches!(auto.state.as_str(), "approved" | "ready") {
        fail(app, target_id, "AGENT_REGISTRATION_MISSING", 60).await?;
        return Ok(());
    }
    if let Some(enrollment_id) = &auto.enrollment_id {
        let ticket: Option<(bool, bool, bool)> = sqlx::query_as(
            "SELECT used_at IS NOT NULL, revoked_at IS NOT NULL, expires_at>now()
             FROM vrs_enrollments WHERE id=$1",
        )
        .bind(enrollment_id)
        .fetch_optional(&app.db)
        .await?;
        match ticket_state(ticket) {
            TicketState::Usable => {}
            TicketState::Revoked => {
                return fail(app, target_id, "ENROLLMENT_REVOKED", 60).await;
            }
            TicketState::Used => {
                fail(app, target_id, "AGENT_REGISTRATION_MISSING", 60).await?;
                return Ok(());
            }
            TicketState::Recreate => {
                let removed = node_manager(
                    app,
                    reqwest::Method::POST,
                    &format!("/nodes/{target_id}/compute-agent"),
                    Some(json!({"action":"remove","agent_id":auto.node_id})),
                )
                .await;
                if let Err(code) = removed {
                    fail(app, target_id, code, 15).await?;
                    return Ok(());
                }
                start_new_enrollment(app, target_id, &auto.node_id, &display_name(name, target_id))
                    .await?;
                return Ok(());
            }
        }
    }
    match ensure_agent(app, target_id, &auto.node_id, &display_name(name, target_id), None).await {
        Ok(()) => {
            set_state(app, target_id, "waiting", None, 5).await?;
        }
        Err("COMPUTE_AGENT_CONFIG_MISSING") => {
            if let Some(enrollment_id) = &auto.enrollment_id {
                sqlx::query(
                    "UPDATE vrs_enrollments SET revoked_at=now()
                     WHERE id=$1 AND used_at IS NULL AND revoked_at IS NULL",
                )
                .bind(enrollment_id)
                .execute(&app.db)
                .await?;
            }
            start_new_enrollment(app, target_id, &auto.node_id, &display_name(name, target_id))
                .await?;
        }
        Err(code) => fail(app, target_id, code, 15).await?,
    }
    Ok(())
}

async fn reconcile_registration(
    app: &App,
    target_id: &str,
    name: &str,
    profile: &str,
    auto: AgentRow,
    registration: RegistrationRow,
) -> anyhow::Result<()> {
    if auto
        .retry_at
        .is_some_and(|retry_at| retry_at > Utc::now())
        && auto.state == "failed"
        && auto.last_error.as_deref() != Some("NODE_REVOKED")
    {
        return Ok(());
    }
    match registration.state.as_str() {
        "revoked" => {
            fail(app, target_id, "NODE_REVOKED", 60).await?;
        }
        "pending" => {
            if !may_auto_approve(auto.last_error.as_deref()) {
                return Ok(());
            }
            let sample = match node_manager(
                app,
                reqwest::Method::GET,
                &format!("/nodes/{target_id}/resources"),
                None,
            )
            .await
            {
                Ok(sample) => sample,
                Err(code) => {
                    fail(app, target_id, code, 15).await?;
                    return Ok(());
                }
            };
            let Some(capacities) = approval_capacities(profile, &sample) else {
                fail(app, target_id, "NODE_RESOURCE_SAMPLE_UNAVAILABLE", 15).await?;
                return Ok(());
            };
            match management::auto_approve_node(
                app.clone(),
                auto.node_id.clone(),
                display_name(name, target_id),
                registration.version,
                capacities,
            )
            .await
            {
                Ok(_) => set_state(app, target_id, "approved", None, 5).await?,
                Err(error) => {
                    let code = match error.1 {
                        "MANAGEMENT_VERSION_CONFLICT" => "MANAGEMENT_VERSION_CONFLICT",
                        "DISCOVERY_NODE_ALREADY_BOUND" => "DISCOVERY_NODE_ALREADY_BOUND",
                        "NODE_HAS_UNSTOPPED_EXECUTION" => "NODE_HAS_UNSTOPPED_EXECUTION",
                        _ => "NODE_APPROVE_FAILED",
                    };
                    fail(app, target_id, code, 10).await?;
                }
            }
        }
        "approved" => {
            let row: Option<(bool, bool, Value)> = sqlx::query_as(
                "SELECT management_enabled AND NOT draining,
                        COALESCE(heartbeat>now()-interval '12 seconds',false),report
                 FROM vrs_nodes WHERE id=$1",
            )
            .bind(&auto.node_id)
            .fetch_optional(&app.db)
            .await?;
            if row.as_ref().is_some_and(|(enabled, fresh, report)| {
                *enabled && *fresh && dispatch_ready(report)
            }) {
                if auto.state != "ready" {
                    set_state(app, target_id, "ready", None, 30).await?;
                }
                return Ok(());
            }
            if auto.last_error.as_deref() == Some("WAITING_NODE_HEARTBEAT")
                && auto.retry_at.is_some_and(|at| at > Utc::now()) {
                return Ok(());
            }
            // Do not restart drained nodes or replace a worker's established identity.
            if row.is_some_and(|(enabled, fresh, _)| enabled && !fresh) {
                if let Err(code) = ensure_agent(app, target_id, &auto.node_id,
                    &display_name(name, target_id), None).await {
                    return fail(app, target_id, code, 30).await;
                }
            }
            set_state(app, target_id, "approved", Some("WAITING_NODE_HEARTBEAT"), 30).await?;
        }
        _ => {}
    }
    Ok(())
}

async fn tick(app: &App, in_flight: &Arc<tokio::sync::Mutex<HashSet<String>>>) -> anyhow::Result<()> {
    let targets: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (target_id) target_id,profile FROM vrs_backend_deployments
         WHERE app_id=$1 AND target_kind='ssh' AND state IN ('pending','running')
         ORDER BY target_id,created_at DESC",
    )
    .bind(IMAGE_STUDIO)
    .fetch_all(&app.db)
    .await?;
    if targets.is_empty() {
        return Ok(());
    }
    let names = node_names(app).await;
    let mut active = in_flight.lock().await;
    for (target_id, profile) in targets {
        if !active.insert(target_id.clone()) {
            continue;
        }
        let name = names
            .get(&target_id)
            .cloned()
            .unwrap_or_else(|| target_id.clone());
        let app = app.clone();
        let in_flight = in_flight.clone();
        tokio::spawn(async move {
            if let Err(error) = reconcile_target(&app, &target_id, &name, &profile).await {
                eprintln!("compute agent reconciliation failed for {target_id}: {error}");
            }
            in_flight.lock().await.remove(&target_id);
        });
    }
    Ok(())
}

pub(super) fn run(app: App) {
    tokio::spawn(async move {
        let in_flight = Arc::new(tokio::sync::Mutex::new(HashSet::new()));
        loop {
            if let Err(error) = tick(&app, &in_flight).await {
                eprintln!("compute agent reconciliation failed: {error}");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_node_id_stays_within_agent_limit() {
        let short = agent_node_id("01M88Y1WTPKE13PBTBHRYR2NP1");
        assert_eq!(short, "compute-01M88Y1WTPKE13PBTBHRYR2NP1");
        assert!(short.len() <= 48);
        let long = agent_node_id(&"a".repeat(96));
        assert!(long.starts_with("compute-"));
        assert_eq!(long.len(), 24);
    }

    #[test]
    fn display_name_is_bounded_and_has_fallback() {
        assert_eq!(display_name("  thor35  ", "id"), "thor35");
        assert_eq!(display_name("", "id"), "id");
        assert_eq!(display_name(&"x".repeat(200), "id").len(), 128);
    }

    #[test]
    fn same_name_manual_registration_requires_manual_approval() {
        let auto = AgentRow {
            node_id: "node".into(), enrollment_id: Some("automatic".into()),
            state: "waiting".into(), last_error: None, retry_at: None,
        };
        let mut row = RegistrationRow {
            node_id: "node".into(), enrollment_id: "manual".into(),
            state: "pending".into(), version: 2,
        };
        assert!(!owns_registration(&auto, &row));
        row.enrollment_id = "automatic".into();
        assert!(owns_registration(&auto, &row));
    }

    #[test]
    fn dispatch_requires_architecture_capability_and_fresh_sample() {
        let mut report = json!({"arch":"arm64","application_backend_dispatch":true});
        assert!(dispatch_ready(&report));
        report["observed_at"] = json!("2020-01-01T00:00:00Z");
        assert!(!dispatch_ready(&report));
        assert!(!dispatch_ready(&json!({"arch":"arm64"})));
        assert!(!dispatch_ready(&json!({"application_backend_dispatch":true})));
    }

    #[test]
    fn revoked_node_is_not_auto_approved() {
        assert!(!may_auto_approve(Some("NODE_REVOKED")));
        assert!(may_auto_approve(None));
        assert!(may_auto_approve(Some("NODE_APPROVE_FAILED")));
    }

    #[test]
    fn enrollment_ticket_expiry_and_use_choose_retry_action() {
        assert_eq!(ticket_state(Some((false, false, true))), TicketState::Usable);
        assert_eq!(ticket_state(Some((true, false, true))), TicketState::Used);
        assert_eq!(ticket_state(Some((false, false, false))), TicketState::Recreate);
        assert_eq!(ticket_state(Some((false, true, true))), TicketState::Revoked);
        assert_eq!(ticket_state(None), TicketState::Recreate);
    }

    #[test]
    fn gpu_profile_requires_gpu_capacity_and_cpu_profile_drops_gpu() {
        let without_gpu = json!({"cpu_logical_count":8,"memory_total_mib":16384,"gpus":[]});
        assert!(approval_capacities("jetson-thor", &without_gpu).is_none());
        let with_gpu = json!({"cpu_logical_count":8,"memory_total_mib":16384,
            "gpus":[{"memory_type":"dedicated","total_mib":8192}]});
        let gpu = approval_capacities("jetson-thor", &with_gpu).unwrap();
        assert_eq!(gpu.gpu_slots, 1);
        let cpu = approval_capacities("arm-cpu", &with_gpu).unwrap();
        assert_eq!((cpu.gpu_slots, cpu.gpu_memory_mib), (0, 0));
    }
}
