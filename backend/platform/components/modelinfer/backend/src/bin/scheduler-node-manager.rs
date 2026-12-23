#[path = "../../../../../shared/application_backend.rs"]
mod application_backend;
#[path = "../../../../../shared/application_backend_channel.rs"]
mod backend_channel;
use modelinfer::image_delivery;
#[path = "scheduler-node-manager/host_resources.rs"]
mod host_resources;
#[path = "scheduler-node-manager/inference_images.rs"]
mod inference_images;
#[path = "scheduler-node-manager/ollama_nodes.rs"]
mod ollama_nodes;
#[path = "scheduler-node-manager/compute_agent.rs"]
mod compute_agent;

use base64::{Engine as _, engine::general_purpose::STANDARD};

use application_backend::{Instance, Operation, RuntimeState};
use std::{collections::HashMap, net::Ipv4Addr, sync::Arc, time::{Duration, Instant}};

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use clap::Parser;
use modelinfer::{
    db,
    error::{ModelinferError, codes},
    nfs::{self, ResolveInput},
    nodes::{self, NodeCreate, NodeUpdate, NodeView},
    platform::{PlatformClient, RealPlatformClient, context_token_path, platform_base_from_env},
    ssh::{RealSshExec, SshExec, SshTarget},
};
use sea_orm::{DatabaseConnection, TryIntoModel};
use serde_json::{Value, json};

#[derive(Parser)]
struct Config {
    #[arg(long, env = "SCHEDULER_NODE_DATABASE_URL", hide_env_values = true)]
    database_url: String,
    #[arg(long, default_value_t = 38121)]
    port: u16,
    #[arg(
        long,
        env = "SCHEDULER_NODE_TEST_IMAGE",
        default_value = "docker.io/library/busybox:1.37.0"
    )]
    test_image: String,
}

struct Manager {
    db: DatabaseConnection,
    ssh: RealSshExec,
    test_image: String,
    connection_errors: tokio::sync::Mutex<HashMap<String, &'static str>>,
    image_jobs: tokio::sync::Mutex<HashMap<String, ImageJob>>,
    image_slots: tokio::sync::Semaphore,
    inference_images: inference_images::Jobs,
    ollama_lifecycle: tokio::sync::Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    ollama_progress: std::sync::Mutex<HashMap<String, ollama_nodes::DeploymentProgress>>,
    ollama_destinations: tokio::sync::Mutex<HashMap<(String,String),HashMap<String,std::net::SocketAddrV4>>>,
    ollama_connections: Arc<tokio::sync::Semaphore>,
}

type App = State<Arc<Manager>>;
type Result<T> = std::result::Result<Json<T>, ModelinferError>;
struct ImageJob {
    started: Instant,
    task: tokio::task::JoinHandle<std::result::Result<(), ModelinferError>>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    anyhow::ensure!(
        valid_image(&config.test_image),
        "invalid node runtime test image"
    );
    let db = db::connect(&config.database_url)
        .await
        .map_err(|error| anyhow::anyhow!("node database initialization failed ({})", error.code))?;
    let manager = Arc::new(Manager {
        db,
        ssh: RealSshExec::node_manager(),
        test_image: config.test_image,
        connection_errors: tokio::sync::Mutex::new(HashMap::new()),
        image_jobs: tokio::sync::Mutex::new(HashMap::new()),
        image_slots: tokio::sync::Semaphore::new(2),
        inference_images: Default::default(),
        ollama_lifecycle: Default::default(),
        ollama_progress: Default::default(),
        ollama_destinations: Default::default(),
        ollama_connections: Arc::new(tokio::sync::Semaphore::new(48)),
    });
    tokio::spawn(recheck_connections(manager.clone()));
    if modelinfer::ssh::local_host_access_enabled() {
        tokio::spawn(discover_primary(manager.clone()));
    }
    let app = Router::new()
        .route("/ready", get(|| async { "ready" }))
        .route("/nodes", get(list).post(create))
        .route("/nodes/{id}", axum::routing::put(update).delete(delete))
        .route("/nodes/model-hub-check", post(check_new_model_hub))
        .route("/nodes/{id}/model-hub-check", post(check_updated_model_hub))
        .route("/nodes/{id}/rescan", post(rescan))
        .route("/nodes/{id}/resources", get(resources))
        .route("/nodes/{id}/runtime", post(runtime))
        .route("/nodes/{id}/inference-images", post(inference_images::handle))
        .route("/nodes/{id}/application-backend", post(application_backend))
        .route("/nodes/{id}/compute-agent", post(compute_agent::handle))
        .route("/nodes/{id}/application-backend/channel", post(application_backend_channel))
        .route("/nodes/{id}/application-model-hub/{operation}", post(application_model_hub))
        .route("/ollama-bundle-progress", get(ollama_nodes::progress))
        .route("/nodes/{id}/ollama-bundle", post(ollama_nodes::lifecycle))
        .route("/nodes/{id}/ollama-bundle/{owner}/{role}/{*path}", axum::routing::any(ollama_nodes::proxy))
        .with_state(manager);
    let socket = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).await?;
    axum::serve(socket, app).await?;
    Ok(())
}

