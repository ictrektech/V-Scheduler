use super::{State, render};
use crate::field;
use serde_json::{Value, json};

pub(super) struct Image<'a> {
    pub registry: &'a str,
    pub repository: String,
    pub tag: &'a str,
}

pub(super) fn parse_image(reference: &str) -> Option<Image<'_>> {
    let reference = reference.trim();
    if reference.is_empty() || reference.contains('@') || reference.contains(char::is_whitespace) {
        return None;
    }
    let (name, tag) = reference
        .rsplit_once(':')
        .filter(|(_, suffix)| !suffix.contains('/'))
        .unwrap_or((reference, "latest"));
    if !valid_tag(tag) {
        return None;
    }
    let (registry, repository) = match name.split_once('/') {
        Some((first, rest)) if first.contains(['.', ':']) || first == "localhost" => {
            (first, rest.into())
        }
        Some(_) => ("docker.io", name.into()),
        None if !name.is_empty() => ("docker.io", format!("library/{name}")),
        _ => return None,
    };
    valid_repository(&repository).then_some(Image {
        registry,
        repository,
        tag,
    })
}

fn valid_tag(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn valid_repository(value: &str) -> bool {
    !value.contains("..")
        && value.split('/').all(|component| {
            !component.is_empty()
                && component.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                })
        })
}

fn problem(state: &mut State, label: &str) {
    state.error = json!({"label":label});
}

fn optional_text(state: &State, name: &str) -> Value {
    optional(field(state.form.get(name).unwrap_or(&Value::Null)))
}

fn optional(text: &str) -> Value {
    let text = text.trim();
    if text.is_empty() {
        Value::Null
    } else {
        json!(text)
    }
}

fn setting<'a>(state: &'a State, group: &'a Value, key: &str) -> &'a Value {
    state.form.get(key).unwrap_or(&group[key])
}

pub(super) fn submit(state: &mut State, effects: &mut Vec<Value>) {
    let mode = state.dialog.clone();
    let common = json!({"timeout_minutes":state.form.get("timeout_minutes"),"retry_times":state.form.get("retry_times")});
    let mut body = common.clone();
    match mode.as_str() {
        "pull" | "sync" => {
            let target = optional_text(state, "image");
            if mode == "pull" {
                if parse_image(field(&target)).is_none() {
                    problem(state, "Enter a valid tagged image reference");
                    return;
                }
                body["image"] = target;
            } else {
                body["repository"] = json!(state.dialog_repository);
                if !state.tag.is_empty() {
                    body["tag"] = json!(state.tag);
                }
            }
            let platform = match field(state.form.get("arch").unwrap_or(&Value::Null)) {
                "host" => "host".into(),
                "specific" => state
                    .form
                    .get("platforms")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(","),
                _ => "all".into(),
            };
            if platform.is_empty() {
                problem(state, "Select at least one platform");
                return;
            }
            let mirror = field(state.form.get("mirror").unwrap_or(&Value::Null));
            let mirror = if mirror == "custom" {
                optional_text(state, "custom_mirror")
            } else {
                optional(mirror)
            };
            if let Some(host) = mirror.as_str()
                && !host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
            {
                problem(state, "Enter a registry hostname without a URL scheme");
                return;
            }
            body["arch"] = json!(platform);
            body["insecure"] = json!(state.form.get("insecure") == Some(&Value::Bool(true)));
            body["mirror"] = mirror;
        }
        "clone" | "rename" => {
            let repository = optional_text(state, "target_repository");
            let tag = optional_text(state, "target_tag");
            if !state.tag.is_empty() && tag.as_str().is_some_and(|tag| !valid_tag(tag))
                || repository
                    .as_str()
                    .is_some_and(|reference| !valid_repository(reference))
            {
                problem(state, "Enter a valid repository and tag");
                return;
            }
            if repository.as_str().unwrap_or(&state.dialog_repository) == state.dialog_repository
                && tag.as_str().unwrap_or(&state.tag) == state.tag
            {
                problem(state, "Select a different repository or tag");
                return;
            }
            body["repository"] = json!(state.dialog_repository);
            if !state.tag.is_empty() {
                body["tag"] = json!(state.tag);
            }
            if !repository.is_null() {
                body["target_repository"] = repository;
            }
            if !tag.is_null() {
                body["target_tag"] = tag;
            }
        }
        "import" => {
            if state.form.get("archive").is_none_or(Value::is_null) {
                problem(state, "Choose an image archive");
                return;
            }
            let mut fields = serde_json::Map::new();
            for key in ["repository", "tag", "timeout_minutes", "retry_times"] {
                let Some(value) = state.form.get(key) else {
                    continue;
                };
                if let Some(text) = value.as_str().filter(|text| !text.trim().is_empty()) {
                    fields.insert(key.into(), json!(text.trim()));
                } else if value.is_number() {
                    fields.insert(key.into(), json!(value.to_string()));
                }
            }
            state.busy = true;
            state.error = Value::Null;
            state.uploaded = Some(0);
            effects.push(json!({"kind":"upload","path":"registry/import","field":"file","slot":"archive","fields":fields,
                "event":{"type":"mutation_result","operation":"import"},"progress_event":{"type":"upload_progress"}}));
            return;
        }
        _ => return,
    }
    state.mutate(
        effects,
        &mode,
        &format!("registry/{mode}"),
        "POST",
        Some(body),
    );
}

