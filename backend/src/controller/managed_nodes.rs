use std::{sync::OnceLock, time::Duration};

use axum::{body::to_bytes, extract::Request, http::header};

use super::*;

#[derive(Deserialize)]
pub(super) struct Filters {
    profile: Option<String>,
}

pub(super) async fn forward(
    State(app): State<App>,
    Query(filters): Query<Filters>,
    request: Request,
) -> Api<Response> {
    let reading = request.method() == axum::http::Method::GET;
    let can_manage = match auth(&app, request.headers()).await {
        Ok(principal) if reading && principal.role == "submitter" => false,
        Ok(principal) => {
            require(&principal, "admin")?;
            true
        }
        Err(Error(StatusCode::FORBIDDEN, _)) if reading => {
            crate::identity::verified_account(request.headers())
                .await
                .map_err(|status| Error(status, "FORBIDDEN"))?
        }
        Err(error) => return Err(error),
    };
    if !crate::managed_nodes::enabled() {
        return Err(Error(StatusCode::NOT_FOUND, "NODE_MANAGER_DISABLED"));
    }
    let (parts, body) = request.into_parts();
    let suffix = parts
        .uri
        .path()
        .strip_prefix("/managed-nodes")
        .ok_or_else(invalid)?;
    if !suffix
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"/_-".contains(&byte))
    {
        return Err(invalid());
    }
    let body = to_bytes(body, 64 * 1024).await.map_err(|_| invalid())?;
    if let Some(node_id) = suffix
        .strip_prefix('/')
        .filter(|id| !id.is_empty() && !id.contains('/'))
    {
        let host_change = if parts.method == axum::http::Method::PUT {
            serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|input| input["host"].as_str().map(str::to_owned))
        } else {
            None
        };
        if parts.method == axum::http::Method::DELETE || host_change.is_some() {
            let in_use: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM vrs_backend_deployments
                 WHERE target_kind='ssh' AND target_id=$1 AND state<>'removed'
                 AND ($2::text IS NULL OR host<>$2)) OR EXISTS (SELECT 1 FROM vrs_ollama_nodes WHERE node_id=$1 AND state<>'removed' AND ($2::text IS NULL OR host<>$2))",
            )
            .bind(node_id)
            .bind(host_change)
            .fetch_one(&app.db)
            .await
            .map_err(unavailable)?;
            if in_use {
                return Err(Error(StatusCode::CONFLICT, "NODE_HAS_BACKEND_DEPLOYMENTS"));
            }
        }
    }
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(205))
            .build()
            .expect("local node manager client")
    });
    let response = client
        .request(
            parts.method.clone(),
            format!("{}/nodes{suffix}", crate::managed_nodes::origin()),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "NODE_MANAGER_UNAVAILABLE"))?;
    let status = response.status();
    let value = response.json::<Value>().await.unwrap_or(Value::Null);
    let modelinfer_error = value["code"].as_i64().filter(|code| *code != 0);
    if !status.is_success() || modelinfer_error.is_some() {
        let (status, code) = match (modelinfer_error, value["msg"].as_str()) {
            (_, Some("target_model_hub_required")) => (StatusCode::CONFLICT, "NODE_MODEL_HUB_REQUIRED"),
            (_, Some("target_model_hub_profile_mismatch")) => (StatusCode::CONFLICT, "NODE_MODEL_HUB_PROFILE_MISMATCH"),
            (_, Some("target_model_hub_unavailable")) => (StatusCode::CONFLICT, "NODE_MODEL_HUB_UNAVAILABLE"),
            (_, Some("target_model_hub_check_failed")) => (StatusCode::BAD_GATEWAY, "NODE_MODEL_HUB_CHECK_FAILED"),
            (_, Some("image_pull_failed")) => (StatusCode::BAD_GATEWAY, "NODE_IMAGE_PULL_FAILED"),
            (_, Some("container_start_failed")) => {
                (StatusCode::BAD_GATEWAY, "NODE_CONTAINER_START_FAILED")
            }
            (Some(20701), _) => (StatusCode::UNPROCESSABLE_ENTITY, "INVALID_REQUEST"),
            (Some(20702), _) => (StatusCode::NOT_FOUND, "NODE_NOT_FOUND"),
            (Some(20703), _) => (StatusCode::CONFLICT, "NODE_ALREADY_EXISTS"),
            (Some(20704 | 20705), _) => (StatusCode::BAD_GATEWAY, "NODE_SSH_FAILED"),
            (Some(_), _) => (StatusCode::BAD_GATEWAY, "NODE_OPERATION_FAILED"),
            (None, _) => (status, "NODE_OPERATION_FAILED"),
        };
        return Err(Error(status, code));
    }
    if value.is_null() {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "NODE_MANAGER_INVALID_RESPONSE",
        ));
    }
    if parts.method == axum::http::Method::POST && suffix.is_empty() {
        if let Some(node_id) = value["id"].as_str() {
            super::modelinfer_runtime::deploy_new_node_monitor(node_id.to_owned());
        }
    }
    if parts.method == axum::http::Method::PUT && value["id"].is_string() && value["name"].is_string() {
        sqlx::query("UPDATE vrs_ollama_nodes SET name=$2 WHERE node_id=$1")
            .bind(value["id"].as_str().ok_or_else(invalid)?).bind(value["name"].as_str().ok_or_else(invalid)?)
            .execute(&app.db).await.map_err(unavailable)?;
    }
    if parts.method == axum::http::Method::PUT && value["weight_policy_changed"] == true {
        let node_id = value["id"].as_str().ok_or_else(invalid)?;
        sqlx::query("UPDATE vrs_backend_deployments SET weight_reconfiguring=true,retry_at=now()
            WHERE target_kind='ssh' AND target_id=$1 AND channel_token IS NOT NULL AND state<>'removed'")
            .bind(node_id).execute(&app.db).await.map_err(unavailable)?;
        let update = sqlx::query("UPDATE vrs_ollama_nodes SET weight_reconfiguring=true
            WHERE node_id=$1 AND placement='managed' AND state IN ('ready','pending')")
            .bind(node_id).execute(&app.db).await.map_err(unavailable)?;
        if update.rows_affected() > 0 {
            ollama_nodes::withdraw(node_id);
        }
    }
    let mut data = if reading {
        let rows = value.as_array().ok_or(Error(
            StatusCode::BAD_GATEWAY,
            "NODE_MANAGER_INVALID_RESPONSE",
        ))?;
        let profile = match filters.profile.as_deref() {
            Some("thor" | "thor-spark") => Some("jetson-thor"),
            Some("l4t") => Some("jetson-orin"),
            other => other,
        };
        let rows = rows.iter().filter(|row| {
            profile.is_none_or(|profile| {
                row["compatible_profiles"]
                    .as_array()
                    .is_some_and(|profiles| profiles.iter().any(|value| value == profile))
            })
        });
        if can_manage {
            json!({"items": rows.collect::<Vec<_>>(), "can_manage": true})
        } else {
            json!({
                "items": rows.map(|row| json!({
                    "id": row["id"], "name": row["name"], "status": row["status"],
                    "connection_error":row["connection_error"],
                    "hostname": row["hostname"],
                    "address": row["host"].as_str().and_then(|host| host.parse::<std::net::IpAddr>().ok()),
                    "arch": row["arch"], "gpu_model": row["gpu_model"], "profile": row["profile"],
                    "detected_profile": row["detected_profile"],
                    "compatible_profiles": row["compatible_profiles"],
                    "app_model_hub_nfs": row["app_model_hub_nfs"].as_bool().unwrap_or(true),
                    "app_model_hub_local": row["app_model_hub_local"].as_bool().unwrap_or(false),
                    "last_checked_at": row["last_checked_at"],
                })).collect::<Vec<_>>(),
                "can_manage": false
            })
        }
    } else {
        value.clone()
    };
    if reading {
        data["primary_host_access"] = json!(
            std::env::var("SCHEDULER_MODELINFER_HOST_ACCESS").as_deref() == Ok("true")
            && std::env::var("SCHEDULER_MODELINFER_PID_MODE").as_deref() == Ok("host")
        );
        data["primary_node_id"] = json!(value.as_array().and_then(|rows| rows.iter()
            .find(|row| row["access_mode"] == "local")).and_then(|row| row["id"].as_str()));
    }
    if reading && filters.profile.is_none() && crate::cluster_runtime::enabled() {
        if let Some(members) = crate::cluster_runtime::members(client).await {
            let mut inventory = Vec::with_capacity(members.len());
            for member in members {
                let Some(id) = member["member_id"].as_str() else {
                    continue;
                };
                let node_ip = member["node_ip"]
                    .as_str()
                    .and_then(|ip| ip.parse::<std::net::IpAddr>().ok());
                let ssh_node = node_ip.and_then(|ip| {
                    value.as_array()?.iter().find_map(|row| {
                        let host = row["host"].as_str()?.parse::<std::net::IpAddr>().ok()?;
                        (ip == host).then_some(row)
                    })
                });
                inventory.push(json!({
                    "id":id,
                    "name":member["display_name"].as_str().filter(|name| !name.is_empty()).unwrap_or(id),
                    "role":member["role"].as_str().unwrap_or("unknown"),
                    "ssh_node_id":ssh_node.and_then(|row|row["id"].as_str()),
                    "hostname":ssh_node.and_then(|row|row["hostname"].as_str()).or_else(||member["hostname"].as_str()),
                    "profile":ssh_node.and_then(|row|row["profile"].as_str()),
                    "address":node_ip
                }));
            }
            data["cluster_nodes"] = json!(inventory);
        }
    }
    let mut response = ok(data).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}
