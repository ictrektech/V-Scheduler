mod render;
mod versions;
pub(crate) use render::{status_badges, version_badge};

use crate::{encode_path_segment as enc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct State {
    rows: Vec<Value>,
    cards: Vec<Value>,
    nodes: Vec<Value>,
    weights: Vec<Value>,
    variants: Vec<Value>,
    stats: Value,
    form: Value,
    error: String,
    notice: String,
    resource_error: Value,
    dialog: String,
    selected: String,
    query: String,
    status: String,
    card_filter: String,
    sort: String,
    primary_access: Option<bool>,
    page: u64,
    page_size: u64,
    pages: u64,
    total: u64,
    list_version: u64,
    query_version: u64,
    form_version: u64,
    variant_version: u64,
    pending: String,
    reading: bool,
    references: bool,
    catalog: Value,
}

impl Default for State {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            cards: Vec::new(),
            nodes: Vec::new(),
            weights: Vec::new(),
            variants: Vec::new(),
            stats: Value::Null,
            form: Value::Null,
            error: String::new(),
            notice: String::new(),
            resource_error: Value::Null,
            dialog: String::new(),
            selected: String::new(),
            query: String::new(),
            status: "all".into(),
            card_filter: "all".into(),
            sort: "name".into(),
            primary_access: None,
            page: 1,
            page_size: 20,
            pages: 0,
            total: 0,
            list_version: 0,
            query_version: 0,
            form_version: 0,
            variant_version: 0,
            pending: String::new(),
            reading: false,
            references: false,
            catalog: Value::Null,
        }
    }
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn request(path: &str, method: &str, body: Option<Value>, event: Value) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}

fn active(row: &Value) -> bool {
    matches!(
        field(&row["state"]),
        "starting" | "running" | "stopping" | "degraded"
    )
}

fn editable(row: &Value) -> bool {
    matches!(field(&row["state"]), "stopped" | "failed") && row["desired_state"] != "stopping"
}

fn missing_nodes(row: &Value) -> bool {
    values(&row["missing_node_ids"])
        .iter()
        .any(Value::is_string)
        || values(&row["nodes"])
            .iter()
            .any(|node| node["status"] == "missing")
}

impl State {
    fn list(&mut self, effects: &mut Vec<Value>) {
        self.reading = true;
        self.list_version += 1;
        let path = format!(
            "deployments?page_num={}&page_size={}&keyword={}&state={}&card_id={}&sort={}",
            self.page,
            self.page_size,
            enc(self.query.trim()),
            enc(&self.status),
            enc(&self.card_filter),
            enc(&self.sort),
        );
        effects.push(request(
            &path,
            "GET",
            None,
            json!({"type":"loaded","version":self.list_version}),
        ));
    }

    fn row(&self, id: &str) -> Option<&Value> {
        self.rows.iter().find(|row| row["id"] == id)
    }

    fn card(&self) -> &Value {
        self.cards
            .iter()
            .find(|card| card["model_id"] == self.form["card_id"])
            .unwrap_or(&Value::Null)
    }

    fn manifest(&self) -> Value {
        let version = values(&self.card()["versions"])
            .iter()
            .find(|version| version["version"] == self.form["version"]);
        version
            .and_then(|version| serde_json::from_str(field(&version["manifest_json"])).ok())
            .unwrap_or_default()
    }

