use super::*;
use axum::{
    body::{Body, to_bytes},
    extract::Request as HttpRequest,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::net::SocketAddrV4;

#[path = "../../../../../../shared/ollama_node.rs"]
pub mod wire;
use wire::{Bundle, HUB_PORT, LABEL, Placement, ROLES, Runtime};

type Destinations = HashMap<String, SocketAddrV4>;
const PREFIX: &str = "v-scheduler-ollama-node";
const MANAGEMENT_ROLES: [&str; 4] = ["hub", "qa", "embedding", "rerank"];

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Deploy,
    Inspect,
    Remove,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    action: Action,
    bundle: Bundle,
    placement: Option<Placement>,
    #[serde(default)]
    delete_weights: bool,
}

fn failed(code: &'static str) -> ModelinferError {
    ModelinferError::new(codes::SSH_COMMAND_FAILED, code)
}

pub(super) fn device_profile_mismatch(node: &NodeView) -> bool {
    incompatible_device_profile(node.profile.as_deref(), node.detected_profile.as_deref())
}

fn incompatible_device_profile(selected: Option<&str>, detected: Option<&str>) -> bool {
    matches!(selected, Some("jetson-orin" | "jetson-thor" | "dgx-spark"))
        && detected.is_some()
        && selected != detected
        && (selected, detected) != (Some("jetson-thor"), Some("dgx-spark"))
}

async fn check_deploy_target(app: &Manager, target: &SshTarget, node: &NodeView) -> std::result::Result<(), ModelinferError> {
    let local = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|_| failed("ollama_node_identity_check_failed"))?;
    let script = r#"set -e
cat /proc/sys/kernel/random/boot_id
if [ -r /proc/device-tree/compatible ]; then tr '\000' '\n' </proc/device-tree/compatible; fi
cat /sys/class/dmi/id/product_name 2>/dev/null || true
"#;
    let remote = app.ssh.run_with_docker_input(
        target,
        "/bin/sh -s",
        std::io::Cursor::new(script.as_bytes()),
        Duration::from_secs(10),
    ).await.map_err(|_| failed("ollama_node_identity_check_failed"))?;
    let (remote_id, board) = remote.stdout.split_once('\n').unwrap_or((&remote.stdout, ""));
    let valid = |id: &str| id.len() == 36 && wire::owner_valid(&id.replace('-', ""));
    if !remote.success() || !valid(local.trim()) || !valid(remote_id.trim()) {
        return Err(failed("ollama_node_identity_check_failed"));
    }
    if local.trim() == remote_id.trim() {
        return Err(failed("ollama_node_target_is_local"));
    }
    let detected = nodes::profile::detect(&node.arch, board, "")
        .filter(|profile| matches!(*profile, "jetson-orin" | "jetson-thor" | "dgx-spark"))
        .or(node.detected_profile.as_deref());
    if incompatible_device_profile(node.profile.as_deref(), detected) {
        return Err(failed("ollama_node_profile_mismatch"));
    }
    Ok(())
}

fn valid_mirror(value: &str) -> bool {
    !value.contains('\'')
        && !value.chars().any(char::is_whitespace)
        && reqwest::Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
}

fn owned(name: &str, owner: &str) -> String {
    format!("verify_owner '{PREFIX}-{name}' '{owner}'")
}

fn inspect_script(profile: &str, owner: &str, placement: Option<Placement>) -> String {
    // Use compose project labels and the actual selected profile for existing installations.
    let suffix = wire::service_suffix(profile).expect("validated profile");
    let existing = if placement != Some(Placement::Managed) {
        format!(
            r#"
for c in $(docker ps -q --filter 'label=com.docker.compose.service=controller-{suffix}'); do
  project=$(docker inspect -f '{{{{index .Config.Labels "com.docker.compose.project"}}}}' "$c")
  case "$project" in vos-app-com-ictrek-v-scheduler-*) ;; *) continue ;; esac
  if ! docker inspect --format '{{{{range .Config.Env}}}}{{{{println .}}}}{{{{end}}}}' "$c" | grep -Fqx 'MODEL_HUB_PROFILE={profile}'; then continue; fi
  set -- "$@" "$project"
done
if [ "$#" -gt 1 ]; then echo multiple_existing; exit 1; fi
if [ "$#" -eq 1 ]; then
  echo existing
  if [ -n "$(docker ps -aq --filter "label=com.docker.compose.project=$1" --filter 'label=com.docker.compose.service=node-backend-{suffix}')" ]; then
    emit_ip hub node-backend-{suffix} 6005 "$1"
  else
    emit_ip hub controller-{suffix} 6005 "$1"
  fi
  combined=$(docker ps -aq --filter "label=com.docker.compose.project=$1" --filter 'label=com.docker.compose.service=ollama-{suffix}')
  {emit}
  exit 0
fi
"#,
            emit = ROLES.iter().enumerate().map(|(index,(role,_))| format!(
                "if [ -n \"$combined\" ]; then emit_ip {role} ollama-{suffix} {} \"$1\"; else emit_ip {role} ollama-{role}-{suffix} 11434 \"$1\"; fi",
                11434 + index,
            )).collect::<Vec<_>>().join("\n  ")
        )
    } else {
        String::new()
    };
    let managed_endpoints = std::iter::once(("hub", HUB_PORT))
        .chain(ROLES)
        .map(|(name, port)| format!("echo '{name} 127.0.0.1 {port}'"))
        .collect::<Vec<_>>()
        .join("\n");
    let verify_roles = |check: &dyn Fn(&str) -> String| {
        let legacy = ROLES
            .iter()
            .map(|(role, _)| check(role))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{}\nif docker inspect '{PREFIX}-ollama' >/dev/null 2>&1; then\n{}\nelse\n{legacy}\nfi",
            check("hub"),
            check("ollama")
        )
    };
    let managed_checks =
        verify_roles(&|name| format!("{} && running '{PREFIX}-{name}'", owned(name, owner)));
    let shared_checks = verify_roles(&|name| {
        format!("verify_group '{PREFIX}-{name}' \"$deployed_owner\" '{profile}'")
    });
    let managed = if placement == Some(Placement::Existing) {
        String::new()
    } else {
        format!(
            "if [ \"$deployed_owner\" = '{owner}' ]; then\n{managed_checks}\necho managed\n{managed_endpoints}\nexit 0\nfi\n"
        )
    };
    let shared = if placement == Some(Placement::Managed) {
        "echo ownership_conflict; exit 1".to_owned()
    } else {
        format!("{shared_checks}\necho existing\n{managed_endpoints}")
    };
    let bundle = format!(
        r#"
if docker inspect '{PREFIX}-hub' >/dev/null 2>&1; then
  deployed_owner=$(owner_of '{PREFIX}-hub')
  case "$deployed_owner" in ''|*[!0-9a-f]*) echo ownership_conflict; exit 1 ;; esac
  [ "${{#deployed_owner}}" -eq 32 ] || {{ echo ownership_conflict; exit 1; }}
  {managed}
  {shared}