async fn discover_primary(app: Arc<Manager>) {
    let env = std::env::vars().collect::<HashMap<_, _>>();
    let platform = RealPlatformClient::new(
        platform_base_from_env(&env), context_token_path(&env), "com.ictrek.v-scheduler",
    );
    let preferred = tokio::time::timeout(Duration::from_secs(5), platform.device_info()).await
        .ok().and_then(std::result::Result::ok).map(|device| device.ip_addr).unwrap_or_default();
    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
        let Ok(existing) = nodes::list_nodes(&app.db).await else { continue };
        if existing.iter().any(|node| node.access_mode == "local") {
            return;
        }
        let Ok(Ok(info)) = tokio::time::timeout(
            Duration::from_secs(30),
            nodes::probe_local(&app.ssh, &preferred),
        ).await else { continue };
        // Keep existing SSH records and their deployment IDs intact.
        if existing.iter().any(|node| node.host == info.host) {
            return;
        }
        let Ok(request) = serde_json::from_value::<NodeCreate>(json!({
            "name": info.scan.hostname,
            "host": info.host,
            "access_mode": "local",
        })) else { return };
        if matches!(
            tokio::time::timeout(Duration::from_secs(40), nodes::create_node(&app.db, &app.ssh, request)).await,
            Ok(Ok(_))
        ) {
            return;
        }
    }
}

fn connection_code(error: &ModelinferError) -> &'static str {
    if error.msg.contains("认证") {
        "NODE_SSH_AUTH_REJECTED"
    } else if error.code == codes::NODE_SUDO_FAILED {
        "NODE_SSH_SUDO_FAILED"
    } else if error.msg.contains("超时") {
        "NODE_SSH_CHECK_TIMEOUT"
    } else {
        "NODE_SSH_UNREACHABLE"
    }
}

async fn recheck_connections(app: Arc<Manager>) {
    loop {
        tokio::time::sleep(Duration::from_secs(45)).await;
        let Ok(mut nodes) = nodes::list_nodes(&app.db).await else {
            continue;
        };
        nodes.sort_by(|left, right| left.last_checked_at.cmp(&right.last_checked_at));
        let mut checks = tokio::task::JoinSet::new();
        for node in nodes.into_iter().take(8) {
            let app = app.clone();
            checks.spawn(async move {
                let result = tokio::time::timeout(
                    Duration::from_secs(14),
                    nodes::test_node(&app.db, &app.ssh, &node.id),
                )
                .await;
                let mut errors = app.connection_errors.lock().await;
                match result {
                    Ok(Ok(_)) => {
                        errors.remove(&node.id);
                    }
                    Ok(Err(error)) => {
                        errors.insert(node.id, connection_code(&error));
                    }
                    Err(_) => {
                        errors.insert(node.id, "NODE_SSH_CHECK_TIMEOUT");
                    }
                }
            });
        }
        while checks.join_next().await.is_some() {}
    }
}

async fn list(State(app): App) -> Result<Vec<Value>> {
    let nodes = nodes::list_nodes(&app.db).await?;
    let errors = app.connection_errors.lock().await;
    Ok(Json(
        nodes
            .iter()
            .map(|node| {
                let mut value = json!(node);
                value["connection_error"] = json!(errors.get(&node.id));
                value
            })
            .collect(),
    ))
}

async fn create(State(app): App, Json(req): Json<NodeCreate>) -> Result<Value> {
    let needed = req.app_model_hub_local;
    let draft = nodes::prepare_node_create(&app.db, &app.ssh, req).await?;
    if needed {
        require_model_hub(&app, &draft).await?;
    }
    let saved = nodes::insert_node(&app.db, draft).await?;
    Ok(saved_node(saved, needed))
}