    fn begin(&mut self, row: Option<Value>, effects: &mut Vec<Value>) {
        self.catalog = Value::Null;
        self.form_version += 1;
        self.variant_version += 1;
        self.dialog = "form".into();
        self.error.clear();
        self.variants.clear();
        self.references = true;
        self.selected = row
            .as_ref()
            .map(|row| field(&row["id"]).to_owned())
            .unwrap_or_default();
        self.form = if let Some(mut row) = row {
            let (id, version) = field(&row["plaza_model_id"])
                .split_once('@')
                .unwrap_or((field(&row["card_id"]), ""));
            let (id, version) = (id.to_owned(), version.to_owned());
            row["card_id"] = json!(id);
            row["version"] = json!(version);
            row["head_node_id"] = json!(
                row["head_node_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .or_else(|| row["node_ids"][0].as_str())
                    .unwrap_or_default()
            );
            let manual = matches!(row["local_proxy_port"].as_u64(), Some(62000..=62019));
            row["proxy_mode"] = json!(if manual { "manual" } else { "auto" });
            if !manual { row["local_proxy_port"] = Value::Null; }
            row["register_gateway"] = json!(row["register_gateway"] != false);
            row["serve_api_key"] = Value::Null;
            row["image_overrides_text"] = pretty(&row["images_override"], "[]");
            row["extra_environment_text"] = pretty(&row["extra_env"], "{}");
            row
        } else {
            json!({"node_ids":[],"configs":{},"register_gateway":true,"local_proxy_enabled":false,"auto_restart_policy":"never",
                "auto_restart_fail_count":10,"image_overrides_text":"[]","extra_environment_text":"{}"})
        };
        if self.form["proxy_mode"] != "manual" {
            effects.push(request("deployments?page_size=1&suggest_port=true", "GET", None,
                json!({"type":"port_hint","version":self.form_version})));
        }
        self.load_references(effects);
    }

    fn load_references(&mut self, effects: &mut Vec<Value>) {
        self.references = true;
        effects.push(json!({"kind":"requests","requests":[{"path":"plaza/models?page_size=100"},{"path":"nodes?page_size=100"},
            {"path":"model-hub/info","optional":true}],"event":{"type":"reference","version":self.form_version}}));
    }

    fn selected_version(&mut self, effects: &mut Vec<Value>) {
        let manifest = self.manifest();
        self.form["lifecycle_order"] = json!({});
        self.form["configs"] = Value::Object(
            values(&manifest["configs"])
                .iter()
                .filter_map(|spec| {
                    Some((
                        spec["name"].as_str()?.to_owned(),
                        spec.get("default")?.clone(),
                    ))
                })
                .collect(),
        );
        self.form["weight_override"] = Value::Null;
        self.form["image_overrides_text"] = json!("[]");
        self.form["extra_environment_text"] = json!("{}");
        self.form["hub_source"] = Value::Null;
        self.limit_nodes();
        self.read_variants(effects);
    }

    fn read_variants(&mut self, effects: &mut Vec<Value>) {
        self.variants.clear();
        self.variant_version += 1;
        let weight = self.card()["model"]
            .as_str()
            .filter(|weight| !weight.is_empty())
            .unwrap_or_else(|| field(&self.form["weight_id"]));
        if !weight.is_empty() {
            effects.push(request(
                &format!("model-hub/match?weight_id={}", enc(weight)),
                "GET",
                None,
                json!({"type":"variants","version":self.variant_version}),
            ));
        }
    }

    fn limit_nodes(&mut self) {
        let limit = self.manifest()["caps"]["max-nodes"]
            .as_u64()
            .unwrap_or_default() as usize;
        let mut ids = values(&self.form["node_ids"]).to_vec();
        if limit > 0 && ids.len() > limit {
            ids.truncate(limit);
            self.notice = "node_limit".into();
        }
        if !ids.contains(&self.form["head_node_id"]) {
            self.form["head_node_id"] = ids.first().cloned().unwrap_or_default();
        }
        self.form["node_ids"] = json!(ids);
    }

    fn payload(&self) -> Result<Value, &'static str> {
        let proxy_port = if self.form["proxy_mode"] == "manual" {
            crate::deployment_port(&self.form["local_proxy_port"]).filter(|p| (62000..=62019).contains(p)).ok_or("proxy_range")?
        } else { 0 };
        let name = field(&self.form["name"]).trim();
        let card = field(&self.form["card_id"]);
        let version = field(&self.form["version"]);
        let mut nodes = values(&self.form["node_ids"]).to_vec();
        let head = &self.form["head_node_id"];
        if name.is_empty()
            || card.is_empty()
            || version.is_empty()
            || head.as_str().is_none_or(str::is_empty)
        {
            return Err("required");
        }
        let Some(index) = nodes.iter().position(|id| id == head) else {
            return Err("required");
        };
        nodes.remove(index);
        nodes.insert(0, head.clone());
        let weightless = field(&self.card()["model"]).trim().is_empty()
            && field(&self.form["weight_id"]).is_empty();
        let source = if weightless {
            ""
        } else {
            field(&self.form["hub_source"])
        };
        let weight = &self.form["weight_override"];
        if !weightless && source.is_empty() && weight.is_null() {
            return Err("weight_required");
        }
        let images = serde_json::from_str::<Value>(field(&self.form["image_overrides_text"]))
            .ok()
            .filter(|images| {
                images.as_array().is_some_and(|images| {
                    images.len() <= 32
                        && images
                            .iter()
                            .all(|image| image.is_string() || image["name"].is_string())
                })
            })
            .ok_or("invalid_images")?;
        let env = serde_json::from_str::<Value>(field(&self.form["extra_environment_text"]))
            .ok()
            .filter(|env| {
                env.as_object().is_some_and(|env| {
                    env.iter().all(|(key, value)| {
                        key.bytes()
                            .next()
                            .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
                            && key
                                .bytes()
                                .all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
                            && value.is_string()
                            && self.form["configs"].get(key).is_none()
                    })
                })
            })
            .ok_or("invalid_env")?;
        let mut body = json!({"name":name,"plaza_model_id":format!("{card}@{version}"),"hub_source":source,"node_ids":nodes,
            "lifecycle_order":self.form["lifecycle_order"].as_object().cloned().unwrap_or_default(),
            "configs":self.form["configs"],"weight_override":weight,"images_override":images,"extra_env":env,
            "register_gateway":self.form["register_gateway"]!=false,
            "local_proxy_enabled":self.form["local_proxy_enabled"]==true,
            "local_proxy_port":proxy_port,
            "auto_restart_policy":self.form["auto_restart_policy"].as_str().unwrap_or("never"),
            "auto_restart_fail_count":self.form["auto_restart_fail_count"].as_u64().unwrap_or(10).clamp(1,100)});
        for key in [
            "serve_model_name",
            "serve_api_key",
            "serve_url_prefix",
        ] {
            let value = &self.form[key];
            if value.as_str().is_some_and(|text| !text.is_empty())
                || value.as_u64().is_some_and(|port| port > 0)
            {
                body[key] = value.clone();
            }
        }
        let port = &self.form["serve_port"];
        if !port.is_null() && port != "" && port != 0 {
            body["serve_port"] = json!(crate::deployment_port(port).ok_or("serve_range")?);
        }
        Ok(body)
    }
}

