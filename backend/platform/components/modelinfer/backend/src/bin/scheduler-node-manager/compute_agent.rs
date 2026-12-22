use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use modelinfer::deploy::script::sh_quote;
use serde::Deserialize;
use std::io::Cursor;

const LABEL: &str = "com.ictrek.v-scheduler.compute-agent";
const GPU_PROFILES: [&str; 5] = [
    "amd-cuda",
    "arm-cuda",
    "jetson-orin",
    "jetson-thor",
    "dgx-spark",
];

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Ensure,
    Status,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    action: Action,
    agent_id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    enrollment_token: Option<String>,
}

fn failed(code: &'static str) -> ModelinferError {
    ModelinferError::new(codes::SSH_COMMAND_FAILED, code)
}

fn valid_agent_id(value: &str) -> bool {
    (1..=48).contains(&value.len())
        && value.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn valid_token(value: &str) -> bool {
    (32..=256).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !byte.is_ascii_whitespace())
}

fn agent_dir(agent_id: &str) -> String {
    format!("/var/lib/v-scheduler/compute-agents/{agent_id}")
}

fn agent_name(agent_id: &str) -> String {
    format!("vs-agent-{agent_id}")
}

fn state_script(agent_id: &str) -> String {
    let name = sh_quote(&agent_name(agent_id));
    let agent = sh_quote(agent_id);
    format!(
        "set -eu\n\
         docker info >/dev/null || exit 1\n\
         name={name}\n\
         existing=$(docker ps -aq --filter \"name=^/${{name}}$\")\n\
         if test -z \"$existing\"; then echo absent; exit 0; fi\n\
         owner=$(docker inspect --format '{{{{index .Config.Labels \"{LABEL}\"}}}}' \"$existing\" || true)\n\
         if test \"$owner\" != {agent}; then echo conflict; exit 1; fi\n\
         running=$(docker inspect --format '{{{{.State.Running}}}}' \"$existing\" || true)\n\
         if test \"$running\" = true; then echo running; else echo stopped; fi\n"
    )
}

fn remove_script(agent_id: &str) -> String {
    let name = sh_quote(&agent_name(agent_id));
    let agent = sh_quote(agent_id);
    let dir = sh_quote(&agent_dir(agent_id));
    format!(
        "set -eu\n\
         docker info >/dev/null || exit 1\n\
         name={name}\n\
         dir={dir}\n\
         if test \"$(id -u)\" != 0 && ! test -w \"$dir\"; then dir=\"$HOME/.local/share/v-scheduler/compute-agents/\"{agent}; fi\n\
         existing=$(docker ps -aq --filter \"name=^/${{name}}$\")\n\
         if test -n \"$existing\"; then\n\
           owner=$(docker inspect --format '{{{{index .Config.Labels \"{LABEL}\"}}}}' \"$existing\" || true)\n\
           if test \"$owner\" != {agent}; then echo conflict; exit 1; fi\n\
           docker rm -f \"$existing\" >/dev/null || exit 1\n\
         fi\n\
         rm -rf -- \"$dir\"\n\
         echo absent\n"
    )
}

fn ensure_script(agent_id: &str, image: &str, config: Option<&str>, gpu: bool) -> String {
    let name = sh_quote(&agent_name(agent_id));
    let agent = sh_quote(agent_id);
    let label = sh_quote(&format!("{LABEL}={agent_id}"));
    let dir = sh_quote(&agent_dir(agent_id));
    let image = sh_quote(image);
    let config = config
        .map(|json| {
            let encoded = STANDARD.encode(json.as_bytes());
            format!(
                "if test ! -f \"$dir/agent.json\"; then\n\
                   mkdir -p \"$dir\"\n\
                   printf '%s' '{encoded}' | base64 -d > \"$dir/agent.json.tmp\"\n\
                   chmod 600 \"$dir/agent.json.tmp\"\n\
                   mv \"$dir/agent.json.tmp\" \"$dir/agent.json\"\n\
                 fi\n"
            )
        })
        .unwrap_or_else(|| {
            "if test ! -f \"$dir/agent.json\"; then echo config_missing; exit 1; fi\n".into()
        });
    let gpu = if gpu {
        "--runtime=nvidia --env NVIDIA_VISIBLE_DEVICES=all --env NVIDIA_DRIVER_CAPABILITIES=compute,utility "
    } else {
        ""
    };
    format!(
        "set -eu\n\
         docker info >/dev/null || exit 1\n\
         umask 077\n\
         name={name}\n\
         dir={dir}\n\
         if test \"$(id -u)\" != 0 && ! test -w \"$dir\"; then dir=\"$HOME/.local/share/v-scheduler/compute-agents/\"{agent}; fi\n\
         existing=$(docker ps -aq --filter \"name=^/${{name}}$\")\n\
         if test -n \"$existing\"; then\n\
           owner=$(docker inspect --format '{{{{index .Config.Labels \"{LABEL}\"}}}}' \"$existing\" || true)\n\
           if test \"$owner\" != {agent}; then echo conflict; exit 1; fi\n\
           running=$(docker inspect --format '{{{{.State.Running}}}}' \"$existing\" || true)\n\
           if test \"$running\" = true; then echo running; exit 0; fi\n\
         fi\n\
         {config}\
         if test -z \"$existing\"; then\n\
           if ! docker image inspect {image} >/dev/null 2>&1; then echo image_missing; exit 1; fi\n\
           docker run --detach --pull=never --name \"$name\" --restart unless-stopped \\\n\
             --label {label} --security-opt no-new-privileges \\\n\
             {gpu}\\\n\
             --mount \"type=bind,src=$dir,dst=/agent\" \\\n\
             --entrypoint /usr/local/bin/v-scheduler \\\n\
             {image} agent --config /agent/agent.json >/dev/null || exit 1\n\
         else\n\
           docker start \"$existing\" >/dev/null || exit 1\n\
         fi\n\
         docker inspect --format '{{{{.State.Running}}}}' \"$name\" | grep -qx true || exit 1\n\
         echo running\n"
    )
}

