use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{
    Connection,
    postgres::{PgConnectOptions, PgConnection},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, oneshot};
use tower_http::services::ServeDir;
use uuid::Uuid;

#[derive(Debug)]
struct SetupFailure(&'static str);

impl std::fmt::Display for SetupFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for SetupFailure {}

fn setup_code(error: &anyhow::Error) -> &'static str {
    error.downcast_ref::<SetupFailure>().map(|failure| failure.0)
        .unwrap_or_else(|| {
            match error.downcast_ref::<sqlx::Error>()
                .and_then(sqlx::Error::as_database_error).and_then(|error| error.code()).as_deref()
            {
                Some("42501") => "PGV_SETUP_PERMISSION_DENIED",
                _ => "PGV_SETUP_UNAVAILABLE",
            }
        })
}

fn pgv_connect_failure(error: sqlx::Error) -> SetupFailure {
    match error.as_database_error().and_then(|error| error.code()).as_deref() {
        Some("28P01" | "28000") => SetupFailure("PGV_CREDENTIAL_REQUIRED"),
        Some("3D000") => SetupFailure("PGV_MAINTENANCE_DATABASE_MISSING"),
        Some("42501") => SetupFailure("PGV_SETUP_PERMISSION_DENIED"),
        _ => SetupFailure("PGV_DATABASE_UNREACHABLE"),
    }
}

fn dedicated_role(role: &str) -> bool {
    role.strip_prefix("v_scheduler_").is_some_and(|suffix| {
        !suffix.is_empty() && role.len() <= 63 &&
            suffix.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    })
}

async fn verify_recovery_owner(admin: &mut PgConnection, owner: &str, recovery_role: &str) -> anyhow::Result<()> {
    let safe: bool = sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM pg_roles WHERE rolname=$1 AND rolcanlogin
             AND NOT (rolsuper OR rolcreaterole OR rolcreatedb OR rolreplication OR rolbypassrls)
             AND NOT EXISTS (SELECT 1 FROM pg_auth_members WHERE member=pg_roles.oid)
         ) AND NOT EXISTS (
           SELECT 1 FROM pg_database WHERE datname <> 'v_scheduler' AND pg_get_userbyid(datdba)=$1
         ) AND NOT EXISTS (
           SELECT 1 FROM pg_shdepend d
           JOIN pg_database db ON db.oid=d.dbid
           JOIN pg_roles r ON d.refobjid=r.oid
           WHERE d.refclassid='pg_authid'::regclass AND r.rolname=$1 AND db.datname <> 'v_scheduler'
         )"
    ).bind(owner).fetch_one(&mut *admin).await?;
    if !safe {
        return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into());
    }
    let in_use: bool = sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM pg_stat_activity a
           JOIN pg_roles r ON r.rolname=$1
           JOIN pg_roles login ON login.oid=a.usesysid
           WHERE a.datname='v_scheduler' AND a.backend_type='client backend'
             AND a.usename <> $2 AND NOT login.rolsuper
             AND pg_has_role(a.usesysid, r.oid, 'MEMBER')
         )"
    ).bind(owner).bind(recovery_role).fetch_one(admin).await?;
    if in_use {
        return Err(SetupFailure("PGV_EXISTING_DATABASE_IN_USE").into());
    }
    Ok(())
}

#[derive(Default, Deserialize)]
struct SetupRequest {
    #[serde(default)]
    recover_existing: bool,
}

#[derive(Clone)]
struct Setup {
    config: PathBuf,
    shutdown: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

fn private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let temporary = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        std::fs::File::open(path.parent().unwrap_or_else(|| Path::new(".")))?.sync_all()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result?;
    Ok(())
}

