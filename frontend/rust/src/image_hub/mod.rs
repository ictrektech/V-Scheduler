mod render;
mod transfer;

use crate::{encode_path_segment, field};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::net::IpAddr;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    images: Vec<Value>,
    host: Value,
    source_node: String,
    sources: Vec<Value>,
    sources_failed: bool,
    pending_import: String,
    detail: Vec<Value>,
    addresses: Vec<String>,
    selected_ip: String,
    port: u16,
    mirrors: Vec<Value>,
    tasks: Vec<Value>,
    settings: Value,
    gc: Value,
    form: Map<String, Value>,
    password: String,
    dialog: String,
    repository: String,
    dialog_repository: String,
    tag: String,
    task: String,
    query: String,
    error: Value,
    notice: String,
    revision: u64,
    loading: bool,
    refreshing_tasks: bool,
    busy: bool,
    uploaded: Option<u8>,
}

fn items(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn request(path: &str, method: &str, body: Option<Value>, event: Value) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}

fn read(path: &str, action: &str) -> Value {
    request(path, "GET", None, json!({"type":action}))
}

fn notify(name: &str, value: Value) -> Value {
    json!({"kind":"notify","name":name,"value":value})
}

impl State {
    fn begin_read(&mut self, effects: &mut Vec<Value>) {
        if !self.loading {
            self.loading = true;
            let inventory = if self.source_node.is_empty() {
                "registry/host-images".to_owned()
            } else {
                format!("registry/host-images?node_id={}", encode_path_segment(&self.source_node))
            };
            effects.push(json!({
                "kind":"requests","requests":[{"path":"registry/images"},{"path":"registry/info","optional":true},
                    {"path":"network/addresses","optional":true},{"path":"registry/mirrors","optional":true},
                    {"path":inventory,"optional":true},{"path":"registry/image-sources","optional":true}],
                "event":{"type":"catalog_result"},
            }));
        }
    }

    fn read_tasks(&mut self, effects: &mut Vec<Value>) {
        if !self.refreshing_tasks {
            self.refreshing_tasks = true;
            effects.push(read("tasks", "tasks_result"));
        }
    }

    fn location(&mut self, repository: &str, effects: &mut Vec<Value>) {
        if repository == self.repository {
            return;
        }
        self.repository = repository.to_owned();
        self.detail.clear();
        self.revision += 1;
        if !repository.is_empty() {
            effects.push(request(
                &format!(
                    "registry/images/detail?repository={}",
                    encode_path_segment(repository)
                ),
                "GET",
                None,
                json!({"type":"detail_result","revision":self.revision}),
            ));
        }
    }

    fn address(&self) -> String {
        if self.selected_ip.is_empty() || self.port == 0 {
            return String::new();
        }
        let ip = self.selected_ip.trim_matches(['[', ']']);
        if ip.contains(':') {
            format!("[{ip}]:{}", self.port)
        } else {
            format!("{ip}:{}", self.port)
        }
    }

