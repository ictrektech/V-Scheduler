use super::*;
use std::path::Path as FsPath;
const TABLES: &[&str] = &[
    "vrs_compute_profiles",
    "vrs_nodes",
    "vrs_enrollments",
    "vrs_compute_agents",
    "vrs_worker_registrations",
    "vrs_node_settings",
    "vrs_source_node_settings",
    "vrs_executor_settings",
    "vrs_service_identities",
    "vrs_integrations",
    "vrs_inference_images",
    "vrs_backend_deployment_access",
    "vrs_backend_deployments",
    "vrs_backend_executor_bindings",
    "vrs_backend_model_deletions",
    "vrs_ollama_nodes",
    "modelinfer_settings",
    "modelinfer_nodes",
    "modelinfer_plaza_sources",
    "modelinfer_plaza_models",
    "modelinfer_deployments",
    "modelinfer_comfyui_weights",
    "modelinfer_deployment_file_overrides",
    "modelinfer_node_monitors",
    "vcm_cluster_registration",
    "vcm_gateway_backend",
    "vcm_vrrp_allocation",
];
const FILES: &[&str] = &[
    "/config/controller.json",
    "/config/app-approvals.json",
    "/config/vsub-approvals.json",
    "/config/voice-approvals.json",
    "/gateway-data/model-budgets.local.json",
    "/gateway-data/scheduler.local.json",
    "/gateway-data/vsub-scheduler.local.json",
    "/config/local-agent.json",
    "/config/voice-binding.json",
    "/config/app-calibrations.json",
    "/gateway-data/state.json",
    "/gateway-data/api-keys.json",
    "/gateway-data/residency.json",
    "/gateway-data/ollama-preload.json",
    "/gateway-data/voice-scheduler.local.json",
    "/gateway-data/v-voice-discovery.json",
    "/data/registry/aliases.json",
    "/data/registry/containers.json",
    "/data/registry/inference_services.json",
    "/var/lib/image-hub/settings.json",
];
const DIRS: &[&str] = &[
    "/config/app-bindings",
    "/config/gateway-bindings",
    "/gateway-data/app-bindings",
    "/gateway-data/app-identities",
    "/gateway-data/ollama-bindings",
    "/gateway-data/provider-auth",
    "/var/lib/modelinfer/plaza",
    "/var/lib/vos-cluster-manager",
];
fn allowed(p: &FsPath) -> bool {
    p == FsPath::new("/gateway-data/speed-history.json") || FILES.iter().any(|s| p == FsPath::new(s))
        || DIRS.iter().any(|s| {
            p.strip_prefix(s).is_ok_and(|r| {
                r.components().next().is_some()
                    && r.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
            })
        })
}
fn inventory(p: &FsPath, list: &mut Vec<PathBuf>) -> Result<()> {
    if !p.try_exists()? {
        return Ok(());
    }
    let meta = p.symlink_metadata()?;
    if meta.is_dir() {
        for f in fs::read_dir(p)? {
            inventory(&f?.path(), list)?
        }
    } else if meta.is_file() {
        list.push(p.to_owned())
    }
    Ok(())
}
fn filter(v: &mut Value, o: &Options) {
    match v {
        Value::Array(items) => {
            for a in items {
                filter(a, o)
            }
        }
        Value::Object(map) => {
            for (k, a) in map {
                let key = k.to_ascii_lowercase();
                if (!o.node_credentials
                    && matches!(
                        key.as_str(),
                        "ssh_key"
                            | "ssh_password"
                            | "sudo_password"
                            | "private_key"
                            | "ssh_private_key"
                            | "passphrase"
                            | "password"
                            | "sshkey"
                            | "sshpassword"
                            | "sudopassword"
                    ))
                    || (!o.upstream_credentials
                        && matches!(
                            key.as_str(),
                            "api_key"
                                | "apikey"
                                | "serve_api_key"
                                | "provider_credentials"
                                | "access_key"
                                | "secret_key"
                                | "access_token"
                                | "refresh_token"
                                | "client_secret"
                                | "authorization"
                                | "api_keys"
                                | "proxy_password"
                        ))
                {
                    *a = match a {
                        Value::String(_) => json!(""),
                        Value::Object(_) => json!({}),
                        Value::Array(_) => json!([]),
                        _ => Value::Null,
                    };
                } else {
                    filter(a, o)
                }
            }
        }
        _ => {}
    }
}
pub(super) async fn collect(db: &PgPool, o: &Options, j: &Job) -> Result<Value> {
    let mut snapshot = json!({"tables":{},"files":{}});
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    for &name in TABLES {
        if !sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
            .bind(name)
            .fetch_one(&mut *tx)
            .await?
        {
            continue;
        }
        j.begin(name);
        let mut rows = sqlx::query_scalar::<_, Value>(&format!("select to_jsonb(t) from {name} t"))
            .fetch_all(&mut *tx)
            .await?;
        for row in &mut rows {
            filter(row, o)
        }
        snapshot["tables"][name] = json!(rows);
        j.done();
    }
    tx.commit().await?;
    let mut files = vec![];
    for name in FILES.iter().chain(DIRS) {
        inventory(FsPath::new(name), &mut files)?
    }
    for p in files {
        let name = p.to_str().context("invalid file")?;
        if !o.upstream_credentials && p.starts_with("/gateway-data/provider-auth") {
            continue;
        }
        j.begin(name);
        let mut data = fs::read(&p)?;
        if (!o.upstream_credentials || !o.node_credentials)
            && name != "/gateway-data/api-keys.json"
            && !p.starts_with("/var/lib/modelinfer/plaza")
        {
            let mut v: Value = serde_json::from_slice(&data)?;
            filter(&mut v, o);
            data = serde_json::to_vec(&v)?;
        }
        use base64::Engine;
        snapshot["files"][name] = json!(base64::engine::general_purpose::STANDARD.encode(data));
        j.done();
    }
    if let Some(history) = crate::router::gateway_speed_snapshot() {
        use base64::Engine;
        j.begin("speed-history");
        snapshot["files"]["/gateway-data/speed-history.json"] = json!(base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&history)?));
        j.done();
    }
    Ok(snapshot)
}
fn checked(path: &FsPath) -> Result<()> {
    ensure!(allowed(path), "invalid config path");
    for part in path.ancestors() {
        match part.symlink_metadata() {
            Ok(meta) => ensure!(!meta.is_symlink(), "config symlink"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
#[derive(Default)]
struct Pending(Vec<(PathBuf, PathBuf, Option<PathBuf>)>);
impl Drop for Pending {
    fn drop(&mut self) {
        for (dst, tmp, old) in self.0.iter().rev() {
            if let Some(prior) = old {
                let _ = fs::rename(prior, dst);
            } else if !tmp.exists() {
                let _ = fs::remove_file(dst);
            }
            let _ = fs::remove_file(tmp);
        }
    }
}
pub(super) async fn apply(db: &PgPool, s: &Value, j: &Job) -> Result<()> {
    let mut tx = db.begin().await?;
    let tables = s["tables"].as_object().context("tables")?;
    ensure!(
        tables.contains_key("vrs_nodes") && tables.keys().all(|n| TABLES.contains(&n.as_str())),
        "schema"
    );
    for &name in TABLES {
        let Some(data) = tables.get(name) else {
            continue;
        };
        j.begin(name);
        let columns=sqlx::query_as::<_,(String,bool)>("SELECT quote_ident(a.attname),coalesce(a.attnum=ANY(i.indkey),false) FROM pg_attribute a LEFT JOIN pg_index i ON i.indrelid=a.attrelid AND i.indisprimary WHERE a.attrelid=to_regclass($1) AND a.attnum>0 AND NOT a.attisdropped AND a.attgenerated='' ORDER BY a.attnum").bind(name).fetch_all(&mut *tx).await?;
        let keys = columns
            .iter()
            .filter(|x| x.1)
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let update = columns
            .iter()
            .filter(|x| !x.1)
            .map(|(k, _)| format!("{k}=excluded.{k}"))
            .collect::<Vec<_>>()
            .join(",");
        let action = if update.is_empty() {
            "NOTHING".to_owned()
        } else {
            format!("UPDATE SET {update}")
        };
        if !data.as_array().context("rows")?.is_empty() {
            ensure!(!keys.is_empty(), "no primary key");
            let q = format!(
                "INSERT INTO {name} SELECT * FROM jsonb_populate_recordset(NULL::{name},$1) ON CONFLICT ({keys}) DO {action}"
            );
            sqlx::query(&q).bind(data).execute(&mut *tx).await?;
        }
        j.done();
    }
    let mut pending = Pending::default();
    for (path, data) in s["files"].as_object().context("files")? {
        use base64::Engine;
        j.begin(path);
        let dst = PathBuf::from(path);
        checked(&dst)?;
        let bytes =
            base64::engine::general_purpose::STANDARD.decode(data.as_str().context("data")?)?;
        if FILES.contains(&path.as_str()) {
            serde_json::from_slice::<Value>(&bytes)?;
        }
        fs::create_dir_all(dst.parent().context("parent")?)?;
        let tmp = dst.with_extension(format!("{}.new", Uuid::new_v4()));
        let mut out = private(&tmp)?;
        out.write_all(&bytes)?;
        out.sync_all()?;
        let prior = if dst.try_exists()? {
            let old = dst.with_extension(format!("{}.old", Uuid::new_v4()));
            fs::hard_link(&dst, &old)?;
            Some(old)
        } else {
            None
        };
        pending.0.push((dst, tmp, prior));
        j.done();
    }
    j.begin("commit");
    for (dst, tmp, _) in &pending.0 {
        fs::rename(tmp, dst)?
    }
    let reload = crate::router::restored_gateway()?;
    tx.commit().await?;
    reload();
    for (_, _, old) in pending.0.drain(..) {
        if let Some(p) = old {
            let _ = fs::remove_file(p);
        }
    }
    j.done();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusions() {
        let mut v = json!({"nested":[{"ssh_key":"a","api_key":"b","provider_credentials":{"key":"c"}}],"id":"keep"});
        let o = serde_json::from_value(
            json!({"action":"backup","node_credentials":false,"upstream_credentials":false}),
        )
        .unwrap();
        filter(&mut v, &o);
        assert_eq!(
            v,
            json!({"nested":[{"ssh_key":"","api_key":"","provider_credentials":{}}],"id":"keep"})
        );
        assert!(!allowed(FsPath::new(
            "/config/app-bindings/../../etc/passwd"
        )));
        assert!(!allowed(FsPath::new("/config/database.env")));
    }
}
