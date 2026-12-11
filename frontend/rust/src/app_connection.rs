use crate::field;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

const INITIAL_DELAY: u64 = 4_000;
const MAX_DELAY: u64 = 30_000;
const MANUAL_RETRY: u64 = (1 << 53) - 1;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Connection {
    connected: bool,
    viewer: bool,
    busy: bool,
    version: String,
    session_stale: bool,
    runtime_stale: bool,
    error: String,
    error_code: String,
    error_request_id: String,
    setup_error: String,
    setup_request_id: String,
    retry_after: Option<u64>,
    setup_delay: u64,
    epoch: u64,
    opening: bool,
    recover: bool,
    signing_in: bool,
    sign_in_failed: bool,
    pages: usize,
    cursor: Option<String>,
    pending_cursor: Option<String>,
    pages_read: usize,
    pending_tasks: Vec<Value>,
}

impl Connection {
    fn request(&self, path: &str, result: &str, body: Option<Value>) -> Value {
        let mut effect = json!({
            "kind":"request","path":path,"event":{"type":result,"epoch":self.epoch},
        });
        if let Some(body) = body {
            effect["body"] = body;
        }
        effect
    }

    fn begin(&mut self, manual: bool, recover: bool) -> Value {
        if manual {
            self.retry_after = None;
            self.setup_delay = INITIAL_DELAY;
            self.setup_request_id.clear();
        }
        self.viewer = false;
        self.clear_error();
        self.busy = true;
        self.opening = true;
        self.recover = recover;
        self.epoch += 1;
        self.request("browser:identity", "identity_result", None)
    }

    fn clear_error(&mut self) {
        self.error.clear();
        self.error_code.clear();
        self.error_request_id.clear();
    }

    fn failure(&mut self, event: &Value) {
        self.runtime_stale = event["temporary"] == true;
        self.clear_error();
        if event["session_error"] == true {
            self.session_stale = true;
        } else if !self.runtime_stale {
            self.error = field(&event["message"]).to_owned();
            self.error_code = field(&event["code"]).to_owned();
            self.error_request_id = field(&event["request_id"]).to_owned();
        }
    }

    fn finish_setup(&mut self, event: &Value, now: u64) {
        self.busy = false;
        if event["ok"] == true {
            self.setup_error.clear();
            self.setup_request_id.clear();
            self.retry_after = Some(now + INITIAL_DELAY);
            self.setup_delay = INITIAL_DELAY;
            return;
        }
        let code = event["code"]
            .as_str()
            .filter(|code| !code.is_empty())
            .unwrap_or("PGV_SETUP_UNAVAILABLE");
        let retryable = matches!(
            code,
            "VOS_SETUP_UNAVAILABLE"
                | "PGV_NOT_READY"
                | "PGV_DATABASE_UNREACHABLE"
                | "PGV_SETUP_IN_PROGRESS"
                | "TEMPORARILY_UNAVAILABLE"
        );
        self.setup_error = code.to_owned();
        self.setup_request_id = field(&event["request_id"]).to_owned();
        let delay = self.setup_delay.max(INITIAL_DELAY);
        self.retry_after = Some(if retryable { now + delay } else { MANUAL_RETRY });
        self.setup_delay = (delay * 2).min(MAX_DELAY);
    }

    fn refresh(&mut self) -> Value {
        self.busy = true;
        self.pages_read = 0;
        self.pending_tasks.clear();
        self.task_page("0")
    }

    fn task_page(&self, cursor: &str) -> Value {
        self.request(
            &format!(
                "tasks?limit=200&cursor={}",
                crate::encode_path_segment(cursor)
            ),
            "tasks_result",
            None,
        )
    }

    fn finish_refresh(&mut self, event: &Value, embedded: bool, effects: &mut Vec<Value>) {
        if event["ok"] == true {
            let mut positions = HashMap::new();
            let mut tasks = Vec::new();
            for task in self.pending_tasks.drain(..) {
                let id = field(&task["task_id"]).to_owned();
                let position = *positions.entry(id).or_insert(tasks.len());
                if position == tasks.len() {
                    tasks.push(task);
                } else {
                    tasks[position] = task;
                }
            }
            self.cursor = self.pending_cursor.take();
            self.runtime_stale = false;
            self.clear_error();
            effects.push(json!({"kind":"notify","name":"snapshot","value":{
                "tasks":tasks,"nodes":event["value"][0],"reservations":event["value"][1],
            }}));
        } else {
            self.pending_tasks.clear();
            self.failure(event);
            if self.opening && embedded && self.error_code == "FORBIDDEN" {
                effects.push(self.request("managed-nodes", "viewer_result", None));
                return;
            }
            if self.opening && !self.error.is_empty() {
                self.connected = false;
            }
        }
        self.opening = false;
        self.busy = false;
    }
}