    fn set_addresses(&mut self, info: &Value, network: &Value, context: &Value) {
        let Some(port) = info["registry_port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port > 0)
        else {
            return;
        };
        self.port = port;
        let published = field(&info["published_address"]);
        let current = field(&context["host"]).trim_matches(['[', ']']);
        let saved = field(&context["saved_ip"]);
        let mut addresses: Vec<_> = items(&network["ip_addr"])
            .iter()
            .filter_map(Value::as_str)
            .map(|address| address.trim_matches(['[', ']']).to_owned())
            .filter(|address| !address.is_empty())
            .collect();
        if !published.is_empty() && !matches!(published, "0.0.0.0" | "::" | "[::]") {
            addresses = vec![published.trim_matches(['[', ']']).to_owned()];
        } else {
            addresses.sort_by_key(|address| {
                if address.eq_ignore_ascii_case(current) {
                    return 0;
                }
                let local = address
                    .parse::<IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
                    || address.starts_with("172.")
                        && address
                            .split('.')
                            .nth(1)
                            .and_then(|part| part.parse::<u8>().ok())
                            .is_some_and(|part| (16..=31).contains(&part));
                if local { 2 } else { 1 }
            });
            if addresses.is_empty() && !current.is_empty() {
                addresses.push(current.to_owned());
            }
        }
        let selected = [&self.selected_ip[..], saved]
            .into_iter()
            .find(|value| addresses.iter().any(|address| address == value))
            .map(str::to_owned)
            .or_else(|| addresses.first().cloned())
            .unwrap_or_default();
        self.selected_ip = selected;
        self.addresses = addresses;
    }

    fn open(&mut self, dialog: &str, repository: &str, tag: &str, effects: &mut Vec<Value>) {
        self.dialog = dialog.into();
        self.dialog_repository = repository.into();
        self.tag = tag.into();
        self.form.clear();
        self.password.clear();
        self.error = Value::Null;
        self.uploaded = None;
        match dialog {
            "settings" => effects.push(read("settings", "settings_result")),
            "gc" => effects.push(read("registry/gc", "gc_result")),
            "tasks" => self.read_tasks(effects),
            "pull" | "sync" | "import" | "clone" | "rename" => {
                self.form.insert("timeout_minutes".to_owned(), json!(60));
                self.form.insert("retry_times".to_owned(), json!(2));
                self.form.insert("arch".to_owned(), json!("all"));
                self.form.insert(
                    "platforms".to_owned(),
                    json!(["linux/amd64", "linux/arm64"]),
                );
                if dialog == "import" {
                    effects.push(json!({"kind":"clear_file","slot":"archive"}));
                }
            }
            _ => {}
        }
    }

    fn failure(&mut self, event: &Value) {
        self.error = json!({"code":event["code"],"message":event["message"],"request_id":event["request_id"]});
    }

    fn mutate(
        &mut self,
        effects: &mut Vec<Value>,
        operation: &str,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) {
        self.busy = true;
        self.error = Value::Null;
        effects.push(request(
            path,
            method,
            body,
            json!({"type":"mutation_result","operation":operation}),
        ));
    }
}

fn change(state: &mut State, event: &Value, context: &Value, effects: &mut Vec<Value>) {
    let action = field(&event["type"]);
    let value = &event["value"];
    let argument = field(value);
    let tag = field(&event["image"]);
    let mode = field(&event["action"]);
    let ok = event["ok"] == true;
    match action {
        "load" | "refresh" => {
            state.begin_read(effects);
            state.read_tasks(effects);
            if action == "load" {
                state.location(field(&context["repository"]), effects);
            }
        }
        "repository" => state.location(argument, effects),
        "detail" | "back" => {
            if action == "back" {
                state.query.clear();
            }
            state.location(argument, effects);
            effects.push(notify("route", json!(state.repository)));
        }
        "catalog_result" => {
            state.loading = false;
            if ok {
                state.host = value[4].clone();
                state.sources_failed = !value[5].is_array();
                state.sources = items(&value[5]);
                state.images = items(&value[0]["images"]);
                state.set_addresses(&value[1], &value[2], context);
                state.mirrors = items(&value[3]["mirrors"]);
            } else {
                state.failure(event);
            }
        }
        "detail_result" if event["revision"].as_u64() == Some(state.revision) => {
            if ok {
                state.detail = items(&value["tags"]);
            } else {
                state.failure(event);
            }
        }
        "tasks_result" => {
            state.refreshing_tasks = false;
            if ok {
                let tasks = items(&value["tasks"]);
                let completed = tasks.iter().any(|task| {
                    task["status"] == "succeeded"
                        && (task["id"] == state.pending_import
                            || state
                                .tasks
                                .iter()
                                .any(|previous| previous["id"] == task["id"] && active(previous)))
                });
                state.tasks = tasks;
                if completed {
                    state.pending_import.clear();
                    state.begin_read(effects);
                    refresh_detail(state, effects);
                }
            } else if state.dialog == "tasks" {
                state.failure(event);
            }
        }
        "poll" if state.dialog == "tasks" || state.tasks.iter().any(active) => {
            state.read_tasks(effects)
        }
        "task" => {
            state.task = argument.to_owned();
            effects.push(read(
                &format!("tasks/{}", encode_path_segment(argument)),
                "task_result",
            ));
        }
        "task_result" if ok && value["id"] == state.task => {
            if let Some(task) = state.tasks.iter_mut().find(|task| task["id"] == state.task) {
                *task = value.clone();
            }
        }
        "source_node" if !state.loading && !state.busy && (argument.is_empty()
            || state.sources.iter().any(|n| n["id"] == argument)) => {
            state.source_node = argument.to_owned();
            state.host = Value::Null;
            state.error = Value::Null;
            state.notice.clear();
            state.begin_read(effects);
        }
        "address" if state.addresses.iter().any(|ip| ip == argument) => {
            state.selected_ip = argument.to_owned();
            effects.push(notify("save_ip", json!(argument)));
        }
        "query" => state.query = argument.to_owned(),
        "close" if !state.busy => {
            state.dialog.clear();
            state.error = Value::Null;
            state.password.clear();
        }
        "open" if !state.busy => state.open(mode, argument, tag, effects),
        "form" if !state.busy => {
            if mode == "password" {
                state.password = argument.to_owned();
            } else {
                state.form.insert(mode.into(), value.clone());
            }
        }
        "archive" if !state.busy => {
            state.form.insert("archive".into(), value.clone());
        }
        "upload_progress" => {
            state.uploaded = value.as_u64().and_then(|value| u8::try_from(value).ok())
        }
        "submit" if !state.busy => transfer::submit(state, effects),
        "settings_result" if ok => state.settings = value.clone(),
        "gc_result" if ok => state.gc = value.clone(),
        "settings_result" | "gc_result" => state.failure(event),
        "select_credential" if !state.busy => {
            if let Some(entry) = state.settings["registries"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry["host"] == argument)
            {
                state.form.insert("host".into(), entry["host"].clone());
                state
                    .form
                    .insert("username".into(), entry["username"].clone());
                state.password.clear();
            }
        }
        "save_proxy" | "save_credential" | "remove_credential" | "save_gc" | "run_gc"
            if !state.busy =>
        {
            transfer::settings(state, action, argument, context, effects)
        }
        "host_import" if !state.busy && !state.loading => {
            if let Some(row) = state.host["items"].as_array().and_then(|rows| {
                rows.iter()
                    .find(|r| r["reference"] == argument && r["id"] == tag)
            }) {
                let mut body = json!({"reference":argument,"id":tag,"registry_id":row["registry_id"]});
                if !state.source_node.is_empty() { body["node_id"] = json!(state.source_node); }
                if row["state"] == "updated" {
                    effects.push(json!({"kind":"confirm","text":render::confirm_text(context,action,argument,""),
                        "event":{"type":"confirmed","operation":action,"body":body}}));
                } else if row["state"] == "new" {
                    state.mutate(
                        effects,
                        action,
                        "registry/host-images/import",
                        "POST",
                        Some(body),
                    );
                }
            }
        }
        "remove" | "cancel_task" | "delete_task" if !state.busy => {
            effects.push(
                json!({"kind":"confirm","text":render::confirm_text(context, action, argument, tag),
                "event":{"type":"confirmed","operation":action,"subject":argument,"tag":tag}}),
            );
        }
        "confirmed" if ok && !state.busy => {
            let operation = field(&event["operation"]);
            let subject = field(&event["subject"]);
            let tag = field(&event["tag"]);
            match operation {
                "host_import" => state.mutate(
                    effects,
                    operation,
                    "registry/host-images/import",
                    "POST",
                    Some(event["body"].clone()),
                ),
                "remove" => {
                    let mut body = json!({"repository":subject});
                    if !tag.is_empty() {
                        body["tag"] = json!(tag);
                    }
                    state.mutate(effects, operation, "registry/images", "DELETE", Some(body));
                }
                "cancel_task" => state.mutate(
                    effects,
                    operation,
                    &format!("tasks/{}/cancel", encode_path_segment(subject)),
                    "POST",
                    Some(json!({})),
                ),
                "delete_task" => state.mutate(
                    effects,
                    operation,
                    &format!("tasks/{}", encode_path_segment(subject)),
                    "DELETE",
                    None,
                ),
                "run_gc" | "remove_credential" => {
                    transfer::settings_confirmed(state, operation, subject, effects)
                }
                _ => {}
            }
        }
        "copy" => {
            let text = if mode == "address" {
                format!("http://{}", state.address())
            } else {
                transfer::command(state, context, mode, argument, tag)
            };
            if !text.is_empty() {
                effects.push(json!({"kind":"copy","text":text,"event":{"type":"copied"}}));
            }
        }
        "copied" => state.notice = if ok { "Copied" } else { "Copy failed" }.into(),
        "mutation_result" => {
            state.busy = false;
            state.uploaded = None;
            if !ok {
                state.failure(event);
                return;
            }
            state.error = Value::Null;
            state.notice = "Saved".into();
            if let Some(id) = value["task_id"].as_str() {
                state.pending_import = id.to_owned();
                state.task = id.to_owned();
                state.open("tasks", "", "", effects);
                effects.push(read(
                    &format!("tasks/{}", encode_path_segment(id)),
                    "task_result",
                ));
            } else {
                match field(&event["operation"]) {
                    "remove" => {
                        state.begin_read(effects);
                        refresh_detail(state, effects);
                    }
                    "cancel_task" | "delete_task" => state.read_tasks(effects),
                    "save_gc" => state.gc = value.clone(),
                    "save_proxy" => {
                        state.settings["proxy"] = value.clone();
                        state.form.clear();
                    }
                    "save_credential" | "remove_credential" => {
                        state.settings["registries"] = value["registries"].clone();
                        state.form.clear();
                        state.password.clear();
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn active(task: &Value) -> bool {
    matches!(field(&task["status"]), "pending" | "running")
}

fn refresh_detail(state: &mut State, effects: &mut Vec<Value>) {
    if !state.repository.is_empty() {
        let repository = std::mem::take(&mut state.repository);
        state.location(&repository, effects);
    }
}

pub(crate) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["event"]["type"] == "labels" {
        return json!([]);
    }
    let mut state: State = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let context = &input["context"];
    let mut effects = Vec::new();
    change(&mut state, &input["event"], context, &mut effects);
    let html = render::page(&state, context);
    json!({"html":html,"state":state,"effects":effects,"privateFields":{"registry-password":state.password}})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssh_source_clears_stale_rows_and_pins_import() {
        let mut state = State::default();
        state.sources = vec![json!({"id":"node1"})];
        state.host = json!({"items":[{"reference":"stale"}]});
        let mut effects = vec![];
        change(&mut state,&json!({"type":"source_node","value":"node1"}),&Value::Null,&mut effects);
        assert!(state.host.is_null());
        assert_eq!(effects[0]["requests"][4]["path"], "registry/host-images?node_id=node1");
        state.loading=false;
        state.host=json!({"items":[{"reference":"demo:1","id":"digest","state":"new"}]});
        effects.clear();
        change(&mut state,&json!({"type":"host_import","value":"demo:1","image":"digest"}),&Value::Null,&mut effects);
        assert_eq!(effects[0]["body"]["node_id"], "node1");
    }

    #[test]
    fn host_updates_require_confirmation_and_preserve_snapshot() {
        let mut state = State::default();
        state.host = json!({"enabled":true,"items":[{"reference":"example:v1","state":"updated","id":"new","registry_id":"old"}]});
        let mut effects = vec![];
        change(
            &mut state,
            &json!({"type":"host_import","value":"example:v1","image":"new"}),
            &Value::Null,
            &mut effects,
        );
        let mut confirmation = effects.pop().unwrap();
        assert_eq!(confirmation["kind"], "confirm");
        confirmation["event"]["ok"] = json!(true);
        change(
            &mut state,
            &confirmation["event"],
            &Value::Null,
            &mut effects,
        );
        assert_eq!(effects[0]["path"], "registry/host-images/import");
        assert_eq!(effects[0]["body"]["registry_id"], "old");
    }
}
