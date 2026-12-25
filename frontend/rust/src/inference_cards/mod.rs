mod render;

use crate::{encode_path_segment as enc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    cards: Vec<Value>,
    sources: Vec<Value>,
    statistics: Value,
    form: Value,
    query: String,
    sort: String,
    family: String,
    origin: String,
    registered: bool,
    source: String,
    modal: String,
    active_card: String,
    active_version: String,
    editing_source: String,
    manifest: String,
    manifest_title: String,
    notice: String,
    error: String,
    legacy_server: String,
    page: u64,
    pages: u64,
    size: u64,
    total: u64,
    revision: u64,
    query_revision: u64,
    manifest_revision: u64,
    loading: bool,
    busy: bool,
    progress: Option<u8>,
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn request(path: &str, method: &str, body: Option<Value>, event: Value) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}
fn sources(effects: &mut Vec<Value>) {
    effects.push(request(
        "plaza/sources",
        "GET",
        None,
        json!({"type":"sources"}),
    ));
}

impl State {
    fn page(&self) -> u64 {
        self.page.max(1)
    }
    fn size(&self) -> u64 {
        if self.size == 0 { 20 } else { self.size }
    }
    fn card_id(card: &Value, remote: bool) -> &str {
        field(&card[if remote { "id" } else { "model_id" }])
    }
    fn current(&self, remote: bool) -> &Value {
        self.cards
            .iter()
            .find(|card| Self::card_id(card, remote) == self.active_card)
            .unwrap_or(&Value::Null)
    }
    fn load(&mut self, remote: bool, refresh: bool, effects: &mut Vec<Value>) {
        self.revision += 1;
        self.error.clear();
        if remote && self.source.is_empty() {
            self.cards.clear();
            self.loading = false;
            self.total = 0;
            return;
        }
        self.loading = true;
        let tail = format!(
            "page_num={}&page_size={}&keyword={}",
            self.page(),
            self.size(),
            enc(self.query.trim())
        );
        let path = if remote {
            format!(
                "plaza/sources/{}/cards?{tail}&registered_only={}&refresh={refresh}",
                enc(&self.source),
                self.registered
            )
        } else {
            format!(
                "plaza/models?{tail}&family={}&source={}&sort={}",
                enc(&self.family),
                enc(&self.origin),
                enc(&self.sort)
            )
        };
        effects.push(request(
            &path,
            "GET",
            None,
            json!({"type":"cards","revision":self.revision}),
        ));
    }
    fn failure(&mut self, event: &Value) {
        self.error = event["message"].as_str().unwrap_or("request_failed").into();
    }
    fn mutate(
        &mut self,
        path: &str,
        method: &str,
        body: Option<Value>,
        action: &str,
        effects: &mut Vec<Value>,
    ) {
        self.busy = true;
        self.error.clear();
        effects.push(request(
            path,
            method,
            body,
            json!({"type":"mutated","operation":action}),
        ));
    }
    fn source_form(&mut self, source: Option<Value>) {
        self.error.clear();
        self.modal = "source".into();
        self.editing_source = source
            .as_ref()
            .map(|source| field(&source["id"]).to_owned())
            .unwrap_or_default();
        self.form = source.unwrap_or_else(|| json!({"name":"","base_url":"","enabled":true}));
    }
}

