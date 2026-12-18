use anyhow::{Context, Result};
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    task::JoinHandle,
};

#[derive(Deserialize, Serialize)]
pub(crate) struct Command {
    pub model: String,
    pub action: Action,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "operation", content = "options")]
pub(crate) enum Action {
    Prepare,
    Forget,
    Runtime { role: String, start: bool },
}

fn control_dir() -> Option<PathBuf> {
    std::env::var_os("SCHEDULER_NODE_BACKEND_CONTROL_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn split() -> bool {
    control_dir().is_some()
}

fn ollama_origin(role: &str, port: u16) -> String {
    if split() || std::env::var("SCHEDULER_OLLAMA_MERGED").as_deref() == Ok("true") {
        merged_ollama_origin(role, port)
    } else {
        format!("http://v-scheduler-ollama-{role}:{port}")
    }
}

fn merged_ollama_origin(role: &str, port: u16) -> String {
    let offset = match role {
        "embedding" => 1,
        "rerank" => 2,
        _ => 0,
    };
    format!("http://v-scheduler-ollama:{}", port + offset)
}

pub(crate) fn ollama_native(role: &str) -> String {
    ollama_origin(role, 11434)
}

pub(crate) fn ollama_gateway(role: &str) -> String {
    ollama_origin(role, 11535)
}

pub(crate) fn is_ollama_gateway(role: &str, url: &str) -> bool {
    url == format!("{}/v1", merged_ollama_origin(role, 11535))
        || url == legacy_ollama_gateway(role)
}

pub(crate) fn legacy_ollama_gateway(role: &str) -> String {
    format!("http://v-scheduler-ollama-{role}:11535/v1")
}

pub(crate) fn same_builtin_ollama_gateway(left: &str, right: &str) -> bool {
    ["qa", "embedding", "rerank"].iter().any(|role| {
        is_ollama_gateway(role, left) && is_ollama_gateway(role, right)
    })
}

fn socket_path() -> Option<PathBuf> {
    control_dir().map(|dir| dir.join("controller.sock"))
}

/// A nonblocking, process-shared guard. The kernel releases it if either
/// container exits. Keep the inode for the lifetime of the installation.
pub(crate) fn lock_model(id: &str, exclusive: bool) -> Result<Option<File>> {
    let Some(dir) = control_dir() else {
        return Ok(None);
    };
    let dir = dir.join("locks");
    std::fs::create_dir_all(&dir)?;
    file_guard(
        dir.join(format!("{:x}.lock", Sha256::digest(id))),
        exclusive,
    )
    .map(Some)
    .context("model has active inference or weights are being changed")
}

fn file_guard(path: PathBuf, exclusive: bool) -> io::Result<File> {
    let guard = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let mode = if exclusive {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    if unsafe { libc::flock(guard.as_raw_fd(), mode | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(guard)
}

async fn command(Json(request): Json<Command>) -> (StatusCode, Json<Value>) {
    let outcome = match request.action {
        Action::Prepare => crate::router::prepare_model_change(&request.model)
            .await
            .map(|()| Value::Null),
        Action::Forget => {
            crate::router::forget_builtin_model(&request.model);
            Ok(Value::Null)
        }
        Action::Runtime { role, start } => {
            crate::router::builtin_model_action(&role, &request.model, start).await
        }
    };
    match outcome {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(_) => (
            StatusCode::CONFLICT,
            Json(
                json!({"error":"Controller rejected the model operation. Check model activity, resource admission and controller readiness."}),
            ),
        ),
    }
}

pub(crate) async fn start_controller_control() -> Result<Option<JoinHandle<io::Result<()>>>> {
    let Some(path) = socket_path() else {
        return Ok(None);
    };
    let dir = path
        .parent()
        .context("missing node backend control directory")?;
    std::fs::create_dir_all(dir)?;
    // A crashed controller leaves a socket entry. An active controller keeps
    // exclusive ownership until its process exits.
    let owner = file_guard(dir.join("controller.lock"), true)
        .context("node backend control is already in use")?;
    match UnixStream::connect(&path).await {
        Ok(_) => anyhow::bail!("node backend control socket is already listening"),
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
            std::fs::remove_file(&path)?
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let router = Router::new().route("/command", post(command));
    Ok(Some(tokio::spawn(async move {
        let _owner = owner;
        axum::serve(listener, router).await
    })))
}

pub(crate) async fn call(model: &str, action: Action) -> Result<Value> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let path = socket_path().context("node backend control socket is not configured")?;
    let client = if let Some(client) = CLIENT.get() {
        client
    } else {
        let client = reqwest::Client::builder()
            .unix_socket(path)
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        CLIENT.get_or_init(|| client)
    };
    let request = client.post("http://localhost/command");
    let request = if matches!(action, Action::Runtime { start: true, .. }) {
        request
    } else {
        request.timeout(Duration::from_secs(180))
    };
    let response = request
        .json(&Command {
            model: model.into(),
            action,
        })
        .send()
        .await
        .context("node backend cannot reach the controller")?;
    let status = response.status();
    let value: Value = response.json().await?;
    anyhow::ensure!(
        status.is_success(),
        "{}",
        value["error"]
            .as_str()
            .unwrap_or("Controller rejected the model operation")
    );
    Ok(value)
}

pub(crate) async fn prepare_model_change(model: &str) -> Result<()> {
    if split() {
        call(model, Action::Prepare).await?;
        Ok(())
    } else {
        crate::router::prepare_model_change(model).await
    }
}

pub(crate) async fn start_ollama_aliases() -> Result<Vec<JoinHandle<io::Result<()>>>> {
    if std::env::var("SCHEDULER_OLLAMA_ALIAS_PROXY").as_deref() != Ok("true") {
        return Ok(Vec::new());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let mut tasks = Vec::new();
    for port in [11434, 11535] {
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
        let app = Router::new()
            .fallback(
                move |axum::Extension(client): axum::Extension<reqwest::Client>,
                      request: axum::extract::Request| async move {
                    forward_ollama(port, client, request).await
                },
            )
            .layer(axum::Extension(client.clone()));
        tasks.push(tokio::spawn(
            async move { axum::serve(listener, app).await },
        ));
    }
    Ok(tasks)
}

async fn forward_ollama(
    port: u16,
    client: reqwest::Client,
    request: axum::extract::Request,
) -> axum::response::Response {
    use axum::{body::Body, http::header, response::IntoResponse};
    let (mut parts, body) = request.into_parts();
    let authority = parts
        .headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<axum::http::uri::Authority>().ok());
    let host = authority.as_ref().map_or("", |authority| authority.host());
    let host = host.trim_end_matches('.');
    let offset = match host {
        host if host.eq_ignore_ascii_case("v-scheduler-ollama-qa") => 0,
        host if host.eq_ignore_ascii_case("v-scheduler-ollama-embedding") => 1,
        host if host.eq_ignore_ascii_case("v-scheduler-ollama-rerank") => 2,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let suffix = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str());
    let target = format!("http://v-scheduler-ollama:{}{suffix}", port + offset);
    remove_connection_headers(&mut parts.headers);
    parts.headers.remove(header::HOST);
    let response = client
        .request(parts.method, target)
        .headers(parts.headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;
    let Ok(response) = response else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let status = response.status();
    let mut headers = response.headers().clone();
    remove_connection_headers(&mut headers);
    let mut result = (status, Body::from_stream(response.bytes_stream())).into_response();
    *result.headers_mut() = headers;
    result
}

fn remove_connection_headers(headers: &mut axum::http::HeaderMap) {
    if let Some(connection) = headers.remove("connection") {
        if let Ok(value) = connection.to_str() {
            for name in value.split(',') {
                headers.remove(name.trim());
            }
        }
    }
    for name in [
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_guards_fence_weight_mutations_until_inference_ends() {
        let path = std::env::temp_dir().join(format!("node-backend-{}.lock", uuid::Uuid::new_v4()));
        let ongoing = file_guard(path.clone(), false).unwrap();
        let second = file_guard(path.clone(), false).unwrap();
        assert!(file_guard(path.clone(), true).is_err());
        drop((ongoing, second));
        let mutation = file_guard(path.clone(), true).unwrap();
        assert!(file_guard(path.clone(), false).is_err());
        drop(mutation);
        assert!(file_guard(path.clone(), false).is_ok());
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod ollama_origin_tests {
    use super::*;

    #[test]
    fn merged_addresses_are_role_specific_and_legacy_identity_is_preserved() {
        for (role, native, gateway) in [
            ("qa", 11434, 11535),
            ("embedding", 11435, 11536),
            ("rerank", 11436, 11537),
        ] {
            let origin = format!("http://v-scheduler-ollama:{gateway}/v1");
            assert_eq!(merged_ollama_origin(role, 11434), format!("http://v-scheduler-ollama:{native}"));
            assert_eq!(format!("{}/v1", merged_ollama_origin(role, 11535)), origin);
            for other in ["qa", "embedding", "rerank"] {
                assert_eq!(same_builtin_ollama_gateway(&origin, &legacy_ollama_gateway(other)), role == other);
            }
        }
    }
}