fn scheduler_image(profile: &str) -> std::result::Result<String, ModelinferError> {
    let raw = std::env::var("SCHEDULER_OLLAMA_NODE_IMAGES")
        .map_err(|_| failed("compute_agent_image_unavailable"))?;
    let catalog: HashMap<String, Value> =
        serde_json::from_str(&raw).map_err(|_| failed("compute_agent_image_unavailable"))?;
    let image = catalog
        .get(profile)
        .and_then(|row| row.get("scheduler"))
        .and_then(Value::as_str)
        .filter(|image| super::valid_image(image))
        .ok_or_else(|| failed("compute_agent_image_unavailable"))?;
    Ok(image.to_owned())
}

async fn controller_url(
    app: &Manager,
    node: &modelinfer::entities::node::Model,
) -> std::result::Result<String, ModelinferError> {
    if let Ok(raw) = std::env::var("SCHEDULER_AGENT_CONTROLLER_URL") {
        let raw = raw.trim().trim_end_matches('/');
        if !raw.is_empty() {
            let url = reqwest::Url::parse(raw)
                .map_err(|_| failed("compute_agent_controller_unavailable"))?;
            if matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
            {
                return Ok(raw.to_owned());
            }
            return Err(failed("compute_agent_controller_unavailable"));
        }
    }
    let host: Ipv4Addr = node
        .host
        .parse()
        .map_err(|_| failed("compute_agent_controller_unavailable"))?;
    let port: u16 = std::env::var("SCHEDULER_HOST_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(38120);
    let target = SshTarget::local("127.0.0.1");
    let command = format!("ip -4 route get {host} 2>/dev/null | head -n 1");
    let output = app
        .ssh
        .run_with_timeout(&target, &command, Duration::from_secs(4))
        .await
        .map_err(|_| failed("compute_agent_controller_unavailable"))?;
    let fields: Vec<&str> = output.stdout.split_whitespace().collect();
    let address = fields
        .iter()
        .position(|field| *field == "src")
        .and_then(|index| fields.get(index + 1))
        .filter(|value| value.parse::<Ipv4Addr>().is_ok())
        .ok_or_else(|| failed("compute_agent_controller_unavailable"))?;
    Ok(format!("http://{address}:{port}/api/v1"))
}

fn output_state(
    output: &modelinfer::ssh::SshOutput,
    expected: &[&str],
) -> std::result::Result<String, ModelinferError> {
    if let Some(last) = output.stdout.lines().rev().find(|line| !line.trim().is_empty()) {
        let last = last.trim();
        if expected.contains(&last) && output.success() {
            return Ok(last.to_owned());
        }
        if last == "config_missing" {
            return Err(failed("compute_agent_config_missing"));
        }
        if last == "image_missing" {
            return Err(failed("compute_agent_image_missing"));
        }
        if last == "conflict" {
            return Err(failed("compute_agent_conflict"));
        }
    }
    Err(failed("compute_agent_operation_failed"))
}

pub(super) async fn handle(
    State(app): State<Arc<Manager>>,
    Path(id): Path<String>,
    Json(command): Json<Command>,
) -> std::result::Result<Json<Value>, ModelinferError> {
    if !valid_agent_id(&command.agent_id) {
        return Err(ModelinferError::new(
            codes::PARAM_INVALID,
            "invalid_compute_agent_id",
        ));
    }
    if let Some(token) = &command.enrollment_token {
        if !valid_token(token) {
            return Err(ModelinferError::new(
                codes::PARAM_INVALID,
                "invalid_compute_agent_token",
            ));
        }
    }
    let node = nodes::get_node(&app.db, &id).await?;
    let target = nodes::ssh_target_of(&node);
    match command.action {
        Action::Status => {
            let output = app
                .ssh
                .run_with_docker_input(
                    &target,
                    "/bin/sh -s",
                    Cursor::new(state_script(&command.agent_id).into_bytes()),
                    Duration::from_secs(15),
                )
                .await?;
            let state = output_state(&output, &["running", "stopped", "absent"])?;
            Ok(Json(json!({"state": state})))
        }
        Action::Remove => {
            let output = app
                .ssh
                .run_with_docker_input(
                    &target,
                    "/bin/sh -s",
                    Cursor::new(remove_script(&command.agent_id).into_bytes()),
                    Duration::from_secs(30),
                )
                .await?;
            let state = output_state(&output, &["absent"])?;
            Ok(Json(json!({"state": state})))
        }
        Action::Ensure => {
            let view = NodeView::from(node.clone());
            let profile = view
                .profile
                .as_deref()
                .ok_or_else(|| failed("compute_agent_image_unavailable"))?;
            let image = scheduler_image(profile)?;
            let gpu = GPU_PROFILES.contains(&profile);
            let display_name = command.display_name.trim();
            let display_name = if display_name.is_empty() {
                command.agent_id.as_str()
            } else if display_name.len() <= 128 && !display_name.chars().any(char::is_control) {
                display_name
            } else {
                return Err(ModelinferError::new(
                    codes::PARAM_INVALID,
                    "invalid_compute_agent_name",
                ));
            };
            let config = match &command.enrollment_token {
                Some(token) => Some(
                    serde_json::to_string(&json!({
                        "controller": controller_url(&app, &node).await?,
                        "node_id": command.agent_id,
                        "display_name": display_name,
                        "enrollment_token": token,
                        "journal": "/agent/journal.json",
                        "executors": []
                    }))
                    .map_err(|_| failed("compute_agent_operation_failed"))?,
                ),
                None => None,
            };
            let script = ensure_script(&command.agent_id, &image, config.as_deref(), gpu);
            let output = app
                .ssh
                .run_with_docker_input(
                    &target,
                    "/bin/sh -s",
                    Cursor::new(script.clone().into_bytes()),
                    Duration::from_secs(45),
                )
                .await?;
            match output_state(&output, &["running"]) {
                Ok(state) => Ok(Json(json!({"state": state}))),
                Err(error) if error.msg == "compute_agent_image_missing" => {
                    let repository = application_backend::image_repository(&image)
                        .ok_or_else(|| failed("compute_agent_image_unavailable"))?;
                    image_delivery::prepare(
                        &app.ssh,
                        &target,
                        &image,
                        repository,
                        &node.arch,
                        |_| {},
                    )
                    .await?;
                    let output = app
                        .ssh
                        .run_with_docker_input(
                            &target,
                            "/bin/sh -s",
                            Cursor::new(script.into_bytes()),
                            Duration::from_secs(45),
                        )
                        .await?;
                    let state = output_state(&output, &["running"])?;
                    Ok(Json(json!({"state": state})))
                }
                Err(error) => Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_id_and_token_validation_rejects_shell_characters() {
        assert!(valid_agent_id("compute-01M88Y1WTPKE13PBTBHRYR2NP1"));
        assert!(!valid_agent_id("../bad"));
        assert!(!valid_agent_id(""));
        assert!(valid_token(&"a".repeat(64)));
        assert!(!valid_token("short"));
        assert!(!valid_token(&format!("{} ", "a".repeat(64))));
    }

    #[test]
    fn ensure_script_writes_config_only_when_missing_and_uses_fixed_label() {
        let script = ensure_script(
            "compute-a",
            "registry.example.test/scheduler:arm",
            Some(r#"{"node_id":"compute-a"}"#),
            true,
        );
        assert!(script.contains("if test ! -f \"$dir/agent.json\""));
        assert!(script.contains("com.ictrek.v-scheduler.compute-agent"));
        assert!(script.contains("--runtime=nvidia"));
        assert!(script.contains("--entrypoint /usr/local/bin/v-scheduler"));
        assert!(script.contains("agent --config /agent/agent.json"));
    }

    #[test]
    fn state_and_remove_scripts_require_owned_container() {
        let script = state_script("compute-a");
        assert!(script.contains("com.ictrek.v-scheduler.compute-agent"));
        assert!(script.contains("echo conflict"));
        let remove = remove_script("compute-a");
        assert!(remove.contains("docker rm -f"));
        assert!(remove.contains("rm -rf -- \"$dir\""));
    }
}