fn change(state: &mut State, event: &Value, context: &Value, effects: &mut Vec<Value>) {
    let remote = context["operation"] == "inference_plaza";
    let action = field(&event["type"]);
    let value = &event["value"];
    let arg = field(value);
    let kind = field(&event["action"]);
    let ok = event["ok"] == true;
    match action {
        "library" if !state.busy && matches!(arg, "/plaza" | "/cards") => {
            effects.push(json!({"kind":"notify","name":"route","value":arg}));
        }
        "load" if remote => {
            state.loading = true;
            sources(effects);
        }
        "refresh" if remote && state.source.is_empty() => sources(effects),
        // The workspace owns the recovery notice and retries these reads
        // after health succeeds. Do not persist a transient error on the card.
        "sources" if event["status"] == 401 => state.loading = false,
        "cards" if event["status"] == 401 => {
            if event["revision"].as_u64() == Some(state.revision) {
                state.loading = false;
            }
        }
        "load" | "refresh" => state.load(remote, action == "refresh", effects),
        "sources" => {
            state.loading = false;
            if ok {
                state.sources = list(&value["data"]).to_vec();
                if state.source.is_empty()
                    || !state.sources.iter().any(|row| row["id"] == state.source && row["enabled"] != false)
                {
                    state.source = state
                        .sources
                        .iter().find(|row| row["enabled"] != false)
                        .map(|row| field(&row["id"]).to_owned())
                        .unwrap_or_default();
                }
                state.load(remote, false, effects);
            } else {
                state.failure(event);
            }
        }
        "cards" if event["revision"].as_u64() == Some(state.revision) => {
            state.loading = false;
            if ok {
                state.cards = list(&value["data"]).to_vec();
                state.statistics = value["stats"].clone();
                state.legacy_server = field(&value["plaza_server"]).into();
                state.pages = value["pages"].as_u64().unwrap_or_default();
                state.total = value["total"].as_u64().unwrap_or_default();
                if state.modal == "versions" && state.current(remote).is_null() {
                    state.modal.clear();
                }
                if state.pages > 0 && state.page > state.pages {
                    state.page = state.pages;
                    state.load(remote, false, effects);
                }
            } else if remote && event["code"] == 20713 {
                state.error = "catalog_unavailable".into();
            } else {
                state.failure(event);
            }
        }
        "source_select" if state.sources.iter().any(|source| source["id"] == arg) => {
            if !state.sources.iter().any(|row| row["id"] == arg && row["enabled"] != false) {
                return;
            }
            state.cards.clear();
            state.statistics = Value::Null;
            state.source = arg.into();
            state.modal.clear();
            state.page = 1;
            state.load(remote, true, effects);
        }
        "search" => {
            state.query = arg.into();
            state.query_revision += 1;
            effects.push(json!({"kind":"delay","milliseconds":300,"event":{"type":"search_ready","revision":state.query_revision}}));
        }
        "search_ready" if event["revision"].as_u64() == Some(state.query_revision) => {
            state.page = 1;
            state.load(remote, false, effects);
        }
        "filter" => {
            match kind {
                "source" => state.origin = arg.into(),
                "sort" => state.sort = arg.into(),
                "family" => state.family = arg.into(),
                "size" => state.size = arg.parse().unwrap_or(20),
                "registered" => state.registered = *value == true,
                _ => return,
            }
            state.page = 1;
            state.load(remote, false, effects);
        }
        "page" => {
            state.page = arg.parse::<u64>().unwrap_or(1).clamp(1, state.pages.max(1));
            state.load(remote, false, effects);
        }
        "manage" | "upload" if !state.busy => {
            state.error.clear();
            state.modal = action.into();
            state.progress = None;
            if action == "upload" {
                effects.push(json!({"kind":"clear_file","slot":"card_archive"}));
            }
        }
        "source_new" if !state.busy => state.source_form(None),
        "source_edit" if !state.busy => {
            if let Some(source) = state
                .sources
                .iter()
                .find(|source| source["id"] == arg)
                .cloned()
            {
                state.source_form(Some(source));
            }
        }
        "archive" if !state.busy => state.form["archive"] = value.clone(),
        "upload_submit" if !state.busy && state.form["archive"].is_object() => {
            state.busy = true;
            state.error.clear();
            state.progress = Some(0);
            effects.push(json!({"kind":"upload","path":"plaza/models/upload","field":"file","slot":"card_archive","fields":{},
                "event":{"type":"mutated","operation":"upload"},"progress_event":{"type":"upload_progress"}}));
        }
        "upload_progress" => {
            state.progress = value.as_u64().and_then(|value| u8::try_from(value).ok())
        }
        "form" if !state.busy => state.form[kind] = value.clone(),
        "source_save" if !state.busy => {
            let name = field(&state.form["name"]).trim();
            let url = field(&state.form["base_url"]).trim();
            if name.is_empty() || !url.starts_with("http://") && !url.starts_with("https://") {
                state.error = "source_invalid".into();
                return;
            }
            let body = json!({"name":name,"base_url":url,"enabled":state.form["enabled"]==true});
            let (path, method) = if state.editing_source.is_empty() {
                ("plaza/sources".into(), "POST")
            } else {
                (
                    format!("plaza/sources/{}", enc(&state.editing_source)),
                    "PUT",
                )
            };
            state.mutate(&path, method, Some(body), "source_save", effects);
        }
        "versions" if !state.busy => {
            state.active_card = arg.into();
            if let Some(version) = list(&state.current(remote)["versions"])
                .iter()
                .find(|version| version["registered"] != true)
                .or_else(|| list(&state.current(remote)["versions"]).first())
            {
                state.active_version = field(&version["version"]).into();
                state.modal = "versions".into();
                state.error.clear();
            }
        }
        "version" => state.active_version = arg.into(),
        "manifest" if !state.busy => {
            let version = list(&state.current(remote)["versions"])
                .iter()
                .find(|version| version["version"] == arg)
                .cloned()
                .unwrap_or_default();
            state.manifest_title = format!("{}@{}", state.active_card, arg);
            state.modal = "manifest".into();
            state.manifest = field(&version["manifest_json"]).into();
            if remote && !field(&version["manifest"]).is_empty() {
                state.manifest_revision += 1;
                let path = format!(
                    "plaza/sources/{}/manifest?path={}",
                    enc(&state.source),
                    enc(field(&version["manifest"]))
                );
                effects.push(request(
                    &path,
                    "GET",
                    None,
                    json!({"type":"manifest_read","revision":state.manifest_revision}),
                ));
            }
        }
        "manifest_read" if ok && event["revision"].as_u64() == Some(state.manifest_revision) => {
            state.manifest = field(&value["manifest"]).into()
        }
        "manifest_read" if !ok => state.failure(event),
        "copy_manifest" if !state.manifest.is_empty() => {
            effects.push(json!({"kind":"copy","text":state.manifest,"event":{"type":"copied"}}))
        }
        "register" if !state.busy && remote => {
            if list(&state.current(remote)["versions"])
                .iter()
                .any(|version| {
                    version["version"] == state.active_version && version["registered"] != true
                })
            {
                let body = json!({"source_id":state.source,"model_id":state.active_card,"version":state.active_version});
                state.mutate("plaza/models", "POST", Some(body), "register", effects);
            }
        }
        "delete_source" | "delete_card" if !state.busy => {
            let prompt = if field(&context["locale"]).starts_with("zh") {
                "确认删除？"
            } else {
                "Confirm removal?"
            };
            effects.push(json!({"kind":"confirm","text":prompt,"event":{"type":"confirmed","id":arg,"operation":action}}));
        }
        "confirmed" if ok && !state.busy => {
            let id = enc(field(&event["id"]));
            let operation = field(&event["operation"]);
            let path = if operation == "delete_source" {
                format!("plaza/sources/{id}")
            } else {
                format!("plaza/models/{id}")
            };
            state.mutate(&path, "DELETE", None, operation, effects);
        }
        "mutated" => {
            state.busy = false;
            state.progress = None;
            if ok {
                state.notice = field(&event["operation"]).into();
                match field(&event["operation"]) {
                    "source_save" => {
                        if state.editing_source.is_empty() {
                            state.source = field(&value["id"]).into();
                        }
                        state.modal = "manage".into();
                        sources(effects);
                    }
                    "delete_source" => sources(effects),
                    "delete_card" => state.load(remote, false, effects),
                    _ => {
                        state.modal.clear();
                        state.form = Value::Null;
                        state.load(remote, remote, effects);
                    }
                }
            } else {
                state.failure(event);
            }
        }
        "close" if !state.busy => {
            state.modal = match state.modal.as_str() {
                "manifest" => "versions",
                "source" => "manage",
                _ => "",
            }
            .into();
            state.error.clear();
        }
        _ => {}
    }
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
    json!({"html":html,"state":state,"effects":effects})
}