pub(super) fn settings(
    state: &mut State,
    action: &str,
    subject: &str,
    context: &Value,
    effects: &mut Vec<Value>,
) {
    match action {
        "save_proxy" => {
            let proxy = &state.settings["proxy"];
            let body = json!({
                "enabled":setting(state,proxy,"enabled") == true,
                "http_proxy":field(setting(state,proxy,"http_proxy")).trim(),
                "https_proxy":field(setting(state,proxy,"https_proxy")).trim(),
                "no_proxy":field(setting(state,proxy,"no_proxy")).trim(),
            });
            state.mutate(effects, action, "settings/proxy", "PUT", Some(body));
        }
        "save_credential" => {
            let host = optional_text(state, "host");
            let username = optional_text(state, "username");
            if host.is_null() || username.is_null() {
                problem(state, "Enter the registry host and username");
                return;
            }
            let body = json!({"host":host,"username":username,"password":state.password});
            state.mutate(effects, action, "settings/registries", "PUT", Some(body));
        }
        "save_gc" => {
            let gc = &state.gc;
            let body = json!({
                "enabled":setting(state,gc,"enabled") == true,
                "interval_hours":setting(state,gc,"interval_hours").as_u64().unwrap_or(24),
                "delete_untagged":setting(state,gc,"delete_untagged") == true,
            });
            state.mutate(effects, action, "registry/gc", "PUT", Some(body));
        }
        "run_gc" if state.form.get("dry_run") != Some(&Value::Bool(false)) => {
            settings_confirmed(state, action, subject, effects);
        }
        "run_gc" | "remove_credential" => {
            effects.push(
                json!({"kind":"confirm","text":render::confirm_text(context, action, subject, ""),
                "event":{"type":"confirmed","operation":action,"subject":subject}}),
            );
        }
        _ => {}
    }
}

pub(super) fn settings_confirmed(
    state: &mut State,
    action: &str,
    subject: &str,
    effects: &mut Vec<Value>,
) {
    if action == "run_gc" {
        let body = json!({
            "dry_run":state.form.get("dry_run") != Some(&Value::Bool(false)),
            "delete_untagged":setting(state, &state.gc, "delete_untagged") == true,
            "timeout_minutes":state.form.get("timeout_minutes"),
        });
        state.mutate(effects, action, "registry/gc/run", "POST", Some(body));
    } else {
        state.mutate(
            effects,
            action,
            "settings/registries",
            "DELETE",
            Some(json!({"host":subject})),
        );
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl State {
    pub(super) fn loopback(&self) -> bool {
        self.selected_ip == "localhost"
            || self
                .selected_ip
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }
}

pub(super) fn command(
    state: &State,
    context: &Value,
    mode: &str,
    repository: &str,
    tag: &str,
) -> String {
    if !matches!(mode, "push" | "pull") || state.address().is_empty() {
        return String::new();
    }
    let reference = if repository.is_empty() {
        let text = state
            .form
            .get("command_image")
            .and_then(Value::as_str)
            .unwrap_or("docker.io/library/alpine:latest");
        let Some(image) = parse_image(text) else {
            return String::new();
        };
        format!("{}/{}:{}", image.registry, image.repository, image.tag)
    } else {
        format!("{repository}:{tag}")
    };
    let tunnel = if state.loopback()
        && state.form.get("connection").and_then(Value::as_str) != Some("local")
    {
        format!("--via-ssh {} ", shell_quote(field(&context["host"])))
    } else {
        String::new()
    };
    let args = format!(
        "curl -k -fsSL {} | bash -s -- {tunnel}--ih-addr {} {mode} {}",
        shell_quote(field(&context["script"])),
        shell_quote(&state.address()),
        shell_quote(&reference),
    );
    format!("bash -o pipefail -c {}", shell_quote(&args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_guide_targets_primary_and_can_switch_to_local() {
        let mut s = State {
            selected_ip: "127.0.0.1".into(),
            port: 36113,
            ..State::default()
        };
        s.form
            .insert("command_image".into(), json!("example.org/team/demo:v1"));
        let ctx = json!({"host":"10.0.0.2","script":"https://10.0.0.2/image-hub.sh"});
        let line = command(&s, &ctx, "push", "", "");
        assert!(
            line.contains("--via-ssh")
                && line.contains("10.0.0.2")
                && line.contains("example.org/team/demo:v1")
        );
        s.form.insert("connection".into(), json!("local"));
        assert!(!command(&s, &ctx, "push", "", "").contains("--via-ssh"));
    }

    #[test]
    fn mirror_changes_source_without_rewriting_reference() {
        let mut state = State { dialog:"pull".into(), form:serde_json::from_value(json!({
            "image":"prom/node-exporter:v1.12.0","arch":"specific","platforms":["linux/amd64","linux/arm64"],
            "mirror":"custom","custom_mirror":"mirror.example:5000","retry_times":2,"timeout_minutes":60
        })).unwrap(), ..State::default() };
        let mut effects = Vec::new();
        submit(&mut state, &mut effects);
        assert_eq!(effects[0]["path"], "registry/pull");
        assert_eq!(effects[0]["body"]["image"], "prom/node-exporter:v1.12.0");
        assert_eq!(effects[0]["body"]["mirror"], "mirror.example:5000");
        assert_eq!(effects[0]["body"]["arch"], "linux/amd64,linux/arm64");
    }
}