fn change(state: &mut Connection, event: &Value, context: &Value) -> Vec<Value> {
    let now = context["now"].as_u64().unwrap_or_default();
    let embedded = context["embedded"] == true;
    let mut effects = Vec::new();
    if event["epoch"]
        .as_u64()
        .is_some_and(|epoch| epoch != state.epoch)
    {
        return effects;
    }
    match field(&event["type"]) {
        "load" | "connect" if !state.busy && !state.signing_in => {
            effects.push(state.begin(event["type"] == "connect", event["value"] == true));
        }
        "poll" | "resume" if !state.busy && !state.signing_in => {
            if !state.connected {
                effects.push(state.begin(false, false));
            } else if !state.viewer {
                effects.push(state.refresh());
            }
        }
        "refresh" if state.connected && !state.busy && !state.viewer => {
            effects.push(state.refresh());
        }
        "more" if state.connected && !state.busy && state.cursor.is_some() => {
            state.pages += 1;
            effects.push(state.refresh());
        }
        "session" => state.session_stale = event["value"] == true,
        "sign_in" if !state.signing_in => {
            state.signing_in = true;
            state.sign_in_failed = false;
            effects.push(state.request("browser:authorize", "sign_in_result", None));
        }
        "sign_in_result" => {
            state.signing_in = false;
            state.sign_in_failed = event["ok"] != true;
            if !state.sign_in_failed {
                effects.push(state.begin(true, false));
            }
        }
        "identity_result" if event["value"] == true => {
            effects.push(state.request("browser:setup", "setup_status", None));
        }
        "identity_result" => {
            state.busy = false;
            state.session_stale |= embedded;
            if event["ok"] != true {
                state.failure(event);
            }
        }
        "setup_status" if event["ok"] != true => {
            state.failure(event);
            state.busy = false;
            if state.connected && !state.viewer {
                effects.push(state.refresh());
            } else if !state.error.is_empty() {
                state.connected = false;
            }
        }
        "setup_status" => {
            let setup = &event["value"];
            state.version = field(&setup["version"]).to_owned();
            if setup["ready"] == false {
                let code = field(&setup["error_code"]);
                if !code.is_empty() {
                    if state.setup_error.is_empty()
                        || code == "SCHEDULER_DATABASE_RECOVERY_REQUIRED"
                    {
                        state.setup_error = code.to_owned();
                    }
                    state.busy = false;
                } else if state.retry_after.is_some_and(|retry| now < retry) {
                    state.busy = false;
                } else {
                    let body = if state.recover {
                        json!({"recover_existing":true})
                    } else {
                        json!({})
                    };
                    effects.push(state.request("setup", "setup_result", Some(body)));
                }
            } else {
                state.setup_error.clear();
                state.setup_request_id.clear();
                state.retry_after = None;
                state.setup_delay = INITIAL_DELAY;
                state.runtime_stale = false;
                state.connected = true;
                state.pages = 1;
                state.cursor = None;
                effects.push(state.refresh());
            }
        }
        "setup_result" => state.finish_setup(event, now),
        "tasks_result" if event["ok"] == true && event["value"]["items"].is_array() => {
            state
                .pending_tasks
                .extend(event["value"]["items"].as_array().unwrap().iter().cloned());
            state.pages_read += 1;
            state.pending_cursor = event["value"]["next_cursor"].as_str().map(str::to_owned);
            if let Some(cursor) = state
                .pending_cursor
                .as_deref()
                .filter(|_| state.pages_read < state.pages)
            {
                effects.push(state.task_page(cursor));
            } else {
                effects.push(json!({
                    "kind":"requests","requests":[{"path":"nodes"},{"path":"reservations"}],
                    "event":{"type":"snapshot_result","epoch":state.epoch},
                }));
            }
        }
        "tasks_result" => {
            let mut failure = event.clone();
            if event["ok"] == true {
                failure["ok"] = json!(false);
                failure["temporary"] = json!(true);
            }
            state.finish_refresh(&failure, embedded, &mut effects);
        }
        "snapshot_result"
            if event["ok"] == true
                && !(event["value"][0].is_array() && event["value"][1].is_array()) =>
        {
            state.finish_refresh(&json!({"temporary":true}), embedded, &mut effects);
        }
        "snapshot_result" => state.finish_refresh(event, embedded, &mut effects),
        "viewer_result" => {
            state.viewer = event["ok"] == true && event["value"]["can_manage"] == false;
            state.connected = state.viewer;
            if state.viewer {
                state.clear_error();
                effects.push(json!({"kind":"notify","name":"viewer"}));
            }
            state.opening = false;
            state.busy = false;
        }
        "logout" => {
            let epoch = state.epoch + 1;
            *state = Connection {
                epoch,
                ..Connection::default()
            };
            effects.push(json!({"kind":"notify","name":"clear"}));
        }
        _ => {}
    }
    effects
}