#[test]
fn session_recovery_reloads_sources_without_discarding_filters() {
    let mut state = State::default();
    state.query = "Qwen".into();
    let mut effects = Vec::new();
    let context = json!({"operation":"inference_plaza"});
    change(&mut state, &json!({"type":"sources","status":401}), &context, &mut effects);
    assert!(state.error.is_empty());
    change(&mut state, &json!({"type":"refresh"}), &context, &mut effects);
    assert_eq!(effects[0]["path"], "plaza/sources");
    assert_eq!(state.query, "Qwen");
    change(&mut state, &json!({"type":"cards","revision":0,"status":401}), &context, &mut effects);
    assert!(state.error.is_empty());
    change(&mut state, &json!({"type":"cards","revision":0,"status":403,"message":"forbidden"}), &context, &mut effects);
    assert_eq!(state.error, "forbidden");
}

#[test]
fn online_library_distinguishes_no_cards_from_unreachable_and_preserves_local_access() {
    let context = json!({"operation":"inference_plaza", "locale":"zh-CN"});
    let mut effects = Vec::new();
    let mut state = State::default();
    change(&mut state, &json!({"type":"sources","ok":true,"value":{"data":[
        {"id":"disabled","enabled":false},{"id":"live","enabled":true}
    ]}}), &context, &mut effects);
    assert_eq!(state.source, "live");
    change(&mut state, &json!({"type":"cards","revision":1,"ok":false,"code":20713}), &context, &mut effects);
    let unavailable = render::page(&state, &context);
    assert!(unavailable.contains("无法连接在线仓库"));
    assert!(!unavailable.contains("此仓库尚未发布卡片"));
    change(&mut state, &json!({"type":"refresh"}), &context, &mut effects);
    change(&mut state, &json!({"type":"cards","revision":2,"ok":true,"value":{"data":[]}}), &context, &mut effects);
    assert!(render::page(&state, &context).contains("此仓库尚未发布卡片"));
    change(&mut state, &json!({"type":"library","value":"/cards"}), &context, &mut effects);
    assert_eq!(effects.last().unwrap()["value"], "/cards");
}
