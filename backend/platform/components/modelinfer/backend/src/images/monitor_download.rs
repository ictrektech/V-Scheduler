//! Prepare monitoring dependencies through the built-in image service. Compute
//! nodes only consume the local registry and never need upstream access.
use super::{ImageDownloadProgress, ImageHubClient, RealImageHubClient};
use crate::error::{ModelinferError, codes};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, LazyLock}, time::Duration};
use tokio::sync::Mutex;

static DOWNLOADS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);

fn failure(message: impl Into<String>) -> ModelinferError {
    ModelinferError::new(codes::MONITOR_PULL_FAILED, message)
}

async fn response(request: reqwest::RequestBuilder) -> Result<Value, ModelinferError> {
    let reply = request.send().await.map_err(|e| failure(format!("Monitoring image service request failed: {e}")))?;
    let status = reply.status();
    let body: Value = reply.json().await.map_err(|_| failure(format!("Invalid monitoring image service response ({status})")))?;
    if !status.is_success() || body["code"].as_i64() != Some(0) {
        return Err(failure(format!("Monitoring image service failed ({status}, code {}): {}", body["code"], body["msg"].as_str().unwrap_or("request rejected"))));
    }
    Ok(body["data"].clone())
}

impl RealImageHubClient {
    pub(super) async fn download_monitor_image(&self, api: &str, repository: &str, tag: &str, progress: Option<&dyn ImageDownloadProgress>) -> Result<(), ModelinferError> {
        let image = format!("{repository}:{tag}");
        let key = format!("{api}/{image}");
        let lock = DOWNLOADS.lock().await.entry(key).or_default().clone();
        if let Some(progress) = progress {
            progress.update(&format!("Preparing automatic download: {image}")).await;
        }
        // Concurrent nodes share a transfer. A retry also resumes a live task
        // instead of launching another transfer after an activity/process retry.
        let _guard = lock.lock().await;
        if self.manifest_exists(repository, tag).await? { return Ok(()); }
        let api = api.trim_end_matches('/');
        let mut sources = Vec::new();
        // Reuse the image service's maintained mirror catalog, not a second
        // hostname list. Only public bundled monitoring dependencies use mirrors.
        let bundled = matches!(image.as_str(), crate::monitor::DEFAULT_NODE_EXPORTER_IMAGE | crate::monitor::DEFAULT_NVIDIA_GPU_EXPORTER_IMAGE);
        if bundled {
            if let Ok(preferred) = std::env::var("MODELINFER_MONITOR_DOCKER_MIRROR") {
                let preferred = preferred.trim();
                if !preferred.is_empty() {
                    sources.push(Some(preferred.to_owned()));
                }
            }
        }
        sources.push(None);
        if bundled {
            if let Ok(catalog) = response(self.client.get(format!("{api}/api/registry/mirrors"))).await {
                sources.extend(catalog["mirrors"].as_array().into_iter().flatten()
                    .filter(|entry| entry["upstream_registry"] == "docker.io")
                    .filter_map(|entry| entry["host"].as_str().map(|host| Some(host.to_owned())))
                    .take(2));
            }
        }
        let mut errors = Vec::new();
        let mut tried = std::collections::HashSet::new();
        for mirror in sources.into_iter().filter(|source| tried.insert(source.clone())) {
            let source = mirror.as_deref().unwrap_or("upstream");
            if let Some(progress) = progress {
                progress.update(&format!("Downloading {image} from {source}")).await;
            }
            match self.transfer_monitor_image(api, &image, mirror.as_deref(), progress).await {
                Ok(()) => return Ok(()),
                Err(error) => {
                    // A user's explicit cancellation must not start another job.
                    if error.msg.starts_with("Monitoring image download cancelled:") { return Err(error); }
                    errors.push(format!("{source}: {}", error.msg));
                }
            }
        }
        Err(failure(format!("Automatic download of {image} failed: {}", errors.join("; "))))
    }