fn pretty(value: &Value, fallback: &str) -> Value {
    json!(if value.is_null() {
        fallback.to_owned()
    } else {
        serde_json::to_string_pretty(value).unwrap_or_else(|_| fallback.to_owned())
    })
}

// A successful automatic stop cleans up a failed start. Keep the real state,
// but show the start that explains it. Never cross a manual stop or retry.
pub(crate) fn relevant_run<'a>(row: &Value, runs: &'a [Value]) -> Option<&'a Value> {
    let first = runs.first()?;
    if row["state"] == "stopped"
        && first["kind"] == "stop"
        && first["trigger"] == "auto"
        && first["state"] == "succeeded"
    {
        if let Some(start) = runs
            .get(1)
            .filter(|r| r["kind"] == "start" && r["state"] == "failed")
        {
            return Some(start);
        }
    }
    Some(first)
}

fn failure(state: &mut State, event: &Value) {
    // Session recovery belongs to the workspace. Do not store a transient
    // authentication error in the same field as a failed save or start.
    if event["status"] == 401 && matches!(field(&event["type"]), "loaded" | "mutation") {
        if event["type"] == "mutation" {
            state.error = "session_write".into();
        }
        return;
    }
    state.error = event["message"]
        .as_str()
        .filter(|message| !message.is_empty())
        .unwrap_or("request_failed")
        .into();
}