pub(super) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["event"]["type"] == "labels" {
        return json!([]);
    }
    let mut state = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let effects = change(&mut state, &input["event"], &input["context"]);
    json!({"html":"","state":state,"effects":effects})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(state: &mut Connection, event: Value, now: u64) -> Vec<Value> {
        change(state, &event, &json!({"embedded":true,"now":now}))
    }

    #[test]
    fn offline_start_keeps_state_until_auth_recovers() {
        let mut state = Connection::default();
        assert_eq!(
            send(&mut state, json!({"type":"load"}), 0)[0]["path"],
            "browser:identity"
        );
        assert!(
            send(
                &mut state,
                json!({"type":"identity_result","value":false}),
                0
            )
            .is_empty()
        );
        assert!(state.session_stale && !state.busy);
        assert_eq!(
            send(&mut state, json!({"type":"resume"}), 4000)[0]["path"],
            "browser:identity"
        );
        assert_eq!(
            send(
                &mut state,
                json!({"type":"identity_result","value":true}),
                4000
            )[0]["path"],
            "browser:setup"
        );
        assert_eq!(
            send(
                &mut state,
                json!({"type":"setup_status","ok":true,"value":{"ready":true}}),
                4000
            )[0]["path"],
            "tasks?limit=200&cursor=0"
        );
        assert!(state.connected);
    }

    #[test]
    fn setup_retries_are_bounded_and_recovery_requires_explicit_action() {
        let mut state = Connection::default();
        let status = json!({"type":"setup_status","ok":true,"value":{"ready":false}});
        assert_eq!(send(&mut state, status.clone(), 100)[0]["body"], json!({}));
        send(
            &mut state,
            json!({"type":"setup_result","code":"PGV_NOT_READY"}),
            100,
        );
        assert!(send(&mut state, status.clone(), 4099).is_empty());
        assert_eq!(send(&mut state, status.clone(), 4100)[0]["path"], "setup");
        send(
            &mut state,
            json!({"type":"setup_result","code":"PGV_EXISTING_DATABASE","request_id":"test"}),
            4100,
        );
        assert_eq!(state.setup_request_id, "test");
        assert!(send(&mut state, status.clone(), 60_000).is_empty());
        send(&mut state, json!({"type":"connect","value":true}), 60_000);
        assert_eq!(
            send(&mut state, status, 60_000)[0]["body"],
            json!({"recover_existing":true})
        );
    }

    #[test]
    fn embedded_forbidden_can_open_a_read_only_inventory() {
        let mut state = Connection {
            connected: true,
            opening: true,
            busy: true,
            ..Connection::default()
        };
        let effects = send(
            &mut state,
            json!({"type":"tasks_result","code":"FORBIDDEN","message":"Forbidden"}),
            0,
        );
        assert_eq!(effects[0]["path"], "managed-nodes");
        let effects = send(
            &mut state,
            json!({"type":"viewer_result","ok":true,"value":{"can_manage":false}}),
            0,
        );
        assert_eq!(effects[0]["name"], "viewer");
        assert!(state.connected && state.viewer && !state.busy && state.error.is_empty());
        assert!(send(&mut state, json!({"type":"poll"}), 4000).is_empty());
    }
}