pub fn database(config: &Path) -> anyhow::Result<Option<String>> {
    let path = config.with_file_name("database.env");
    let file = match std::fs::read_to_string(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    file.lines()
        .find_map(|line| {
            line.strip_prefix("SCHEDULER_DATABASE_URL=")
                .filter(|s| !s.is_empty())
        })
        .map(|url| Some(url.to_owned()))
        .ok_or_else(|| anyhow::anyhow!("invalid Scheduler database configuration"))
}

fn provision_url(record: &Value) -> anyhow::Result<String> {
    use anyhow::{Context, ensure};
    let role = record["role"].as_str().context("missing role")?;
    let password = record["password"].as_str().context("missing password")?;
    ensure!(
        dedicated_role(role),
        "invalid role"
    );
    ensure!(
        password.len() >= 32 && password.chars().all(|c| c.is_ascii_alphanumeric()),
        "invalid password"
    );
    Ok(format!(
        "postgresql://{role}:{password}@pgv:5432/v_scheduler"
    ))
}

pub fn pending_matches(config: &Path, url: &str) -> bool {
    pending_url(config).as_deref() == Some(url)
}

pub fn pending_url(config: &Path) -> Option<String> {
    let file = std::fs::read(config.with_file_name("database-provision.json")).ok()?;
    let record: Value = serde_json::from_slice(&file).ok()?;
    // Older releases left their provision record behind after setup.
    if record["in_progress"] != true {
        return None;
    }
    provision_url(&record).ok()
}

pub fn finish(config: &Path, url: &str) -> anyhow::Result<()> {
    if pending_matches(config, url) {
        let dir = config
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        // Consume the one-use handoff before marking provisioning complete.
        match std::fs::remove_file(dir.join("pgv-bootstrap.json")) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
        std::fs::remove_file(dir.join("database-provision.json"))?;
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

pub fn database_credentials_failed(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<sqlx::Error>()
        .and_then(sqlx::Error::as_database_error)
        .and_then(|error| error.code())
        .is_some_and(|code| matches!(code.as_ref(), "3D000" | "28P01" | "28000"))
}

async fn initialize(
    State(state): State<Setup>,
    headers: HeaderMap,
    request: Option<Json<SetupRequest>>,
) -> Result<Json<Value>, Response> {
    crate::identity::verify(&headers).await.map_err(|status| {
        crate::contract::failure(
            status,
            if status.is_server_error() { "VOS_SETUP_UNAVAILABLE" } else { "VOS_ADMIN_REQUIRED" },
            if status.is_server_error() { "VOS_SETUP_UNAVAILABLE" } else { "VOS_ADMIN_REQUIRED" },
            false,
        )
    })?;
    // Serialize setup requests; only a verified VOS administrator may provision.
    let Ok(mut shutdown) = state.shutdown.try_lock() else {
        return Err(crate::contract::failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "PGV_SETUP_IN_PROGRESS",
            "PGV_SETUP_IN_PROGRESS",
            false,
        ));
    };
    if shutdown.is_none() {
        return Ok(Json(json!({"code":"OK","data":{"ready":true}})));
    }
    let recover_existing = request.is_some_and(|Json(request)| request.recover_existing);
    if let Err(error) = provision(&state.config, &headers, recover_existing).await {
        let code = setup_code(&error);
        let response = crate::contract::failure(StatusCode::SERVICE_UNAVAILABLE, code, code, false);
        if let Some(request_id) = response.headers().get("x-request-id").and_then(|id| id.to_str().ok()) {
            eprintln!("Scheduler database setup: {code} (request_id={request_id})");
        }
        return Err(response);
    }
    if let Some(sender) = shutdown.take() {
        let _ = sender.send(());
    }
    Ok(Json(json!({"code":"OK","data":{"ready":true}})))
}

async fn provision(config: &Path, headers: &HeaderMap, recover_existing: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    let base = crate::identity::base().ok_or(SetupFailure("VOS_SETUP_UNAVAILABLE"))?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let token = crate::identity::bearer(headers).context("VOS bearer missing")?;
    let response = client
        .get(format!(
            "{}/v1000/app/detail?app_id=com.ictrek.pgv",
            base.trim_end_matches('/')
        ))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| SetupFailure("VOS_SETUP_UNAVAILABLE"))?;
    if !response.status().is_success() {
        return Err(SetupFailure("VOS_SETUP_UNAVAILABLE").into());
    }
    let detail: Value = response.json().await.map_err(|_| SetupFailure("VOS_SETUP_UNAVAILABLE"))?;
    match (detail["code"].as_i64(), detail["data"]["state"].as_str()) {
        (Some(0), Some("installed")) => {}
        (Some(10067), _) | (Some(0), Some(_)) => return Err(SetupFailure("PGV_NOT_READY").into()),
        _ => return Err(SetupFailure("VOS_SETUP_UNAVAILABLE").into()),
    }
    // VOS app/detail intentionally masks secrets. The Compose environment gets
    // the actual VOS-injected value, which PGV uses for its own superuser.
    let credential_path = config
        .parent()
        .context("config directory missing")?
        .join("pgv-bootstrap.json");
    let supplied: Option<Value> = if credential_path.exists() {
        Some(serde_json::from_slice(&std::fs::read(&credential_path)?)?)
    } else {
        None
    };
    let default_password = std::env::var("SCHEDULER_PGV_BOOTSTRAP_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty());
    let empty = json!({});
    let env = supplied.as_ref().unwrap_or(&empty);
    let setting = |key: &str, default: &str| -> String {
        env[key]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(default)
            .to_owned()
    };
    let options = PgConnectOptions::new()
        .host("pgv")
        .port(5432)
        .username(&setting("POSTGRES_SUPERUSER", "postgres"))
        .password(&setting(
            "POSTGRES_PASSWORD",
            default_password.as_deref().unwrap_or("postgres"),
        ))
        .database(&setting("POSTGRES_DB", "postgres"));
    // Older PGV installations can still differ from the injected platform
    // password; identify that case without exposing credentials.
    let admin = tokio::time::timeout(Duration::from_secs(5), PgConnection::connect_with(&options))
        .await
        .map_err(|_| SetupFailure("PGV_DATABASE_UNREACHABLE"))?
        .map_err(pgv_connect_failure)?;
    provision_database(config, admin, recover_existing).await
}

async fn provision_database(config: &Path, mut admin: PgConnection, recover_existing: bool) -> anyhow::Result<()> {
    use anyhow::ensure;
    let saved = database(config)?;
    let dir = config
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let pending = dir.join("database-provision.json");
    let previous: Option<Value> = match std::fs::read(&pending) {
        Ok(file) => Some(serde_json::from_slice(&file)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let can_provision = match saved.as_deref() {
        Some(url) => pending_matches(config, url),
        None => !config.try_exists()? || pending_url(config).is_some(),
    };
    if !can_provision {
        return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into());
    }
    // Serialize database setup across instances, including non-transactional CREATE DATABASE.
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(1448301384, 1)")
        .fetch_one(&mut admin)
        .await?;
    if !locked {
        return Err(SetupFailure("PGV_SETUP_IN_PROGRESS").into());
    }
    ensure!(
        database(config)? == saved
            && std::fs::read(&pending)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                == previous,
        "database configuration changed during setup"
    );
    let matching_provision = previous.as_ref().is_some_and(|record| record["in_progress"] == true);
    let mut record = if matching_provision {
        previous.expect("checked provisioning record")
    } else {
        json!({"role": format!("v_scheduler_{}", &Uuid::new_v4().simple().to_string()[..12]),
            "password": format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())})
    };
    let url = provision_url(&record).map_err(|_| SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED"))?;
    // Check ownership before writing a new record or modifying PGV.
    let owner: Option<String> = sqlx::query_scalar(
        "SELECT pg_get_userbyid(datdba)::text FROM pg_database WHERE datname='v_scheduler'",
    )
    .fetch_optional(&mut admin)
    .await?;
    let recorded_owner = record["recovery_owner"].as_str();
    let role = record["role"].as_str().expect("validated provisioning role");
    let recovery_owner = match (owner.as_deref(), recorded_owner) {
        (Some(owner), Some(saved_owner)) if dedicated_role(owner) && owner == saved_owner && owner != role => Some(owner),
        (_, Some(_)) => return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into()),
        (Some(owner), None) if matching_provision && owner == role => None,
        (Some(owner), None) if dedicated_role(owner) && owner != role
            && saved.is_none() && !config.try_exists()? =>
        {
            if !recover_existing {
                verify_recovery_owner(&mut admin, owner, role).await?;
                return Err(SetupFailure("PGV_EXISTING_DATABASE").into());
            }
            Some(owner)
        }
        (Some(_), None) => return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into()),
        (None, None) if recover_existing => return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into()),
        (None, None) => None,
    };

    std::fs::create_dir_all(dir)?;
    if let Some(owner) = recovery_owner {
        verify_recovery_owner(&mut admin, owner, role).await?;
        if recorded_owner.is_none() {
            record["recovery_owner"] = json!(owner);
            record["in_progress"] = json!(true);
            private(&pending, &serde_json::to_vec(&record)?)?;
        }
    } else if !matching_provision {
        record["in_progress"] = json!(true);
        private(&pending, &serde_json::to_vec(&record)?)?;
    }
    let role = record["role"].as_str().expect("validated provisioning role");
    let password = record["password"].as_str().expect("validated provisioning password");
    if let Some(owner) = recovery_owner {
        let mut tx = admin.begin().await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=$1)")
            .bind(role)
            .fetch_one(&mut *tx)
            .await?;
        if exists {
            // The role and grant are one transaction. An existing role unrelated to
            // this recorded recovery must never be granted access to the old database.
            let valid: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                   SELECT 1 FROM pg_roles r WHERE r.rolname=$1 AND r.rolcanlogin AND r.rolinherit
                     AND NOT (r.rolsuper OR r.rolcreaterole OR r.rolcreatedb OR r.rolreplication OR r.rolbypassrls)
                     AND pg_has_role(r.rolname, $2::name, 'USAGE')
                     AND NOT EXISTS (
                       SELECT 1 FROM pg_auth_members m WHERE m.member=r.oid
                         AND m.roleid <> (SELECT oid FROM pg_roles WHERE rolname=$2)
                     )
                 )"
            ).bind(role).bind(owner).fetch_one(&mut *tx).await?;
            if !valid {
                return Err(SetupFailure("SCHEDULER_DATABASE_RECOVERY_REQUIRED").into());
            }
        } else {
            sqlx::query(&format!(
                "CREATE ROLE {role} LOGIN INHERIT NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD '{password}'"
            )).execute(&mut *tx).await?;
            sqlx::query(&format!("GRANT {owner} TO {role}")).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    } else {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=$1)")
            .bind(role)
            .fetch_one(&mut admin)
            .await?;
        if !exists {
            sqlx::query(&format!(
                "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD '{password}'"
            )).execute(&mut admin).await?;
        }
        if owner.is_none() {
            sqlx::query(&format!("CREATE DATABASE v_scheduler OWNER {role}"))
                .execute(&mut admin).await?;
        }
    }
    let own = tokio::time::timeout(Duration::from_secs(5), PgConnection::connect(&url)).await??;
    own.close().await?;
    if !config.exists() {
        let value = json!({"principals":[{"token":format!("{}{}",Uuid::new_v4().simple(),Uuid::new_v4().simple()),"role":"admin","app_id":"bootstrap"}],"nodes":[],"executors":[]});
        private(config, &serde_json::to_vec_pretty(&value)?)?;
    }
    let envfile = dir.join("database.env");
    if !envfile.exists() {
        private(
            &envfile,
            format!("SCHEDULER_DATABASE_URL={url}\n").as_bytes(),
        )?;
    }
    // Hold the lock until the completed connection configuration is durable.
    admin.close().await?;
    Ok(())
}