fn change(state: &mut State, event: &Value, context: &Value, effects: &mut Vec<Value>) {
    let action = field(&event["type"]);
    let value = &event["value"];
    let text = field(value);
    let field_name = field(&event["action"]);
    let ok = event["ok"] == true;
    match action {
        "load" => {
            state.list(effects);
            effects.push(request(
                "plaza/models?page_size=100",
                "GET",
                None,
                json!({"type":"cards"}),
            ));
        }
        "poll" if !state.reading && state.pending.is_empty() && state.dialog.is_empty() => {
            state.list(effects)
        }
        "refresh" => state.list(effects),
        "cards" if ok => state.cards = values(&value["data"]).to_vec(),
        "search" => {
            state.query = text.to_owned();
            state.query_version += 1;
            effects.push(json!({"kind":"delay","milliseconds":300,"event":{"type":"search_ready","version":state.query_version}}));
        }
        "search_ready" if event["version"].as_u64() == Some(state.query_version) => {
            state.page = 1;
            state.list(effects);
        }
        "filter" => {
            match field_name {
                "status" => state.status = text.into(),
                "sort" => state.sort = text.into(),
                "card" => state.card_filter = text.into(),
                "page_size" => state.page_size = text.parse::<u64>().unwrap_or(20).clamp(1, 100),
                _ => return,
            }
            state.page = 1;
            state.list(effects);
        }
        "page" => {
            state.page = text
                .parse::<u64>()
                .unwrap_or(1)
                .clamp(1, state.pages.max(1));
            state.list(effects);
        }
        "loaded" if event["version"].as_u64() == Some(state.list_version) => {
            state.reading = false;
            if ok {
                state.stats = value["stats"].clone();
                state.pages = value["pages"].as_u64().unwrap_or_default();
                state.total = value["total"].as_u64().unwrap_or_default();
                let previous = std::mem::replace(&mut state.rows, values(&value["data"]).to_vec());
                for row in &mut state.rows {
                    let id = field(&row["id"]).to_owned();
                    if id.is_empty() || !matches!(field(&row["state"]), "stopped" | "failed") {
                        continue;
                    }
                    if let Some(old) = previous.iter().find(|old| {
                        old["id"] == id
                            && row["updated_at"].is_string()
                            && old["updated_at"] == row["updated_at"]
                            && old["state"] == row["state"]
                            && old["diagnosis"].is_string()
                    }) {
                        row["diagnosis"] = old["diagnosis"].clone();
                        continue;
                    }
                    effects.push(request(
                        &format!("deployments/{}/runs?page_size=2", enc(&id)),
                        "GET",
                        None,
                        json!({"type":"recent_runs","id":id,"version":state.list_version}),
                    ));
                }
                if state.pages > 0 && state.page > state.pages {
                    state.page = state.pages;
                    state.list(effects);
                }
            } else {
                failure(state, event);
            }
        }
        "recent_runs" | "failed_steps" if ok && event["version"] == state.list_version => {
            let Some(row) = state.rows.iter_mut().find(|row| row["id"] == event["id"]) else {
                return;
            };
            let data = values(&value["data"]);
            if event["type"] == "recent_runs" {
                let Some(run) = relevant_run(row, data).filter(|r| r["state"] == "failed") else {
                    row["diagnosis"] = json!("");
                    return;
                };
                effects.push(request(&format!("deployments/{}/runs/{}/steps", enc(field(&row["id"])), enc(field(&run["id"]))), "GET", None,
                    json!({"type":"failed_steps","id":row["id"],"version":state.list_version,"fallback":run["error"]})));
            } else {
                let reason = data
                    .iter()
                    .find(|s| s["state"] == "failed" && !field(&s["error"]).trim().is_empty())
                    .map(|s| &s["error"])
                    .unwrap_or(&event["fallback"]);
                row["diagnosis"] = reason.clone();
            }
        }
        "new" => state.begin(None, effects),
        "port_hint" if event["version"] == state.form_version && state.dialog == "form" && state.form["proxy_mode"] != "manual" => {
            state.form["suggested_port"] = if ok { value["suggested_port"].clone() } else { Value::Null };
            if value["suggested_port"].as_u64().is_some_and(|p| p > 0) {
                state.form["local_proxy_port"] = value["suggested_port"].clone();
            }
        }
        "edit" => {
            if let Some(row) = state.row(text).filter(|row| editable(row)).cloned() {
                state.begin(Some(row), effects);
            }
        }
        "retry_reference" if state.dialog == "form" && state.references
            && event["version"].as_u64() == Some(state.form_version) => state.load_references(effects),
        "reference" if event["version"].as_u64() == Some(state.form_version) => {
            if event["status"] == 401 && state.dialog == "form" {
                effects.push(json!({"kind":"delay","milliseconds":5000,"event":{"type":"retry_reference","version":state.form_version}}));
                return;
            }
            state.references = false;
            if ok {
                state.cards = values(&value[0]["data"]).to_vec();
                state.nodes = values(&value[1]["data"]).to_vec();
                state.primary_access = value[1]["primary_host_access"].as_bool();
                state.weights = values(&value[2]["models"]).to_vec();
                if let Some(id) = value[1]["primary_node_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    && !state.nodes.iter().any(|node| node["id"] == id)
                {
                    effects.push(request(
                        &format!("nodes/{}", enc(id)),
                        "GET",
                        None,
                        json!({"type":"primary","version":state.form_version}),
                    ));
                } else {
                    references_ready(state, effects);
                }
            } else {
                failure(state, event);
            }
        }
        "primary" if event["version"].as_u64() == Some(state.form_version) => {
            if ok {
                state.nodes.insert(0, value.clone());
            }
            references_ready(state, effects);
        }
        "variants" if event["version"].as_u64() == Some(state.variant_version) => {
            if ok {
                state.variants = values(&value["data"]).to_vec();
                if state.variants.len() == 1 && field(&state.form["hub_source"]).is_empty() {
                    state.form["hub_source"] = state.variants[0]["source"].clone();
                }
            } else {
                failure(state, event);
            }
        }
        "form" if state.pending.is_empty() => match field_name {
            "card_id" => {
                state.form["card_id"] = value.clone();
                state.form["version"] = values(&state.card()["versions"])
                    .iter()
                    .find(|version| version["state"] == "available")
                    .map(|version| version["version"].clone())
                    .unwrap_or_default();
                state.selected_version(effects);
            }
            "version" => {
                state.form["version"] = value.clone();
                state.selected_version(effects);
            }
            "node_ids" => {
                state.form["node_ids"] = value.clone();
                state.limit_nodes();
            }
            "weight_override" => {
                state.form["weight_override"] = text
                    .split_once(':')
                    .filter(|(source, id)| !source.is_empty() && !id.is_empty())
                    .map(|(source, id)| json!({"source":source,"model_id":id}))
                    .unwrap_or_default();
            }
            _ => state.form[field_name] = value.clone(),
        },
        "stage-order" if state.pending.is_empty() => {
            let orders = &mut state.form["lifecycle_order"];
            if text.is_empty() {
                if let Some(map) = orders.as_object_mut() {
                    map.remove(field_name);
                }
            } else {
                orders[field_name] = value.clone();
            }
        }
        "load_images" if state.catalog != "loading" => {
            state.catalog = json!("loading");
            effects.push(request("scheduler:inference/images/catalog","GET",None,
                json!({"type":"image_choices","version":state.form_version})));
        }
        "image_choices" if event["version"] == state.form_version => {
            state.catalog = if ok && value["items"].is_array() {value["items"].clone()} else {json!("failed")};
        }
        "choose_image" if state.pending.is_empty() => {
            if let Ok(i) = field_name.parse::<usize>() {versions::choose(state,i,text);}
        }
        "config" if state.pending.is_empty() => state.form["configs"][field_name] = value.clone(),
        "save" if state.pending.is_empty() && !state.references => match state.payload() {
            Ok(body) => {
                state.pending = "save".into();
                state.error.clear();
                let (path, method) = if state.selected.is_empty() {
                    ("deployments".into(), "POST")
                } else {
                    (format!("deployments/{}", enc(&state.selected)), "PUT")
                };
                effects.push(request(
                    &path,
                    method,
                    Some(body),
                    json!({"type":"mutation","operation":"save"}),
                ));
            }
            Err(message) => state.error = message.into(),
        },
        "start" if state.pending.is_empty() => {
            if let Some(row) = state.row(text)
                && !active(row)
                && !missing_nodes(row)
            {
                deployment_action(state, "start", text, effects);
            }
        }
        "stop" | "force_stop" | "delete" if state.pending.is_empty() => {
            if let Some(row) = state.row(text) {
                let message = render::confirm(context, action, field(&row["name"]));
                effects.push(json!({"kind":"confirm","text":message,"event":{"type":"confirmed","operation":action,"deployment":text}}));
            }
        }
        "confirmed" if ok && state.pending.is_empty() => {
            deployment_action(
                state,
                field(&event["operation"]),
                field(&event["deployment"]),
                effects,
            );
        }
        "mutation" => {
            state.pending.clear();
            if ok {
                state.error.clear();
                state.notice = if event["operation"] == "save" {
                    "saved"
                } else {
                    "submitted"
                }
                .into();
                state.dialog.clear();
                state.form = Value::Null;
                state.list(effects);
            } else if event["code"] == 20751 && event["data"].is_object() {
                state.dialog = "resources".into();
                state.selected = field(&event["deployment"]).into();
                state.resource_error = event["data"].clone();
            } else {
                failure(state, event);
            }
        }
        "close" if state.pending.is_empty() => {
            state.error.clear();
            state.dialog.clear();
            state.form = Value::Null;
        }
        "detail" => effects
            .push(json!({"kind":"notify","name":"route","value":format!("/runs/{}",enc(text))})),
        "weights" => effects.push(json!({"kind":"notify","name":"weights"})),
        "images" => effects.push(json!({"kind":"notify","name":"images"})),
        _ => {}
    }
}

fn references_ready(state: &mut State, effects: &mut Vec<Value>) {
    let mut chosen = values(&state.form["node_ids"]).to_vec();
    let len = chosen.len();
    chosen.retain(|id| state.nodes.iter().any(|node| node["id"] == *id));
    if chosen.len() != len {
        state.notice = "missing_nodes".into();
    }
    state.form["node_ids"] = json!(chosen);
    state.limit_nodes();
    state.read_variants(effects);
}

fn deployment_action(state: &mut State, action: &str, id: &str, effects: &mut Vec<Value>) {
    let mut path = format!("deployments/{}", enc(id));
    let method = match action {
        "start" => {
            path.push_str("/start");
            "POST"
        }
        "stop" => {
            path.push_str("/stop");
            "POST"
        }
        "force_stop" => {
            path.push_str("/stop?force=true");
            "POST"
        }
        "delete" => "DELETE",
        _ => return,
    };
    state.pending = id.to_owned();
    state.error.clear();
    effects.push(request(
        &path,
        method,
        None,
        json!({"type":"mutation","operation":action,"deployment":id}),
    ));
}

pub(crate) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["event"]["type"] == "labels" {
        return json!([]);
    }
    let mut state = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let mut effects = Vec::new();
    change(&mut state, &input["event"], &input["context"], &mut effects);
    let html = render::page(&state, &input["context"]);
    json!({"html":html,"state":state,"effects":effects,"privateFields":{"serve-api-key":state.form["serve_api_key"]}})
}