fi
"#
    );
    format!(
        r#"set -eu
set --
owner_of() {{
  docker inspect --format '{{{{index .Config.Labels "{LABEL}"}}}}' "$1"
}}
verify_owner() {{
  if [ "$(owner_of "$1")" != "$2" ]; then echo ownership_conflict; exit 1; fi
}}
verify_group() {{
  verify_owner "$1" "$2"
  profile=$(docker inspect --format '{{{{index .Config.Labels "{LABEL}.profile"}}}}' "$1")
  if [ "$profile" != "$3" ]; then echo ownership_conflict; exit 1; fi
  running "$1"
}}
running() {{
  if [ "$(docker inspect --format '{{{{.State.Running}}}}' "$1")" != true ]; then echo stopped; exit 1; fi
}}
emit_ip() {{
  id=$(docker ps -q --filter "label=com.docker.compose.project=$4" --filter "label=com.docker.compose.service=$2")
  [ -n "$id" ]
  ports=$(docker port "$id" "$3/tcp")
  port=$(printf '%s\n' "$ports" | awk -F: '$1=="0.0.0.0" || $1=="127.0.0.1" {{print $2}}' | sort -u)
  case "$port" in ''|*[!0-9]*) exit 1 ;; esac
  printf '%s 127.0.0.1 %s\n' "$1" "$port"
}}
{existing}{bundle}"#
    )
}

fn parse_destinations(output: &str) -> Option<(Placement, Destinations)> {
    let mut lines = output.lines();
    let mode = match lines.next()? {
        "managed" => Placement::Managed,
        "existing" => Placement::Existing,
        _ => return None,
    };
    let mut endpoints = HashMap::new();
    for line in lines {
        let [role, ip, port] = line.split_whitespace().collect::<Vec<_>>()[..] else {
            return None;
        };
        if ip != "127.0.0.1" || !MANAGEMENT_ROLES.contains(&role) {
            return None;
        }
        if endpoints
            .insert(
                role.to_owned(),
                SocketAddrV4::new(ip.parse().ok()?, port.parse().ok()?),
            )
            .is_some()
        {
            return None;
        }
    }
    (endpoints.len() == MANAGEMENT_ROLES.len()).then_some((mode, endpoints))
}

async fn inspect(
    app: &Manager,
    target: &SshTarget,
    command: &Command,
) -> std::result::Result<Option<(Placement, Destinations)>, ModelinferError> {
    // SSH sends the script on stdin to avoid parsing it in the login shell.
    let script = inspect_script(&command.bundle.profile, &command.bundle.owner, command.placement);
    let out = app
        .ssh
        .run_with_docker_input(
            target,
            "/bin/sh -s",
            std::io::Cursor::new(script.into_bytes()),
            Duration::from_secs(15),
        )
        .await?;
    if out.success() {
        if out.stdout.trim().is_empty() {
            return Ok(None);
        }
        return parse_destinations(&out.stdout)
            .map(Some)
            .ok_or_else(|| failed("ollama_node_incomplete"));
    }
    Err(failed(match out.stdout.lines().last() {
        Some("ownership_conflict") => "ollama_node_owned",
        Some("multiple_existing") => "ollama_node_ambiguous",
        Some("stopped") => "ollama_node_stopped",
        _ => "ollama_node_incomplete",
    }))
}

pub(super) enum LocalExport {
    Volume(String),
    Bind(String),
}

const MODEL_HUB_WEIGHT_DIRS: [&str; 2] = ["export", "ollama/models"];

impl LocalExport {
    pub(super) fn mount_args(&self) -> String {
        MODEL_HUB_WEIGHT_DIRS.iter().map(|dir| {
            let mount = match self {
                Self::Volume(name) => format!("type=volume,src={name},target=/modelhub-shared/{dir},volume-subpath={dir},volume-nocopy,readonly"),
                Self::Bind(path) => format!("type=bind,src={path}/{dir},target=/modelhub-shared/{dir},bind-recursive=disabled,readonly"),
            };
            format!("--mount '{mount}' ")
        }).collect()
    }

    pub(super) fn mount_identity(&self) -> (&'static str, Vec<String>) {
        match self {
            Self::Volume(name) => (".Name", MODEL_HUB_WEIGHT_DIRS.iter().map(|dir| {
                format!("volume {name} /modelhub-shared/{dir} false")
            }).collect()),
            Self::Bind(path) => (".Source", MODEL_HUB_WEIGHT_DIRS.iter().map(|dir| {
                format!("bind {path}/{dir} /modelhub-shared/{dir} false")
            }).collect()),
        }
    }
}

pub(super) async fn local_export(app: &Manager, target: &SshTarget, profile: &str) -> Option<LocalExport> {
    probe_local_export(app, target, profile).await.ok().flatten()
}