async fn update(
    State(app): App,
    Path(id): Path<String>,
    Json(req): Json<NodeUpdate>,
) -> Result<Value> {
    let needed = req.app_model_hub_local == Some(true);
    let previous = nodes::get_node(&app.db, &id).await?;
    let draft = nodes::prepare_node_update(&app.db, &app.ssh, &id, req).await?;
    if needed {
        require_model_hub(&app, &draft).await?;
    }
    let saved = nodes::persist_node_update(&app.db, draft).await?;
    let changed = (previous.app_model_hub_local, previous.app_model_hub_nfs)
        != (saved.app_model_hub_local, saved.app_model_hub_nfs);
    let mut reply = saved_node(saved, needed);
    reply.0["weight_policy_changed"] = json!(changed);
    Ok(reply)
}

fn saved_node(saved: NodeView, checked: bool) -> Json<Value> {
    let mut response = json!(saved);
    if checked {
        response["target_model_hub_available"] = json!(true);
    }
    Json(response)
}

async fn check_new_model_hub(State(app): App, Json(req): Json<NodeCreate>) -> Result<Value> {
    let draft = nodes::prepare_node_create(&app.db, &app.ssh, req).await?;
    Ok(Json(json!({"target_model_hub_available": model_hub_available(&app, &draft).await?})))
}

async fn check_updated_model_hub(
    State(app): App, Path(id): Path<String>, Json(req): Json<NodeUpdate>,
) -> Result<Value> {
    let draft = nodes::prepare_node_update(&app.db, &app.ssh, &id, req).await?;
    Ok(Json(json!({"target_model_hub_available": model_hub_available(&app, &draft).await?})))
}

async fn application_model_hub(
    State(app): App, Path((id, operation)): Path<(String, String)>, Json(body): Json<Value>,
) -> Result<Value> {
    let unavailable = || ModelinferError::new(codes::SSH_COMMAND_FAILED, "target Model Hub unavailable");
    let (path, options, body) = match operation.as_str() {
        "models" => ("models", "", Vec::new()),
        "tasks" => ("tasks", "", Vec::new()),
        "pull" if matches!(body["source"].as_str(), Some("hf" | "ms")) =>
            ("models/pull", "--header 'Content-Type: application/json' --data-binary @-",
                serde_json::to_vec(&body).map_err(|_| unavailable())?),
        _ => return Err(ModelinferError::new(codes::PARAM_INVALID, "invalid Model Hub operation")),
    };
    let node = nodes::get_node(&app.db, &id).await?;
    if !node.app_model_hub_local {
        return Err(unavailable());
    }
    let view = NodeView::from(node.clone());
    let target = nodes::ssh_target_of(&node);
    let profile = view.profile.as_deref().ok_or_else(unavailable)?;
    let (_, container) = ollama_nodes::probe_local_hub(&app, &target, profile).await?.ok_or_else(unavailable)?;
    let command = format!("docker exec -i '{container}' curl --silent --noproxy '*' --max-time 12 \
        --max-filesize 6291456 {options} --write-out '\\n%{{http_code}}' http://127.0.0.1:6005/api/v1/{path}");
    let output = app.ssh.run_with_docker_input(
        &target, &command, std::io::Cursor::new(body), Duration::from_secs(15),
    ).await?;
    let (payload, status) = output.stdout.rsplit_once('\n').ok_or_else(unavailable)?;
    let status = status.parse::<u16>().ok().filter(|s| (200..=599).contains(s)).ok_or_else(unavailable)?;
    if !output.success() || payload.len() > 6291456 {
        return Err(unavailable());
    }
    let data: Value = serde_json::from_str(payload).map_err(|_| unavailable())?;
    Ok(Json(json!({"status": status, "data": data})))
}

async fn model_hub_available(
    app: &Manager, draft: &modelinfer::entities::node::ActiveModel,
) -> std::result::Result<bool, ModelinferError> {
    let node = draft.clone().try_into_model()
        .map_err(|_| ModelinferError::new(codes::PARAM_INVALID, "invalid_node_draft"))?;
    let target = nodes::ssh_target_of(&node);
    let view = NodeView::from(node);
    if ollama_nodes::device_profile_mismatch(&view) {
        return Err(ModelinferError::new(codes::PARAM_INVALID, "target_model_hub_profile_mismatch"));
    }
    let profile = view.profile.as_deref()
        .ok_or_else(|| ModelinferError::new(codes::PARAM_INVALID, "target_model_hub_profile_mismatch"))?;
    ollama_nodes::probe_local_export(app, &target, profile).await.map(|mount| mount.is_some())
}