pub(crate) fn diagnostic(html: &mut String, row: &Value, label: fn(&str, &str) -> String) {
    use crate::{escape_markup as esc, icons::icon};
    use std::fmt::Write;
    let detail = field(&row["diagnosis"]).trim();
    let error = if detail.is_empty() {
        field(&row["last_error"]).trim()
    } else {
        detail
    };
    let title = match field(&row["state"]) {
        "failed" => label("部署失败", "Deployment failed"),
        "degraded" => label("服务降级", "Service degraded"),
        _ if !error.is_empty() => label("最近错误", "Last error"),
        _ => return,
    };
    let reason = if error.is_empty() {
        label(
            "未返回错误摘要，请在部署详情中查看运行与步骤。",
            "No error summary returned. Check Runs and steps in deployment details.",
        )
    } else {
        esc(error)
    };
    write!(
        html,
        r#"<div class="deploy-reason" data-scroll="deployment-error:{}">{}<strong>{title}</strong><span>{reason}</span></div>"#,
        esc(field(&row["id"])),
        icon("alert")
    )
    .unwrap();
}

#[test]
fn failed_rows_display_escaped_errors_without_leaking_between_rows() {
    let input = json!({"context":{"locale":"zh-CN"},"event":{"type":"loaded","ok":true,"version":0,
        "value":{"data":[{"id":"a","state":"failed","last_error":"GPU <script> failed"},
                         {"id":"b","state":"running"},{"id":"c","state":"failed","last_error":" "}]}}});
    let view = update(&serde_json::to_vec(&input).unwrap());
    let html = field(&view["html"]);
    assert!(html.contains("GPU &lt;script&gt; failed"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("未返回错误摘要"));
    assert_eq!(html.matches("deployment-problem").count(), 2);
    for id in ["a", "c"] {
        assert!(html.contains(&format!(r#"data-scroll="deployment-error:{id}""#)));
    }
}

#[test]
fn cleanup_retains_start_failure_only_until_retry() {
    let row = json!({"id":"d","state":"stopped","updated_at":"t"});
    let mut runs = vec![
        json!({"kind":"stop","trigger":"auto","state":"succeeded","id":"stop"}),
        json!({"kind":"start","state":"failed","id":"start","error":"Activity failed"}),
    ];
    let mut state = State::default();
    let mut effects = Vec::new();
    change(
        &mut state,
        &json!({"type":"loaded","version":0,"ok":true,"value":{"data":[row]}}),
        &Value::Null,
        &mut effects,
    );
    for data in [
        json!(runs),
        json!([{"state":"failed","error":"exit=42 <missing>"}]),
    ] {
        let mut event = effects.pop().unwrap()["event"].clone();
        event["ok"] = json!(true);
        event["value"] = json!({"data":data});
        change(&mut state, &event, &Value::Null, &mut effects);
    }
    assert!(render::page(&state, &Value::Null).contains("exit=42 &lt;missing&gt;"));
    runs[0]["trigger"] = json!("manual");
    assert_eq!(relevant_run(&row, &runs).unwrap()["id"], "stop");
    change(
        &mut state,
        &json!({"type":"loaded","version":0,"ok":true,"value":{"data":[{"id":"d","state":"running"}]}}),
        &Value::Null,
        &mut effects,
    );
    assert!(!render::page(&state, &Value::Null).contains("exit=42"));
}

#[test]
fn registration_defaults_on_and_respects_saved_opt_out() {
    let mut state = State::default();
    for (row, expected) in [(None, true), (Some(json!({})), true), (Some(json!({"register_gateway":false})), false)] {
        state.begin(row, &mut Vec::new());
        assert_eq!(state.form["register_gateway"], expected);
    }
}

#[test]
fn deployment_stage_order_overrides_round_trip() {
    let mut state = State::default();
    state.dialog = "form".into();
    state.cards = vec![json!({"model_id":"demo","versions":[{"version":"1","manifest_json":
        json!({"lifecycle":{"pre-start":"pre-start.sh","start":"start.sh"},
               "lifecycle-order":{"start":"worker-first"}}).to_string()}]})];
    state.form = json!({"name":"demo","node_ids":["a","b"],"head_node_id":"a","card_id":"demo",
        "version":"1","image_overrides_text":"[]","extra_environment_text":"{}","configs":{}});
    let mut effects = Vec::new();
    for order in ["parallel", ""] {
        change(&mut state, &json!({"type":"stage-order","action":"pre-start","value":order}),
            &Value::Null, &mut effects);
        state.form["register_gateway"] = json!(order.is_empty());
        let body = state.payload().unwrap();
        assert_eq!(body["register_gateway"], order.is_empty());
        let html = render::page(&state, &json!({"locale":"en"}));
        assert!(html.contains("pre-start") && html.contains("parallel"));
        assert!(!html.contains("data-operation=\"teardown-env\""));
        if order.is_empty() {
            assert_eq!(body["lifecycle_order"], json!({}));
        } else {
            assert_eq!(body["lifecycle_order"], json!({"pre-start":"parallel"}));
        }
    }
}

#[test]
fn automatic_proxy_preview_respects_manual_input() {
    let mut state = State::default();
    let mut effects = Vec::new();
    state.begin(None, &mut effects);
    assert!(effects.iter().any(|e| e["path"].as_str().unwrap_or("").contains("suggest_port=true")));
    let hint = json!({"type":"port_hint","ok":true,"version":state.form_version,"value":{"suggested_port":62002}});
    change(&mut state, &hint, &Value::Null, &mut effects);
    assert_eq!(state.form["local_proxy_port"], 62002);
    state.form["proxy_mode"] = json!("manual");
    state.form["local_proxy_port"] = json!("62019");
    change(&mut state, &hint, &Value::Null, &mut effects);
    assert_eq!(state.form["local_proxy_port"], "62019");
    let html = render::page(&state, &json!({"locale":"en"}));
    assert!(html.contains(r#"pattern="620[01][0-9]""#));
}

#[test]
fn session_recovery_keeps_draft_and_does_not_repeat_mutations() {
    let mut state = State::default();
    let mut effects = vec![];
    state.list(&mut effects);
    let before = json!({"name":"unfinished","configs":{"slots":"16"}});
    state.form = before.clone();
    state.dialog = "form".into();
    effects.clear();
    for event in [
        json!({"type":"loaded","version":1,"ok":false,"status":401,"message":"VOS authentication required"}),
        json!({"type":"poll"}),
    ] {
        change(&mut state, &event, &Value::Null, &mut effects);
    }
    assert!(effects.is_empty() && state.error.is_empty() && !state.reading);
    assert_eq!(state.form, before);
    failure(&mut state, &json!({"type":"mutation","status":401}));
    assert_eq!(state.error, "session_write");
    assert!(effects.is_empty());
}
