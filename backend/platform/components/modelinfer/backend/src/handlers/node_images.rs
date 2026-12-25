// Only mounted on the embedded runtime's private loopback listener, outside /api.
use crate::{nodes, state::AppState};
use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};
use std::sync::Arc;

pub async fn sources(State(s): State<Arc<AppState>>) -> Result<Json<Vec<Value>>, StatusCode> {
    let rows = nodes::list_nodes(&s.db)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(
        rows.into_iter()
            .filter(|n| n.access_mode == "ssh")
            .map(|n| json!({"id":n.id,"name":n.name,"host":n.host,"status":n.status}))
            .collect(),
    ))
}

async fn target(s: &AppState, id: &str) -> Result<crate::ssh::SshTarget, StatusCode> {
    let n = nodes::get_node(&s.db, id)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if n.access_mode != "ssh" {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(nodes::ssh_target_of(&n))
}

pub async fn inventory(
    State(s): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<Value>>, StatusCode> {
    let t = target(&s, &id).await?;
    // Only return image metadata. Never transmit image environment or history.
    let cmd = r#"set -e
ids=$(docker image ls --no-trunc -q)
if [ -n "$ids" ]; then
  printf '%s\n' "$ids" | sort -u | xargs -r -n 32 docker image inspect --format '{"Id":{{json .Id}},"RepoTags":{{json .RepoTags}},"Size":{{.Size}}}'
fi"#;
    let out = s
        .ssh
        .run(&t, cmd)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !out.success() {
        return Err(StatusCode::BAD_GATEWAY);
    }
    out.stdout
        .lines()
        .filter(|v| !v.is_empty())
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()
        .map(Json)
        .map_err(|_| StatusCode::BAD_GATEWAY)
}

pub async fn export(
    State(s): State<Arc<AppState>>,
    Path((id, digest)): Path<(String, String)>,
) -> Result<Body, StatusCode> {
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let t = target(&s, &id).await?;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tokio::task::spawn_blocking(move || {
        if crate::ssh::save_image(&t, &digest, &tx).is_err() {
            let _ = tx.blocking_send(Err(std::io::Error::other("SSH image export failed")));
        }
    });
    Ok(Body::from_stream(futures::stream::unfold(
        rx,
        |mut rx| async move { rx.recv().await.map(|item| (item, rx)) },
    )))
}