async fn require_model_hub(
    app: &Manager, draft: &modelinfer::entities::node::ActiveModel,
) -> std::result::Result<(), ModelinferError> {
    if model_hub_available(app, draft).await? {
        Ok(())
    } else {
        Err(ModelinferError::new(codes::PARAM_INVALID, "target_model_hub_required"))
    }
}

async fn delete(State(app): App, Path(id): Path<String>) -> Result<Value> {
    nodes::delete_node(&app.db, &id).await?;
    app.connection_errors.lock().await.remove(&id);
    Ok(Json(json!({"removed": true})))
}

async fn rescan(State(app): App, Path(id): Path<String>) -> Result<NodeView> {
    // Record failed connections as offline. Refresh hardware only after the
    // stored SSH credentials have been verified.
    if let Err(error) = nodes::test_node(&app.db, &app.ssh, &id).await {
        app.connection_errors
            .lock()
            .await
            .insert(id, connection_code(&error));
        return Err(error);
    }
    app.connection_errors.lock().await.remove(&id);
    Ok(Json(nodes::rescan_node(&app.db, &app.ssh, &id).await?))
}

async fn resources(State(app): App, Path(id): Path<String>) -> Result<Value> {
    let node = nodes::get_node(&app.db, &id).await?;
    let target = nodes::ssh_target_of(&node).with_sudo_password("");
    let output = app.ssh.run_with_timeout(&target, host_resources::COMMAND, Duration::from_secs(6)).await?;
    let mut sample = host_resources::parse(&output.stdout).ok_or_else(|| ModelinferError::new(
        codes::SSH_COMMAND_FAILED, "resource_sample_unavailable",
    ))?;
    if sample["gpus"].as_array().is_some_and(Vec::is_empty) {
        let gpus: Vec<_> = NodeView::from(node).gpu_devices.into_iter().map(|gpu| {
            json!({"name": gpu.name, "memory_type": "unknown", "utilization_percent": null,
                "total_mib": Some(gpu.memory_total_mib).filter(|n| *n > 0), "free_mib": null})
        }).collect();
        sample["gpus"] = json!(gpus);
    }
    Ok(Json(sample))
}

async fn runtime(State(app): App, Path(id): Path<String>) -> Result<Value> {
    let node = nodes::get_node(&app.db, &id).await?;
    let target = nodes::ssh_target_of(&node);
    let image = &app.test_image;
    let result = app
        .ssh
        .run_with_timeout(
            &target,
            &format!("docker pull '{image}' >/dev/null"),
            Duration::from_secs(150),
        )
        .await?;
    if !result.success() {
        return Err(ModelinferError::new(
            codes::SSH_COMMAND_FAILED,
            "image_pull_failed",
        ));
    }
    let name = format!("v-scheduler-node-check-{}", ulid::Ulid::new());
    let result = app
        .ssh
        .run_with_timeout(
            &target,
            &format!(
                "trap 'docker rm -f {name} >/dev/null 2>&1 || true' EXIT; \
                 timeout 20s docker run --rm --pull=never --name {name} --network none \
                 --read-only --cap-drop ALL --entrypoint /bin/true '{image}'"
            ),
            Duration::from_secs(40),
        )
        .await?;
    if !result.success() {
        return Err(ModelinferError::new(
            codes::SSH_COMMAND_FAILED,
            "container_start_failed",
        ));
    }
    Ok(Json(
        json!({"image": image, "pulled": true, "started": true}),
    ))
}

fn valid_image(value: &str) -> bool {
    (1..=256).contains(&value.len())
        && value.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"./_:@-".contains(&ch))
}

fn model_hub_mount_dir(deployment_id: &str) -> String {
    format!("/var/lib/v-scheduler/model-hub/{deployment_id}")
}