pub fn status(ready: bool, error: Option<&str>) -> Json<Value> {
    let mut data = json!({"ready":ready,"database_ready":ready,
        "version":std::env::var("VOS_APP_VERSION").unwrap_or_else(|_|env!("CARGO_PKG_VERSION").into())});
    if let Some(error) = error {
        data["error_code"] = json!(error);
    }
    Json(crate::contract::envelope(data, "OK", "OK"))
}

pub fn waiting(error: Option<&'static str>) -> Router {
    Router::new()
        .route("/api/v1/setup", get(move || async move { status(false, Some(error.unwrap_or("TEMPORARILY_UNAVAILABLE"))) }))
        .route("/api/v1/setup", post(|| async { StatusCode::METHOD_NOT_ALLOWED }))
        .route("/api/v1/openapi.json", get(openapi))
        .fallback(move || async move {
            let code = error.unwrap_or("TEMPORARILY_UNAVAILABLE");
            crate::contract::failure(StatusCode::SERVICE_UNAVAILABLE, code, code, false)
        })
}
async fn openapi() -> Json<Value> {
    Json(serde_json::from_str(include_str!("../../api/openapi-v1.json")).expect("valid OpenAPI"))
}
pub async fn wait(
    config: PathBuf,
    listen: &str,
    ui: Option<PathBuf>,
    gateway: Option<&crate::router::Runtime>,
) -> anyhow::Result<()> {
    let (tx, rx) = oneshot::channel();
    let state = Setup {
        config,
        shutdown: Arc::new(Mutex::new(Some(tx))),
    };
    let api = Router::new()
        .route(
            "/setup",
            get(|| async { status(false, None) }).post(initialize),
        )
        .route("/openapi.json", get(openapi))
        .with_state(state);
    let mut router = Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({"status":"setup_required"})) }),
        )
        .nest("/api/v1", api.clone())
        .nest("/scheduler/api/v1", api);

    if let Some(ui) = ui.as_ref() {
        router = router.fallback_service(ServeDir::new(ui));
    }
    if let Some(gateway) = gateway {
        gateway.set_controller(router.clone(), false);
    }
    axum::serve(tokio::net::TcpListener::bind(listen).await?, router)
        .with_graceful_shutdown(async {
            let _ = rx.await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scheduler_roles_can_be_recovered() {
        for role in ["v_scheduler_abc123", "v_scheduler_existing_1"] {
            assert!(dedicated_role(role));
        }
        for role in ["postgres", "v_scheduler_", "v_scheduler_abc;grant", "v_scheduler_A", "scheduler_abc"] {
            assert!(!dedicated_role(role));
        }
    }

    #[tokio::test]
    #[ignore = "requires an isolated PostgreSQL container at pgv:5432"]
    async fn lost_config_recovers_existing_database_without_changing_its_owner() {
        const ADMIN: &str = "postgresql://postgres:pgv_test_fixture_only@pgv:5432/postgres";
        const OWNER: &str = "postgresql://v_scheduler_fixture_owner:fixture_owner_pass@pgv:5432/v_scheduler";
        let mut admin = PgConnection::connect(ADMIN).await.unwrap();
        sqlx::query("CREATE ROLE v_scheduler_fixture_owner LOGIN PASSWORD 'fixture_owner_pass'")
            .execute(&mut admin).await.unwrap();
        sqlx::query("CREATE DATABASE v_scheduler OWNER v_scheduler_fixture_owner")
            .execute(&mut admin).await.unwrap();
        let mut old = PgConnection::connect(OWNER).await.unwrap();
        sqlx::query("CREATE TABLE recovery_marker (value int NOT NULL)")
            .execute(&mut old).await.unwrap();
        sqlx::query("INSERT INTO recovery_marker VALUES (42)").execute(&mut old).await.unwrap();

        let dir = std::env::temp_dir().join(format!("scheduler-bootstrap-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let config = dir.join("controller.json");
        let pending = dir.join("database-provision.json");
        let stale = json!({
            "role":"v_scheduler_fixture_new",
            "password":"12345678901234567890123456789012",
            "in_progress":true,
        });
        private(&pending, &serde_json::to_vec(&stale).unwrap()).unwrap();
        let error = provision_database(&config, PgConnection::connect(ADMIN).await.unwrap(), false)
            .await.unwrap_err();
        assert_eq!(setup_code(&error), "PGV_EXISTING_DATABASE_IN_USE");
        old.close().await.unwrap();
        let admin_read = PgConnection::connect("postgresql://postgres:pgv_test_fixture_only@pgv:5432/v_scheduler")
            .await.unwrap();

        let error = provision_database(&config, PgConnection::connect(ADMIN).await.unwrap(), false)
            .await.unwrap_err();
        assert_eq!(setup_code(&error), "PGV_EXISTING_DATABASE");
        assert!(!config.exists());
        assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&pending).unwrap()).unwrap(), stale);
        let preexisting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_roles WHERE rolname='v_scheduler_fixture_new')")
            .fetch_one(&mut admin).await.unwrap();
        assert!(!preexisting);

        provision_database(&config, PgConnection::connect(ADMIN).await.unwrap(), true).await.unwrap();
        let url = database(&config).unwrap().unwrap();
        let mut recovered = PgConnection::connect(&url).await.unwrap();
        let marker: i32 = sqlx::query_scalar("SELECT value FROM recovery_marker")
            .fetch_one(&mut recovered).await.unwrap();
        assert_eq!(marker, 42);
        sqlx::query("ALTER TABLE recovery_marker ADD COLUMN recovered boolean DEFAULT true")
            .execute(&mut recovered).await.unwrap();
        recovered.close().await.unwrap();
        provision_database(&config, PgConnection::connect(ADMIN).await.unwrap(), false).await.unwrap();
        finish(&config, &url).unwrap();
        assert!(!pending.exists());
        let original: String = sqlx::query_scalar("SELECT pg_get_userbyid(datdba)::text FROM pg_database WHERE datname='v_scheduler'")
            .fetch_one(&mut admin).await.unwrap();
        assert_eq!(original, "v_scheduler_fixture_owner");
        admin_read.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