    async fn transfer_monitor_image(&self, api: &str, image: &str, mirror: Option<&str>, progress: Option<&dyn ImageDownloadProgress>) -> Result<(), ModelinferError> {
        let expected_source = mirror.map(|host| format!("{host}/{}", image.split_once('/').unwrap().1)).unwrap_or_else(|| image.to_owned());
        let tasks = response(self.client.get(format!("{api}/api/tasks"))).await?;
        let existing = tasks["tasks"].as_array().into_iter().flatten().find(|task| {
            task["kind"] == "pull" && task["source"] == expected_source && task["arch"] == "all"
                && matches!(task["status"].as_str(), Some("pending" | "running"))
        }).and_then(|task| task["id"].as_str());
        let task_id = if let Some(id) = existing { id.to_owned() } else {
            let task = response(self.client.post(format!("{api}/api/registry/pull")).json(&json!({
                "image": image, "arch": "all", "insecure": false, "mirror": mirror,
                "timeout_minutes": 5, "retry_times": 1
            }))).await?;
            task["task_id"].as_str().filter(|id| !id.is_empty())
                .ok_or_else(|| failure("Monitoring image service returned no task ID"))?.to_owned()
        };
        let wait = async {
            loop {
                let task = response(self.client.get(format!("{api}/api/tasks/{task_id}"))).await?;
                if let Some(progress) = progress {
                    progress.update(&format!("Downloading {image} from {} · {} · {}", mirror.unwrap_or("upstream"), task["status"].as_str().unwrap_or("unknown"), task["progress"].as_str().unwrap_or(""))).await;
                }
                match task["status"].as_str() {
                    Some("succeeded") => return Ok(()),
                    Some("cancelled") => return Err(failure(format!("Monitoring image download cancelled: {image}"))),
                    Some("failed") => return Err(failure(format!("Download failed (code {}): {}", task["error_code"], task["error"].as_str().unwrap_or("upstream transfer failed")))),
                    Some("pending" | "running") => tokio::time::sleep(Duration::from_secs(2)).await,
                    _ => return Err(failure("Unknown monitoring image download task state")),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(3600), wait).await
            .map_err(|_| failure(format!("Timed out waiting for monitoring image {image}; redeploy to resume the download")))?

    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, Json, extract::State, http::StatusCode, routing::{get, head, post}};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone)]
    struct Fixture { pulls: Arc<AtomicUsize>, ready: Arc<AtomicUsize>, fail: bool, resume: bool, mirror: Arc<AtomicUsize> }
    async fn server(fail: bool, resume: bool) -> (String, Fixture, tokio::task::JoinHandle<()>) {
        let state = Fixture { pulls: Arc::new(AtomicUsize::new(0)), ready: Arc::new(AtomicUsize::new(0)), fail, resume, mirror: Arc::new(AtomicUsize::new(0)) };
        let app = Router::new()
            .route("/api/registry/mirrors", get(|| async { Json(json!({"code":0,"data":{"mirrors":[{"upstream_registry":"docker.io","host":"mirror.example"}]}})) }))
            .route("/v2/docker.io/prom/node-exporter/manifests/v1.12.0", head(|State(s): State<Fixture>| async move {
                if s.ready.load(Ordering::SeqCst) > 0 { StatusCode::OK } else { StatusCode::NOT_FOUND }
            }))
            .route("/api/tasks", get(|State(s): State<Fixture>| async move {
                Json(json!({"code":0,"data":{"tasks":if s.resume { vec![json!({"id":"test-task","kind":"pull","source":"docker.io/prom/node-exporter:v1.12.0","arch":"all","status":"running"})] } else { vec![] }}}))
            }))
            .route("/api/registry/pull", post(|State(s): State<Fixture>, Json(body): Json<Value>| async move {
                assert_eq!(body["image"], "docker.io/prom/node-exporter:v1.12.0");
                assert_eq!(body["arch"], "all");
                assert_eq!(body["insecure"], false);
                s.pulls.fetch_add(1, Ordering::SeqCst);
                if body["mirror"] == "mirror.example" { s.mirror.store(1, Ordering::SeqCst); }
                Json(json!({"code":0,"data":{"task_id":"test-task"}}))
            }))
            .route("/api/tasks/test-task", get(|State(s): State<Fixture>| async move {
                let failed = s.fail && !(s.resume && s.mirror.load(Ordering::SeqCst) > 0);
                if !failed { s.ready.store(1, Ordering::SeqCst); }
                Json(json!({"code":0,"data":{"status":if failed {"failed"} else {"succeeded"},"error":"upstream connection refused","error_code":20807}}))
            })).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap(); });
        (origin, state, task)
    }

    #[tokio::test]
    async fn missing_monitor_image_downloads_once_for_concurrent_nodes() {
        let (api, state, task) = server(false, false).await;
        let client = RealImageHubClient::new(&api);
        let prepare = || client.download_monitor_image(&api, "docker.io/prom/node-exporter", "v1.12.0", None);
        let (first, second) = tokio::join!(prepare(), prepare());
        first.unwrap(); second.unwrap();
        assert_eq!(state.pulls.load(Ordering::SeqCst), 1);
        assert!(client.manifest_exists("docker.io/prom/node-exporter", "v1.12.0").await.unwrap());
        task.abort();
    }

    #[tokio::test]
    async fn monitor_download_resumes_existing_task() {
        let (api, state, task) = server(false, true).await;
        RealImageHubClient::new(&api).download_monitor_image(&api, "docker.io/prom/node-exporter", "v1.12.0", None).await.unwrap();
        assert_eq!(state.pulls.load(Ordering::SeqCst), 0);
        task.abort();
    }

    #[tokio::test]
    async fn monitor_download_uses_catalog_mirror_when_upstream_fails() {
        let (api, state, task) = server(true, true).await;
        RealImageHubClient::new(&api).download_monitor_image(&api, "docker.io/prom/node-exporter", "v1.12.0", None).await.unwrap();
        assert_eq!(state.pulls.load(Ordering::SeqCst), 1);
        assert_eq!(state.mirror.load(Ordering::SeqCst), 1);
        task.abort();
    }

    #[tokio::test]
    async fn monitor_download_preserves_upstream_failure() {
        let (api, state, task) = server(true, false).await;
        let error = RealImageHubClient::new(&api).download_monitor_image(&api, "docker.io/prom/node-exporter", "v1.12.0", None).await.unwrap_err();
        assert_eq!(error.code, codes::MONITOR_PULL_FAILED);
        assert!(error.msg.contains("upstream connection refused"));
        assert_eq!(state.ready.load(Ordering::SeqCst), 0);
        task.abort();
    }
}