// Docker retains the configured bind source even if NFS was absent at boot.
// Compare the actual read-only NFS superblock on both sides of the bind.
fn mounted_hub(id: &str) -> String {
    let dir = model_hub_mount_dir(id);
    format!(r#"pid=$(docker inspect --format '{{{{.State.Pid}}}}' "$current") &&
test "$pid" -gt 0 &&
awk -v src='{dir}' '
  $6 ~ /^ro(,|$)/ && / - nfs4? / {{
    if (NR==FNR && $5==src) dev=$3
    if (NR!=FNR && $5=="/modelhub-shared" && $3==dev) ok=1
  }}
  END {{exit !ok}}
' /proc/self/mountinfo "/proc/$pid/mountinfo""#)
}

async fn mount_model_hub(target: &SshTarget, deployment_id: &str) -> Option<String> {
    let env = std::env::vars().collect::<HashMap<_, _>>();
    let token_path = context_token_path(&env).filter(|path| path.is_file())?;
    let platform = RealPlatformClient::new(
        platform_base_from_env(&env), Some(token_path), "com.ictrek.v-scheduler",
    );
    let node_hosts = [target.host.clone()];
    let input = ResolveInput {
        config_name: nfs::MODEL_HUB_CONFIG,
        fallback_hub_path: env.get("MODELINFER_MODEL_HUB_PATH").map_or("", String::as_str),
        nfs_server_override: env.get("MODELINFER_NFS_SERVER").map_or("", String::as_str),
        node_hosts: &node_hosts,
    };
    let resolved = tokio::time::timeout(Duration::from_secs(8), nfs::resolve_nfs(&platform, &input))
        .await.ok()?.ok()?;
    let path = std::path::Path::new(&resolved.host_path);
    let export = std::path::Path::new(&resolved.nfs_export_path);
    if !path.is_absolute() || !export.is_absolute() || !path.starts_with(export)
        || path.components().any(|component| matches!(component, std::path::Component::ParentDir))
        || resolved.host_path.contains(['\'', ',', '\n', '\r', '\0'])
    {
        return None;
    }
    let server = resolved.nfs_server.parse::<Ipv4Addr>().ok()?;
    let source = format!("{server}:{}", resolved.host_path);
    let dir = model_hub_mount_dir(deployment_id);
    let mount = nfs::build_mount_cmd(&dir, &source, true, false);
    let command = format!(
        "{mount}\n\
         test \"$(findmnt -rn -M '{dir}' -o SOURCE)\" = '{source}' && \
         findmnt -rn -M '{dir}' -o OPTIONS | grep -Eq '(^|,)ro(,|$)'",
    );
    RealSshExec::new().run_with_timeout(target, &command, Duration::from_secs(15))
        .await.ok()?.success().then_some(dir)
}

async fn application_backend(
    State(app): App,
    Path(id): Path<String>,
    Json(instance): Json<Instance>,
) -> Result<RuntimeState> {
    let node = nodes::get_node(&app.db, &id).await?;
    if !instance.valid() || node.host.parse::<Ipv4Addr>() != Ok(instance.host) {
        return Err(ModelinferError::new(
            codes::PARAM_INVALID,
            "invalid_backend_target",
        ));
    }
    let name = instance.name();
    let target = nodes::ssh_target_of(&node);
    if instance.operation == Operation::Ensure {
        let mut jobs = app.image_jobs.lock().await;
        jobs.retain(|id, job| id == &instance.id || !job.task.is_finished()
            || job.started.elapsed() < Duration::from_secs(7200));
        match jobs.get(&instance.id) {
            Some(job) if !job.task.is_finished() => return Ok(Json(RuntimeState::Pending)),
            Some(_) => {
                let job = jobs.remove(&instance.id).expect("image job exists");
                drop(jobs);
                job.task.await.map_err(|_| ModelinferError::new(codes::SSH_COMMAND_FAILED, "backend_image_pull_failed"))??;
            }
            None if jobs.len() >= 32 => return Ok(Json(RuntimeState::Pending)),
            None => {
                let owner = app.clone();
                let image = instance.image.clone();
                let target = target.clone();
                let arch = node.arch.clone();
                let job = tokio::spawn(async move {
                    let _slot = owner.image_slots.acquire().await.map_err(|_| {
                        ModelinferError::new(codes::SSH_COMMAND_FAILED, "backend_image_pull_failed")
                    })?;
                    let repository = application_backend::image_repository(&image).ok_or_else(|| {
                        ModelinferError::new(codes::PARAM_INVALID, "invalid_backend_target")
                    })?;
                    image_delivery::prepare(&owner.ssh, &target, &image, repository, &arch, |_| {}).await
                });
                jobs.insert(instance.id.clone(), ImageJob { started: Instant::now(), task: job });
                return Ok(Json(RuntimeState::Pending));
            }
        }
    } else if instance.operation == Operation::Remove {
        if let Some(job) = app.image_jobs.lock().await.remove(&instance.id) {
            job.task.abort();
        }
    }
    let state_check = format!(
        "docker info >/dev/null || exit 1\n\
         current=$(docker ps -aq --filter 'name=^/{name}$') || exit 1\n\
         if test -n \"$current\"; then\n\
           owner=$(docker inspect --format '{{{{index .Config.Labels \"com.ictrek.v-scheduler.backend\"}}}}' \"$current\") || exit 1\n\
           test \"$owner\" = '{}' || exit 1\n\
           running=$(docker inspect --format '{{{{.State.Running}}}}' \"$current\") || exit 1\n\
         fi\n",
        instance.id,
    );
    let operation = match instance.operation {
        Operation::Status if node.app_model_hub_nfs && !node.app_model_hub_local => {
            let dir = model_hub_mount_dir(&instance.id);
            let check = mounted_hub(&instance.id);
            format!(r#"if test -z "$current"; then echo absent
elif test "$running" != true; then echo stopped
else
  mounts=$(docker inspect --format '{{{{range .Mounts}}}}{{{{println .Type .Source .Destination .RW}}}}{{{{end}}}}' "$current") || exit 1
  if printf '%s\n' "$mounts" | grep -Fxq 'bind {dir} /modelhub-shared false'; then
    if {check}; then echo running; else echo missing_hub; fi
  else echo running; fi
fi"#)
        }
        Operation::Status => String::from(
            "if test -z \"$current\"; then echo absent; elif test \"$running\" = true; then echo running; else echo stopped; fi",
        ),
        Operation::Remove => {
            let dir = model_hub_mount_dir(&instance.id);
            let purge = if instance.delete_weights {
                // The deployment volume may also hold application data. Mount only that
                // volume and delete the standardized transfer directory, never the NFS mount.
                format!(
                    "volumes=$(docker volume ls -q --filter 'name=^{name}-data$') || exit 1\n\
                     if printf '%s\\n' \"$volumes\" | grep -Fxq '{name}-data'; then\n\
                       docker run --rm --pull=never --network none --read-only --user 0:0 \
                         --cap-drop ALL --cap-add DAC_OVERRIDE --security-opt no-new-privileges \
                         --mount 'type=volume,src={name}-data,dst=/data,volume-nocopy' \
                         --entrypoint /bin/sh '{}' -c 'rm -rf -- /data/weight-transfers' >/dev/null \
                         || {{ echo weight_cleanup_failed; exit 1; }}\nfi\n",
                    instance.image,
                )
            } else {
                String::new()
            };
            format!(
                "if test -n \"$current\"; then docker rm -f \"$current\" >/dev/null || exit 1; fi; \
                 if mountpoint -q '{dir}'; then umount '{dir}' 2>/dev/null || sudo -n umount '{dir}' || exit 1; fi; \
                 rmdir '{dir}' 2>/dev/null || true;\n{purge}echo absent"
            )
        }
        Operation::Ensure => {
            let gpu = if instance.nvidia {
                "--runtime=nvidia --env NVIDIA_VISIBLE_DEVICES=all --env NVIDIA_DRIVER_CAPABILITIES=compute,utility "
            } else {
                ""
            };
            let mut limits = String::new();
            if let Some(cpu) = instance.cpu_millicores {
                limits.push_str(&format!("--cpus {:.3} ", f64::from(cpu) / 1000.0));
            }
            if let Some(memory) = instance.memory_mib {
                limits.push_str(&format!("--memory {memory}m "));
            }
            let config = instance.config_b64.as_deref().unwrap_or("e30=");
            let channel_env = instance.channel_token.as_deref()
                .map(|token| format!("--mount 'type=volume,source={name}-data,target=/data' --env 'V_SCHEDULER_BACKEND_CHANNEL_TOKEN={token}' "))
                .unwrap_or_default();
            let model_hub = if instance.channel_token.is_some() && node.app_model_hub_nfs && !node.app_model_hub_local {
                mount_model_hub(&target, &instance.id).await
            } else {
                None
            };
            let mut model_hub_mount = model_hub.map(|dir| {
                format!("--mount 'type=bind,src={dir},target=/modelhub-shared,readonly' ")
            }).unwrap_or_default();
            if instance.channel_token.is_some() && node.app_model_hub_local {
                let view = NodeView::from(node.clone());
                if let Some(profile) = view.profile.as_deref() {
                    if let Some(export) = ollama_nodes::local_export(&app, &target, profile).await {
                        model_hub_mount = export.mount_args();
                    }
                }
            }
            format!(
                "if test -n \"$current\"; then\n\
                   test \"$running\" = true || docker start \"$current\" >/dev/null || exit 1\n\
                 else\n\
                   if ! docker image inspect '{}' >/dev/null 2>&1; then echo image_pull_failed; exit 1; fi
\
                   docker run --detach --pull=never --name '{name}' --restart unless-stopped \
                     --label 'com.ictrek.v-scheduler.backend={}' --security-opt no-new-privileges \
                     -p '{}:{}/tcp' {gpu}{limits}{channel_env}{model_hub_mount}--env 'V_SCHEDULER_BACKEND_CONFIG_B64={config}' '{}' >/dev/null || exit 1\n\
                 fi\n\
                 docker inspect --format '{{{{.State.Running}}}}' '{name}' | grep -qx true || exit 1\n\
                 echo running",
                instance.image, instance.id, instance.host_port, instance.container_port, instance.image,
            )
        }
    };
    let output = app
        .ssh
        .run_with_timeout(
            &target,
            &format!("{state_check}{operation}"),
            Duration::from_secs(if instance.operation == Operation::Ensure {
                150
            } else if instance.delete_weights {
                120
            } else {
                15
            }),
        )
        .await?;
    match (output.success(), output.stdout.lines().last()) {
        (true, Some("missing_hub")) => {
            if instance.repair_mount && mount_model_hub(&target, &instance.id).await.is_some() {
                let check = mounted_hub(&instance.id);
                let cmd = format!(r#"{state_check}
test "$running" = true || exit 1
if {check}; then exit 0; fi
docker restart "$current" >/dev/null || exit 1
{check}"#);
                if app.ssh.run_with_timeout(&target, &cmd, Duration::from_secs(45))
                    .await.is_ok_and(|result| result.success()) {
                    return Ok(Json(RuntimeState::Running));
                }
            }
            Ok(Json(RuntimeState::Pending))
        }
        (true, Some("running")) => Ok(Json(RuntimeState::Running)),
        (true, Some("stopped")) => Ok(Json(RuntimeState::Stopped)),
        (true, Some("absent")) => Ok(Json(RuntimeState::Absent)),
        (false, Some("weight_cleanup_failed")) => Err(ModelinferError::new(
            codes::SSH_COMMAND_FAILED,
            "backend_weight_cleanup_failed",
        )),
        (false, Some("image_pull_failed")) => Err(ModelinferError::new(
            codes::SSH_COMMAND_FAILED,
            "backend_image_pull_failed",
        )),
        _ if output.stderr.contains("permission denied")
            && output.stderr.contains("Docker daemon") =>
        {
            Err(ModelinferError::new(
                codes::SSH_COMMAND_FAILED,
                "backend_docker_access_denied",
            ))
        }
        _ if output.stderr.contains("port is already allocated")
            || output.stderr.contains("address already in use") =>
        {
            Err(ModelinferError::new(
                codes::SSH_COMMAND_FAILED,
                "backend_host_port_busy",
            ))
        }
        _ => Err(ModelinferError::new(
            codes::SSH_COMMAND_FAILED,
            "backend_container_operation_failed",
        )),
    }
}

async fn application_backend_channel(
    State(app): App,
    Path(id): Path<String>,
    Json(packet): Json<backend_channel::Packet>,
) -> Result<backend_channel::Reply> {
    fn unavailable() -> ModelinferError {
        ModelinferError::new(codes::SSH_COMMAND_FAILED, "application backend channel unavailable")
    }
    let node = nodes::get_node(&app.db, &id).await?;
    if !packet.valid_target() || node.host.parse::<Ipv4Addr>() != Ok(packet.host) {
        return Err(ModelinferError::new(codes::PARAM_INVALID, "invalid backend channel target"));
    }
    let bytes = STANDARD.decode(&packet.body_b64).map_err(|_| unavailable())?;
    let (method, path, content_type) = packet.operation.request(bytes.len()).ok_or_else(unavailable)?;
    let probe = matches!(&packet.operation, backend_channel::Operation::ModelHub);
    let target = nodes::ssh_target_of(&node);
    let configured_transport = if node.app_model_hub_local { "local" }
        else if node.app_model_hub_nfs { "nfs" } else { "ssh" };
    let mount_unavailable = || Json(backend_channel::Reply { status: 200,
        data: json!({"state": "unavailable", "configured_transport": configured_transport}) });
    let transport = if probe {
        let mount = if node.app_model_hub_local {
            let view = NodeView::from(node.clone());
            match view.profile.as_deref() {
                Some(profile) => ollama_nodes::local_export(&app, &target, profile).await,
                None => None,
            }.map(|export| {
                let (field, expected) = export.mount_identity();
                (field, expected, "local")
            })
        } else if node.app_model_hub_nfs {
            Some((
                ".Source",
                vec![format!("bind {} /modelhub-shared false", model_hub_mount_dir(&packet.deployment_id))],
                "nfs",
            ))
        } else {
            None
        };
        let Some((source_field, expected, transport)) = mount else {
            return Ok(mount_unavailable());
        };
        let container = format!("vs-backend-{}", packet.deployment_id);
        let mut script = format!(
            "set -eu\nmounts=$(docker inspect --format '{{{{range .Mounts}}}}{{{{println .Type {source_field} .Destination .RW}}}}{{{{end}}}}' '{container}')\n"
        );
        for mount in expected {
            script.push_str(&format!("printf '%s\\n' \"$mounts\" | grep -Fxq '{mount}'\n"));
        }
        if transport == "nfs" {
            script.push_str(&format!("current='{container}'\n{}\n", mounted_hub(&packet.deployment_id)));
        }
        let mounted = app.ssh.run_with_docker_input(
            &target, "/bin/sh -s", std::io::Cursor::new(script.into_bytes()), Duration::from_secs(10)
        ).await.is_ok_and(|out| out.success());
        if !mounted {
            return Ok(mount_unavailable());
        }
        Some(transport)
    } else {
        None
    };
    let mut input = packet.token.into_bytes();
    input.push(b'\n');
    input.extend_from_slice(&bytes);
    // Pass the bearer outside command arguments. The destination and path come
    // from the port allocator and the fixed operation enum, never caller URLs.
    let data = content_type.map(|kind| format!("--header 'Content-Type: {kind}' --data-binary @- "))
        .unwrap_or_default();
    let timeout = packet.operation.timeout_seconds();
    let limit = packet.operation.max_reply_bytes();
    let command = format!(
        "umask 077; IFS= read -r token || exit 1; \
         headers=$(mktemp) || exit 1; trap 'rm -f \"$headers\"' EXIT; \
         printf 'Authorization: Bearer %s\\n' \"$token\" >\"$headers\" || exit 1; unset token; \
         curl --silent --max-time {timeout} --max-filesize {limit} --noproxy '*' \
         --request {method} --header @\"$headers\" {data}--write-out '\\n%{{http_code}}' \
         'http://127.0.0.1:{}{path}'",
        packet.host_port
    );
    let output = app.ssh.run_with_input(&nodes::ssh_target_of(&node), &command, input, Duration::from_secs(timeout + 5))
        .await.map_err(|_| unavailable())?;
    if !output.success() {
        return Err(unavailable());
    }
    let (body, status) = output.stdout.rsplit_once('\n').ok_or_else(unavailable)?;
    if body.len() > limit { return Err(unavailable()); }
    let status = status.parse::<u16>().ok().filter(|status| (200..=599).contains(status))
        .ok_or_else(unavailable)?;
    let mut data: serde_json::Value = if (200..300).contains(&status) {
        serde_json::from_str(body).map_err(|_| unavailable())?
    } else {
        backend_channel::shared_unavailable(status, body.as_bytes())
    };
    if let Some(transport) = transport {
        data["configured_transport"] = json!(configured_transport);
        if data["state"] == "ready" {
            data["weight_transport"] = json!(transport);
        }
    }
    Ok(Json(backend_channel::Reply { status, data }))
}

#[cfg(test)]
mod mount_tests {
    use super::*;

    #[test]
    fn require_same_read_only_nfs_in_host_and_container() {
        let script = mounted_hub("test")
            .replace("/proc/self/mountinfo", "\"$host_info\"")
            .replace("/proc/$pid/mountinfo", "\"$container_info\"");
        let status = std::process::Command::new("sh").args(["-c", &format!(r#"
set -eu
docker() {{ echo 123; }}
current=test
host_info=$(mktemp)
container_info=$(mktemp)
trap 'rm -f "$host_info" "$container_info"' EXIT
check() {{
{script}
}}
echo '2 1 0:3 / /var/lib/v-scheduler/model-hub/test ro,relatime - nfs server:/weights ro' > "$host_info"
for bad in '0:3 / /modelhub-shared ro - ext4 disk ro' '0:4 / /modelhub-shared ro - nfs server:/other ro' '0:3 / /modelhub-shared rw - nfs server:/weights rw'; do
    echo "4 3 $bad" > "$container_info"
    if check; then exit 1; fi
done
echo '4 3 0:3 / /modelhub-shared ro - nfs4 server:/weights ro' > "$container_info"
check
: > "$host_info"
if check; then exit 1; fi
"#)]).status().unwrap();
        assert!(status.success());
    }
}