pub(super) async fn probe_local_export(
    app: &Manager, target: &SshTarget, profile: &str,
) -> std::result::Result<Option<LocalExport>, ModelinferError> {
    Ok(probe_local_hub(app, target, profile).await?.map(|(export, _)| export))
}

pub(super) async fn probe_local_hub(
    app: &Manager, target: &SshTarget, profile: &str,
) -> std::result::Result<Option<(LocalExport, String)>, ModelinferError> {
    let Some(suffix) = wire::service_suffix(profile) else {
        return Err(failed("target_model_hub_profile_mismatch"));
    };
    let script = format!(r#"set -eu
docker ps -q >/dev/null 2>&1 || exit 2
if docker inspect '{PREFIX}-hub' >/dev/null 2>&1; then
    owner=$(docker inspect -f '{{{{index .Config.Labels "{LABEL}"}}}}' '{PREFIX}-hub')
    [ "$(docker inspect -f '{{{{index .Config.Labels "{LABEL}.profile"}}}}' '{PREFIX}-hub')" = '{profile}' ] || exit 4
    [ "$(docker inspect -f '{{{{.State.Running}}}}' '{PREFIX}-hub')" = 'true' ] || exit 3
    case "$owner" in ''|*[!0-9a-f]*) exit 3 ;; esac
    [ "${{#owner}}" = 32 ] || exit 3
    volume="{PREFIX}-$owner-data"
    [ "$(docker volume inspect -f '{{{{index .Labels "{LABEL}"}}}}' "$volume")" = "$owner" ] || exit 3
    docker inspect -f '{{{{range .Mounts}}}}{{{{println .Type .Name .Destination .RW}}}}{{{{end}}}}' '{PREFIX}-hub' | grep -Fx "volume $volume /data true" >/dev/null || exit 3
    docker exec '{PREFIX}-hub' test -d /data/export || exit 3
    docker exec '{PREFIX}-hub' test -d /data/ollama/models || exit 3
    printf 'volume %s %s\n' "$owner" '{PREFIX}-hub'
    exit 0
fi

for search in -q -aq; do
for service in node-backend-{suffix} controller-{suffix}; do
    set --
    for c in $(docker ps "$search" --filter "label=com.docker.compose.service=$service"); do
        project=$(docker inspect -f '{{{{index .Config.Labels "com.docker.compose.project"}}}}' "$c")
        case "$project" in vos-app-com-ictrek-v-scheduler-*) ;; *) continue ;; esac
        docker inspect -f '{{{{range .Config.Env}}}}{{{{println .}}}}{{{{end}}}}' "$c" | grep -Fxq 'MODEL_HUB_PROFILE={profile}' || continue
        set -- "$@" "$c"
    done
    [ "$#" -le 1 ] || exit 3
    [ "$#" -eq 1 ] || continue
    [ "$(docker inspect -f '{{{{.State.Running}}}}' "$1")" = true ] || exit 3
    source=$(docker inspect -f '{{{{range .Mounts}}}}{{{{if and (eq .Type "bind") (eq .Destination "/data") .RW}}}}{{{{println .Source}}}}{{{{end}}}}{{{{end}}}}' "$1")
    case "$source" in /*) ;; *) exit 3 ;; esac
    root=$(realpath -e "$source") || exit 3
    [ "$root" != / ] || exit 3
    docker exec "$1" /bin/sh -ec '
        for path in /data/export /data/ollama/models; do
            [ "$(realpath -e "$path")" = "$path" ] && [ -d "$path" ] || exit 1
            fs=$(stat -f -c %T "$path")
            case "$fs" in ""|nfs|nfs4) exit 1 ;; esac
        done
    ' || exit 3
    printf 'bind %s %s\n' "$root" "$1"
    exit 0
done
done
services=$(docker ps -a --format '{{{{.Label "com.docker.compose.project"}}}} {{{{.Label "com.docker.compose.service"}}}}') || exit 2
if printf '%s\n' "$services" | grep -Eq '^vos-app-com-ictrek-v-scheduler-[^ ]+ (node-backend|controller)-'; then
    exit 4
fi
exit 1
"#);
    let out = app.ssh.run_with_docker_input(
        target, "/bin/sh -s", std::io::Cursor::new(script.into_bytes()), Duration::from_secs(10)
    ).await?;
    match out.exit_code {
        0 => {}
        1 => return Ok(None),
        3 => return Err(failed("target_model_hub_unavailable")),
        4 => return Err(failed("target_model_hub_profile_mismatch")),
        _ => return Err(failed("target_model_hub_check_failed")),
    }
    let mut fields = out.stdout.split_whitespace();
    let (Some(kind), Some(source), Some(container), None) =
        (fields.next(), fields.next(), fields.next(), fields.next()) else {
        return Err(failed("target_model_hub_check_failed"));
    };
    let export = match kind {
        "volume" if wire::owner_valid(source) && container == format!("{PREFIX}-hub") =>
            LocalExport::Volume(format!("{PREFIX}-{source}-data")),
        "bind" if source.starts_with('/')
            && source.bytes().all(|ch| ch.is_ascii_alphanumeric() || b"/-._".contains(&ch))
            && source != "/" && matches!(container.len(), 12 | 64)
            && container.bytes().all(|ch| ch.is_ascii_hexdigit()) => LocalExport::Bind(source.to_owned()),
        _ => return Err(failed("target_model_hub_check_failed")),
    };
    Ok(Some((export, container.to_owned())))
}

fn deploy_script(bundle: &Bundle, mount: Option<String>) -> String {
    let owner = &bundle.owner;
    let volume = format!("{PREFIX}-{owner}-data");
    let network = format!("{PREFIX}-{owner}-net");
    let gpu = if wire::nvidia(&bundle.profile) {
        "--runtime=nvidia"
    } else {
        ""
    };
    let share = mount
        .map(|p| format!("--mount 'type=bind,src={p},dst=/modelhub-shared,readonly'"))
        .unwrap_or_default();
    let mut script = format!(
        r#"set -eu
for c in {PREFIX}-hub {PREFIX}-ollama {PREFIX}-qa {PREFIX}-embedding {PREFIX}-rerank; do
  if docker inspect "$c" >/dev/null 2>&1; then
    [ "$(docker inspect -f '{{{{index .Config.Labels "{LABEL}"}}}}' "$c")" = '{owner}' ]
  fi
done
docker network inspect '{network}' >/dev/null 2>&1 || docker network create --label '{LABEL}={owner}' '{network}' >/dev/null
docker volume create --label '{LABEL}={owner}' '{volume}' >/dev/null
ensure() {{
  name=$1; shift
  if docker inspect "$name" >/dev/null 2>&1; then
    [ "$(docker inspect -f '{{{{index .Config.Labels "{LABEL}"}}}}' "$name")" = '{owner}' ]
    docker start "$name" >/dev/null
  else
    docker run -d --pull=never --name "$name" --network '{network}' --label '{LABEL}={owner}' --label '{LABEL}.profile={profile}' --restart unless-stopped \
      --security-opt no-new-privileges --mount 'type=volume,src={volume},dst=/data' "$@" >/dev/null
  fi
}}
"#,
        profile = bundle.profile
    );
    script.push_str(&format!(
        "if {} ; then\n",
        ROLES
            .iter()
            .map(|(role, _)| format!("docker inspect '{PREFIX}-{role}' >/dev/null 2>&1"))
            .collect::<Vec<_>>()
            .join(" || ")
    ));
    for (role, port) in ROLES {
        script.push_str(&format!(
            "ensure '{PREFIX}-{role}' --network-alias 'v-scheduler-ollama-{role}' -p '127.0.0.1:{port}:11434' {gpu} {share} -e OLLAMA_HOST=0.0.0.0:11434 -e OLLAMA_MODELS=/data/ollama/models -e OLLAMA_PRELOAD_ENABLED=false --entrypoint /usr/bin/ollama '{}' serve\n",
            bundle.images.ollama));
    }
    let ports = ROLES
        .iter()
        .enumerate()
        .map(|(index, (_, port))| format!("-p '127.0.0.1:{port}:{}'", 11434 + index))
        .collect::<Vec<_>>()
        .join(" ");
    let launcher = r#"pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait || true; }
terminate() { exit 0; }
trap terminate TERM INT
trap cleanup EXIT
run() {
  home="/data/ollama/runtime/$1"
  mkdir -p "$home" || exit 1
  HOME="$home" OLLAMA_HOST="0.0.0.0:$1" OLLAMA_COMPAT_LISTEN="0.0.0.0:$2" OLLAMA_NUM_PARALLEL="$3" OLLAMA_CONTEXT_LENGTH="$4" /usr/bin/ollama serve &
  pids+=("$!")
}
run 11434 11535 8 24576
run 11435 11536 4 8192
run 11436 11537 2 8192
wait -n
exit 1"#;
    script.push_str(&format!(
        "else\nensure '{PREFIX}-ollama' --init --network-alias v-scheduler-ollama {ports} {gpu} {share} -e OLLAMA_MODELS=/data/ollama/models -e OLLAMA_PRELOAD_ENABLED=false --entrypoint /bin/bash '{}' -ec '{launcher}'\nfi\n",
        bundle.images.ollama
    ));
    script.push_str(&format!(r#"runtime_env=''
if docker inspect '{PREFIX}-ollama' >/dev/null 2>&1; then
  runtime_env='-e SCHEDULER_OLLAMA_MERGED=true -e OLLAMA_QA_API_URL=http://v-scheduler-ollama:11434 -e OLLAMA_EMBEDDING_API_URL=http://v-scheduler-ollama:11435 -e OLLAMA_RERANK_API_URL=http://v-scheduler-ollama:11436 -e OLLAMA_QA_GATEWAY_URL=http://v-scheduler-ollama:11535 -e OLLAMA_EMBEDDING_GATEWAY_URL=http://v-scheduler-ollama:11536 -e OLLAMA_RERANK_GATEWAY_URL=http://v-scheduler-ollama:11537'
fi
"#));
    let mirror = bundle
        .hf_mirror
        .as_ref()
        .map(|endpoint| format!("-e HF_MIRROR_ENABLED=true -e 'HF_ENDPOINT={endpoint}'"))
        .unwrap_or_default();
    script.push_str(&format!(
        "ensure '{PREFIX}-hub' -p '127.0.0.1:{HUB_PORT}:6005' {share} {mirror} $runtime_env -e MODELS_BASE_DIR=/data -e 'MODEL_HUB_PROFILE={}' -e 'V_SCHEDULER_IMAGE={}' -e 'OLLAMA_SERVER_IMAGE={}' -e SCHEDULER_REMOTE_OLLAMA_WORKER=true '{}' model-hub --listen 0.0.0.0:6005\n",
        bundle.profile, bundle.images.scheduler, bundle.images.ollama, bundle.images.scheduler));
    script
}

fn remove_script(bundle: &Bundle, purge: bool) -> String {
    let owner = &bundle.owner;
    let volume = format!("{PREFIX}-{owner}-data");
    let network = format!("{PREFIX}-{owner}-net");
    let dir = model_hub_mount_dir(owner);
    let destroy_volume = if purge {
        format!(
            r#"if docker volume inspect '{volume}' >/dev/null 2>&1; then
  [ "$(docker volume inspect -f '{{{{index .Labels "{LABEL}"}}}}' '{volume}')" = '{owner}' ]
  docker volume rm '{volume}' >/dev/null
fi"#
        )
    } else {
        String::new()
    };
    format!(
        r#"set -eu
for c in {PREFIX}-hub {PREFIX}-ollama {PREFIX}-qa {PREFIX}-embedding {PREFIX}-rerank; do
  if docker inspect "$c" >/dev/null 2>&1; then
    [ "$(docker inspect -f '{{{{index .Config.Labels "{LABEL}"}}}}' "$c")" = '{owner}' ]
    docker update --restart=no "$c" >/dev/null
    docker stop "$c" >/dev/null
    docker rm "$c" >/dev/null
  fi
done
if docker network inspect '{network}' >/dev/null 2>&1; then
  [ "$(docker network inspect -f '{{{{index .Labels "{LABEL}"}}}}' '{network}')" = '{owner}' ]
  docker network rm '{network}' >/dev/null
fi
if mountpoint -q '{dir}'; then umount '{dir}' || sudo -n umount '{dir}'; fi
rmdir '{dir}' 2>/dev/null || true
{destroy_volume}
"#
    )
}

fn verify_nfs_script(owner: &str) -> String {
    let dir = model_hub_mount_dir(owner);
    format!(
        "set -eu\n\
         findmnt -rn -M '{dir}' -o FSTYPE | grep -Eq '^nfs4?$'\n\
         containers=$(docker ps -q --filter 'label={LABEL}={owner}')\n\
         test -n \"$containers\"\n\
         for container in $containers; do\n\
           docker inspect --format '{{{{range .Mounts}}}}{{{{println .Type .Source .Destination .RW}}}}{{{{end}}}}' \"$container\" | grep -Fxq 'bind {dir} /modelhub-shared false'\n\
         done\n"
    )
}

pub(super) struct DeploymentProgress {
    phase: &'static str,
    images_ready: usize,
    delivery: Option<image_delivery::DeliveryProgress>,
}

struct ProgressEntry<'a> {
    manager: &'a Manager,
    id: &'a str,
}

impl ProgressEntry<'_> {
    fn update(&self, phase: &'static str, images_ready: usize, delivery: Option<image_delivery::DeliveryProgress>) {
        self.manager.ollama_progress.lock().unwrap().insert(
            self.id.to_owned(), DeploymentProgress { phase, images_ready, delivery },
        );
    }
}

impl Drop for ProgressEntry<'_> {
    fn drop(&mut self) {
        self.manager.ollama_progress.lock().unwrap().remove(self.id);
    }
}

pub(super) async fn progress(State(app): App) -> Json<Value> {
    use image_delivery::DeliveryProgress::*;
    use std::sync::atomic::Ordering;
    let progress = app.ollama_progress.lock().unwrap().iter().map(|(id, row)| {
        let (step, bytes, total) = match &row.delivery {
            Some(Pulling) => (Some("pulling"), None, None),
            Some(Staging(path)) => (Some("staging"), std::fs::metadata(path).ok().map(|meta| meta.len()), None),
            Some(Sending { bytes, total }) => {
                let bytes = bytes.load(Ordering::Relaxed);
                (Some(if bytes >= *total { "importing" } else { "sending" }), Some(bytes), Some(*total))
            }
            None => (None, None, None),
        };
        (id.clone(), json!({
            "phase":row.phase, "images_ready":row.images_ready, "images_total":2,
            "image_step":step, "bytes_processed":bytes, "bytes_total":total,
        }))
    }).collect::<serde_json::Map<String, Value>>();
    Json(Value::Object(progress))
}

pub async fn lifecycle(
    State(app): App,
    Path(id): Path<String>,
    Json(command): Json<Command>,
) -> Result<Runtime> {
    let node = nodes::get_node(&app.db, &id).await?;
    let view = NodeView::from(node.clone());
    if view.profile.as_deref() != Some(&command.bundle.profile)
        || !wire::PROFILES.contains(&command.bundle.profile.as_str())
        || !wire::owner_valid(&command.bundle.owner)
        || !valid_image(&command.bundle.images.scheduler)
        || !valid_image(&command.bundle.images.ollama)
        || command
            .bundle
            .hf_mirror
            .as_deref()
            .is_some_and(|value| !valid_mirror(value))
    {
        return Err(failed("ollama_node_profile_mismatch"));
    }
    let target = nodes::ssh_target_of(&node);
    if matches!(&target.auth, modelinfer::ssh::SshAuth::Local) {
        return Err(failed("ollama_node_target_is_local"));
    }
    if matches!(command.action, Action::Deploy) {
        check_deploy_target(&app, &target, &view).await?;
    }
    // Serialize lifecycle operations on a target only. A large image transfer
    // must not block the other targets or their health checks.
    let lifecycle = {
        let mut locks = app.ollama_lifecycle.lock().await;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(&id).and_then(std::sync::Weak::upgrade) {
            lock
        } else {
            let lock = Arc::new(tokio::sync::Mutex::new(()));
            locks.insert(id.clone(), Arc::downgrade(&lock));
            lock
        }
    };
    let _serial = lifecycle.lock().await;
    let progress = matches!(command.action, Action::Deploy)
        .then(|| ProgressEntry { manager: &app, id: &id });
    if let Some(progress) = &progress {
        progress.update("checking", 0, None);
    }
    let key = (id.clone(), command.bundle.owner.clone());
    if matches!(command.action, Action::Remove) {
        app.ollama_destinations.lock().await.remove(&key);
        let placement = command.placement.unwrap_or(Placement::Managed);
        if placement == Placement::Managed {
            let out = app
                .ssh
                .run_with_docker_input(
                    &target,
                    "/bin/sh -s",
                    std::io::Cursor::new(
                        remove_script(&command.bundle, command.delete_weights).into_bytes(),
                    ),
                    Duration::from_secs(85),
                )
                .await?;
            if !out.success() {
                return Err(failed("ollama_node_remove_failed"));
            }
        }
        return Ok(Json(Runtime {
            placement,
            running: false,
            nfs: false,
        }));
    }
    let observed = inspect(&app, &target, &command).await;
    if let Ok(Some((placement, endpoints))) = observed {
        app.ollama_destinations.lock().await.insert(key, endpoints);
        let nfs = placement == Placement::Managed
            && node.app_model_hub_nfs && !node.app_model_hub_local
            && app
                .ssh
                .run_with_docker_input(
                    &target,
                    "/bin/sh -s",
                    std::io::Cursor::new(verify_nfs_script(&command.bundle.owner).into_bytes()),
                    Duration::from_secs(5),
                )
                .await
                .is_ok_and(|out| out.success());
        return Ok(Json(Runtime {
            placement,
            running: true,
            nfs,
        }));
    }
    if matches!(command.action, Action::Inspect) {
        app.ollama_destinations.lock().await.remove(&key);
        return Ok(Json(Runtime {
            placement: command.placement.unwrap_or(Placement::Managed),
            running: false,
            nfs: false,
        }));
    }
    if let Err(error) = observed {
        if error.msg != "ollama_node_stopped" && error.msg != "ollama_node_incomplete" {
            return Err(error);
        }
    }
    if command.placement == Some(Placement::Existing) {
        return Err(failed("ollama_node_existing_unavailable"));
    }
    for (index, (phase, image)) in [
        ("scheduler_image", &command.bundle.images.scheduler),
        ("ollama_image", &command.bundle.images.ollama),
    ].into_iter().enumerate() {
        if let Some(progress) = &progress {
            progress.update("waiting_image", index, None);
        }
        let _slot = app.image_slots.acquire().await.map_err(|_| failed("backend_image_pull_failed"))?;
        if let Some(progress) = &progress {
            progress.update(phase, index, None);
        }
        let repository = application_backend::image_repository(image)
            .ok_or_else(|| failed("invalid_backend_image"))?;
        image_delivery::prepare(&app.ssh, &target, image, repository, &node.arch, |delivery| {
            if let Some(progress) = &progress {
                progress.update(phase, index, Some(delivery));
            }
        }).await?;
    }
    if let Some(progress) = &progress { progress.update("starting", 2, None); }
    let mount = if node.app_model_hub_nfs && !node.app_model_hub_local {
        mount_model_hub(&target, &command.bundle.owner).await
    } else {
        None
    };
    let out = app
        .ssh
        .run_with_docker_input(
            &target,
            "/bin/sh -s",
            std::io::Cursor::new(deploy_script(&command.bundle, mount.clone()).into_bytes()),
            Duration::from_secs(90),
        )
        .await?;
    if !out.success() {
        return Err(failed(
            if out.stderr.contains("port is already allocated") {
                "ollama_node_port_busy"
            } else {
                "ollama_node_start_failed"
            },
        ));
    }
    if let Some(progress) = &progress { progress.update("verifying", 2, None); }
    let (placement, endpoints) = inspect(&app, &target, &command)
        .await?
        .ok_or_else(|| failed("ollama_node_incomplete"))?;
    app.ollama_destinations.lock().await.insert(key, endpoints);
    Ok(Json(Runtime {
        placement,
        running: true,
        nfs: mount.is_some(),
    }))
}

fn allowed(role: &str, method: &Method, path: &str) -> bool {
    if role == "hub" {
        if let Some(tail) = path.strip_prefix("api/v1/node-weights/") {
            return match method.as_str() {
                "POST" => {
                    matches!(tail, "shared" | "transfers")
                        || tail
                            .strip_prefix("transfers/")
                            .and_then(|s| s.strip_suffix("/complete"))
                            .is_some_and(|id| {
                                id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                }
                "PUT" => tail
                    .strip_prefix("transfers/")
                    .and_then(|s| s.split_once('/'))
                    .is_some_and(|(id, index)| {
                        id.len() == 64
                            && id.bytes().all(|b| b.is_ascii_hexdigit())
                            && index.parse::<usize>().is_ok()
                    }),
                _ => false,
            };
        }
        return match method.as_str() {
            "GET" => {
                matches!(
                    path,
                    "health"
                        | "api/v1/models"
                        | "api/v1/models/files"
                        | "api/v1/tasks"
                        | "api/v1/ollama/runtime"
                        | "api/v1/inference-services"
                ) || path.strip_prefix("api/v1/tasks/detail/").is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            }
            "POST" => {
                matches!(
                    path,
                    "api/v1/models/pull"
                        | "api/v1/models/update"
                        | "api/v1/models/check-update"
                        | "api/v1/models/sync"
                        | "api/v1/ollama/runtime/start"
                        | "api/v1/ollama/runtime/stop"
                ) || path.strip_prefix("api/v1/tasks/")
                    .and_then(|tail| tail.strip_suffix("/retry"))
                    .is_some_and(|id| (1..=96).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
                || path
                    .strip_prefix("api/v1/inference-services/v-scheduler-ollama-")
                    .is_some_and(|tail| {
                        ROLES.iter().any(|(role, _)| {
                            tail.strip_prefix(role)
                                .is_some_and(|s| matches!(s, "/models/start" | "/models/stop"))
                        })
                    })
            }
            "DELETE" => path == "api/v1/models",
            _ => false,
        };
    }
    match (role, method.as_str(), path) {
        (_, "GET", "api/tags" | "api/ps" | "v1/models") => true,
        (
            "qa",
            "POST",
            "api/show" | "v1/chat/completions" | "v1/completions" | "api/chat" | "api/generate" | "buffered-ocr",
        ) => true,
        ("embedding", "POST", "api/show" | "v1/embeddings" | "api/embed") => true,
        ("rerank", "POST", "api/show" | "v1/rerank" | "api/rerank") => true,
        _ => false,
    }
}

const HUB_REPLY_LIMIT: usize = 8 << 20;

// Only these allowlisted calls can synchronously read an entire shared model.
fn waits_for_weights(path: &str) -> bool {
    matches!(path, "api/chat" | "api/v1/node-weights/shared" | "api/v1/ollama/runtime/start")
        || path.ends_with("/models/start")
}

// The destination comes from the node inspection allowlist. OpenSSH forwarding
// may be disabled independently of the existing SSH command channel.
fn hub_request_command(
    destination: SocketAddrV4,
    parts: &axum::http::request::Parts,
    path: &str,
    has_body: bool,
) -> Option<String> {
    use modelinfer::deploy::script::sh_quote;
    let mut url = format!("http://{destination}/{path}");
    if let Some(query) = parts.uri.query() {
        url.push('?');
        url.push_str(query);
    }
    let data = if has_body {
        let kind = parts.headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
        if !matches!(kind, "application/json" | "application/octet-stream") {
            return None;
        }
        format!("--header 'Content-Type: {kind}' --data-binary @- ")
    } else {
        String::new()
    };
    let limit = if waits_for_weights(path) { 0 } else { 600 };
    Some(format!(
        "curl --silent --globoff --noproxy '*' --connect-timeout 12 --max-time {limit} --max-filesize {HUB_REPLY_LIMIT} \
         --request {} {data}--write-out '\\n%{{http_code}}' {}",
        parts.method, sh_quote(&url)
    ))
}

pub async fn proxy(
    State(app): App,
    Path((id, owner, role, path)): Path<(String, String, String, String)>,
    request: HttpRequest,
) -> Response {
    use std::sync::OnceLock;
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let unavailable =
        || (StatusCode::SERVICE_UNAVAILABLE, "OLLAMA_NODE_UNAVAILABLE").into_response();
    if !wire::owner_valid(&owner) || !allowed(&role, request.method(), &path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(destination) = app
        .ollama_destinations
        .lock()
        .await
        .get(&(id.clone(), owner))
        .and_then(|rows| rows.get(&role))
        .copied()
    else {
        return unavailable();
    };
    let Ok(node) = nodes::get_node(&app.db, &id).await else {
        return unavailable();
    };
    let Ok(guard) = app.ollama_connections.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, 32 << 20).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    if role == "hub" || path == "buffered-ocr" {
        let resource = if path == "buffered-ocr" { "api/chat" } else { &path };
        let Some(command) = hub_request_command(destination, &parts, resource, !body.is_empty()) else {
            return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
        };
        let Ok(output) = app.ssh.run_with_input(
            &nodes::ssh_target_of(&node), &command, body.to_vec(),
            if waits_for_weights(resource) { Duration::MAX } else { Duration::from_secs(605) },
        ).await else { return unavailable(); };
        let Some((payload, status)) = output.stdout.rsplit_once('\n') else {
            return unavailable();
        };
        let Some(status) = status.parse::<u16>().ok()
            .filter(|status| (200..=599).contains(status))
            .and_then(|status| StatusCode::from_u16(status).ok()) else {
            return unavailable();
        };
        if !output.success() || payload.len() > HUB_REPLY_LIMIT {
            return unavailable();
        }
        return (status, [(header::CONTENT_TYPE, "application/json")], payload.to_owned()).into_response();
    }
    let tunnel_unavailable = || (StatusCode::SERVICE_UNAVAILABLE, "OLLAMA_NODE_INFERENCE_TUNNEL_UNAVAILABLE").into_response();
    let Ok(local) = app
        .ssh
        .tcp_relay(nodes::ssh_target_of(&node), destination)
        .await
    else {
        return tunnel_unavailable();
    };
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(12))
            .pool_max_idle_per_host(0)
            .build()
            .unwrap()
    });
    let mut url = format!("http://{local}/{path}");
    if let Some(query) = parts.uri.query() {
        url.push('?');
        url.push_str(query);
    }
    let upstream = client.request(parts.method.clone(), url);
    let upstream = if parts.method == axum::http::Method::GET || path == "api/show" {
        upstream.timeout(Duration::from_secs(600))
    } else {
        upstream
    };
    let mut upstream = upstream
        .header(header::CONNECTION, "close")
        .body(body);
    if let Some(value) = parts.headers.get(header::CONTENT_TYPE) {
        upstream = upstream.header(header::CONTENT_TYPE, value);
    }
    let Ok(response) = upstream.send().await else {
        return tunnel_unavailable();
    };
    let status = response.status();
    let content = response.headers().get(header::CONTENT_TYPE).cloned();
    let stream =
        futures_util::stream::try_unfold((response, guard), |(mut response, guard)| async move {
            Ok::<_, reqwest::Error>(
                response
                    .chunk()
                    .await?
                    .map(|chunk| (chunk, (response, guard))),
            )
        });
    let mut reply = (status, Body::from_stream(stream)).into_response();
    if let Some(content) = content {
        reply.headers_mut().insert(header::CONTENT_TYPE, content);
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_weight_operations_skip_the_curl_deadline() {
        for path in ["api/v1/inference-services/v-scheduler-ollama-qa/models/start",
                     "api/chat", "api/v1/node-weights/shared", "api/v1/models",
                     "api/v1/inference-services/v-scheduler-ollama-qa/models/stop"] {
            let (parts, _) = axum::http::Request::post("/").body(()).unwrap().into_parts();
            let cmd = hub_request_command("127.0.0.1:6005".parse().unwrap(), &parts, path, false).unwrap();
            assert!(cmd.contains("--connect-timeout 12"));
            assert_eq!(cmd.contains("--max-time 0 "), !path.ends_with("/stop") && !path.ends_with("/models"));
        }
    }

    #[test]
    fn thor_images_are_not_selected_for_an_orin_node() {
        assert!(incompatible_device_profile(Some("jetson-thor"), Some("jetson-orin")));
        assert!(!incompatible_device_profile(Some("jetson-orin"), Some("jetson-orin")));
        assert!(!incompatible_device_profile(Some("arm-cpu"), Some("jetson-orin")));
        assert!(!incompatible_device_profile(Some("jetson-thor"), Some("dgx-spark")));
    }

    #[test]
    fn hub_exec_keeps_the_destination_and_content_type_fixed() {
        let destination = "127.0.0.1:36005".parse().unwrap();
        let (parts, _) = axum::http::Request::builder()
            .method(Method::GET)
            .uri("/api/v1/models?status=all")
            .body(Body::empty()).unwrap().into_parts();
        let command = hub_request_command(destination, &parts, "api/v1/models", false).unwrap();
        assert!(command.contains("--request GET"));
        assert!(command.contains("'http://127.0.0.1:36005/api/v1/models?status=all'"));
        assert!(!command.contains("--data-binary"));
        let (mut parts, _) = axum::http::Request::builder()
            .method(Method::PUT)
            .uri("/api/v1/node-weights/transfers/file/0?offset=18")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::empty()).unwrap().into_parts();
        let command = hub_request_command(destination, &parts, "api/v1/node-weights/transfers/file/0", true).unwrap();
        assert!(command.contains("--data-binary @-"));
        assert!(command.contains("?offset=18'"));
        parts.headers.insert(header::CONTENT_TYPE, "text/html".parse().unwrap());
        assert!(hub_request_command(destination, &parts, "api/v1/models", true).is_none());
    }

    #[test]
    fn local_weights_keep_all_three_model_sources_in_read_only_subdirectories() {
        let volume = LocalExport::Volume("verified-volume".into());
        assert!(volume.mount_args().contains("volume-subpath=export,volume-nocopy,readonly"));
        assert!(volume.mount_args().contains("volume-subpath=ollama/models,volume-nocopy,readonly"));
        let (field, binds) = LocalExport::Bind("/srv/modelhub".into()).mount_identity();
        assert_eq!(field, ".Source");
        assert_eq!(binds, [
            "bind /srv/modelhub/export /modelhub-shared/export false",
            "bind /srv/modelhub/ollama/models /modelhub-shared/ollama/models false",
        ]);
    }

    #[test]
    fn independent_deployment_probes_only_the_managed_bundle() {
        let owner = "a".repeat(32);
        let managed = inspect_script("amd-cpu", &owner, Some(Placement::Managed));
        assert!(!managed.contains("vos-app-com-ictrek-v-scheduler-"));
        assert!(managed.contains(PREFIX));
        assert!(managed.contains("ownership_conflict"));
        assert!(managed.contains("hub 127.0.0.1 43005"));
        let existing = inspect_script("amd-cpu", &owner, Some(Placement::Existing));
        assert!(existing.contains("vos-app-com-ictrek-v-scheduler-"));
    }

    #[test]
    fn remote_bundle_uses_loopback_and_starts_only_servers() {
        let bundle = Bundle {
            owner: "1".repeat(32),
            profile: "amd-cpu".into(),
            images: wire::Images {
                scheduler: "registry.example.test/scheduler:1".into(),
                ollama: "registry.example.test/ollama:1".into(),
            },
            hf_mirror: Some("https://hf-mirror.com".into()),
        };
        let script = deploy_script(&bundle, None);
        for (_, port) in ROLES {
            assert!(script.contains(&format!("127.0.0.1:{port}:11434")));
        }
        assert!(script.contains("127.0.0.1:43005:6005"));
        assert!(
            script.contains("-e HF_MIRROR_ENABLED=true -e 'HF_ENDPOINT=https://hf-mirror.com'")
        );
        assert!(!valid_mirror("https://user:secret@example.com"));
        assert!(!valid_mirror("https://example.com/'"));
        let mounted = deploy_script(&bundle, Some("/srv/validation/modelhub".into()));
        assert_eq!(mounted.matches("dst=/modelhub-shared,readonly").count(), 5);
        assert_eq!(script.matches("OLLAMA_PRELOAD_ENABLED=false").count(), 4);
        assert!(script.contains("--entrypoint /bin/bash"));
        assert!(script.contains("OLLAMA_EMBEDDING_GATEWAY_URL=http://v-scheduler-ollama:11536"));
        let launcher = script
            .split_once("--entrypoint /bin/bash 'registry.example.test/ollama:1' -ec '")
            .unwrap().1.split_once("'\nfi\n").unwrap().0;
        // The entire deployment script is already quoted once by the SSH executor.
        assert!(!launcher.contains(char::from(39)));
        assert!(launcher.contains("trap terminate TERM INT"));
        assert!(script.contains("127.0.0.1:43134:11435"));
        assert!(script.contains("127.0.0.1:43234:11436"));
        assert!(!script.contains("--runtime=nvidia"));
        let state = inspect_script("amd-cpu", &bundle.owner, Some(Placement::Existing));
        assert!(state.contains("controller-amd-without-cuda"));
        assert!(state.contains("ollama-rerank-amd-without-cuda"));
        assert!(!state.contains("docker rm"));
    }

    #[test]
    fn route_filters_native_control_by_role_and_blocks_arbitrary_files() {
        assert!(allowed("qa", &Method::POST, "v1/chat/completions"));
        assert!(allowed("embedding", &Method::POST, "v1/embeddings"));
        assert!(!allowed("embedding", &Method::POST, "v1/chat/completions"));
        assert!(!allowed("qa", &Method::POST, "api/pull"));
        assert!(!allowed("hub", &Method::POST, "api/v1/import-archive"));
        assert!(allowed("hub", &Method::POST, "api/v1/tasks/task-example/retry"));
        assert!(!allowed("hub", &Method::POST, "api/v1/tasks/../other/retry"));
        assert!(!allowed(
            "hub",
            &Method::GET,
            "api/v1/tasks/detail/../../registry"
        ));
        let sample = "existing\nhub 127.0.0.1 36005\nqa 127.0.0.1 12434\nembedding 127.0.0.1 12435\nrerank 127.0.0.1 12436\n";
        assert!(parse_destinations(sample).is_some());
        assert!(parse_destinations(&format!("{sample}qa 127.0.0.1 42")).is_none());
    }
}
