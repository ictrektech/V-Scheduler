use crate::{escape_markup, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write};

const CONFIG: &str = "/api/v1/auto-routing";
const CANDIDATES: &str = "/api/v1/auto-routing/candidates";
const DOMAINS: &str = "/api/v1/model-domains";
const POLICIES: &[(&str, &str)] = &[
    ("balanced", "均衡"),
    ("fast", "速度"),
    ("quality", "质量"),
    ("economy", "省成本"),
];
const TIERS: &[(&str, &str)] = &[
    ("simple", "simple"),
    ("standard", "standard"),
    ("complex", "complex"),
];
const TASKS: &[(&str, &str)] = &[
    ("general", "通用对话"),
    ("code", "编程"),
    ("translation", "翻译"),
    ("summary", "总结"),
    ("reasoning", "推理"),
];
const CLASSIFIERS: &[(&str, &str)] = &[
    ("rules", "本地规则"),
    ("request_type", "按请求类型"),
    ("context_size", "按上下文大小"),
    ("llm", "聊天模型分类器（本地／云端）"),
    ("jev", "Jev 可选分类器"),
    (
        "systemone",
        "结构化决策分类器（OpenAI Decisions／System One）",
    ),
];
const CAPABILITIES: &[(&str, &str)] = &[
    ("chat/vision", "图片理解"),
    ("chat/tools", "工具调用"),
    ("chat/reasoning", "推理"),
    ("completions", "文本补全"),
    ("responses", "Responses"),
    ("responses/compact", "Responses 上下文压缩"),
    ("embeddings", "文本向量"),
    ("rerank", "重排序"),
    ("ocr", "文字识别（OCR）"),
    ("images/generations", "图片生成"),
    ("images/edits", "图片编辑"),
    ("images/variations", "图片变体"),
    ("videos/generations", "视频生成"),
    ("audio/speech", "语音合成"),
    ("audio/transcriptions", "语音转写"),
    ("audio/translations", "语音翻译"),
    ("audio/music/generations", "音乐生成"),
    ("audio/streaming/transcriptions", "流式语音转写（HTTP）"),
    ("audio/streaming/ws", "流式语音转写（WebSocket）"),
    ("audio/speakers/identify", "说话人识别"),
    ("audio/speakers/verify", "声纹验证"),
    ("audio/voices", "语音音色列表"),
    ("audio/speakers", "声纹库列表"),
    ("moderations", "内容审核"),
    ("ml/video/structure", "视频结构化"),
    ("ml/predictions/image_embedding", "图像向量"),
    ("ml/predictions/face_recognition", "人脸识别"),
    ("ml/predictions/person_reid", "行人重识别"),
    ("ml/predictions/ocr", "ML Server OCR"),
    ("systemone", "System One"),
    ("decisions", "OpenAI Decisions"),
];
const SAMPLE: &str = r#"{
  "model": "auto",
  "messages": [
    {
      "role": "user",
      "content": "请总结这段文字：模型路由根据任务需求选择模型，本地计算仍需资源许可。"
    }
  ],
  "max_tokens": 256
}"#;

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct State {
    config: Value,
    saved: Value,
    catalog: Value,
    routes: Value,
    domains: Value,
    pending: Option<Pending>,
    busy: bool,
    running: bool,
    error: String,
    error_key: String,
    notice: bool,
    capability: String,
    search: String,
    domain_name: String,
    decision: Value,
    request: String,
    policy: String,
    request_type: String,
    session: String,
    stream: bool,
    local_only: bool,
    actual_model: Option<String>,
    output: String,
}

#[derive(Deserialize, Serialize, Default)]
struct Pending {
    config: Option<Value>,
    discovery: Option<Value>,
    failed: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            config: Value::Null,
            saved: Value::Null,
            catalog: json!([]),
            routes: json!([]),
            domains: json!([]),
            pending: None,
            busy: false,
            running: false,
            error: String::new(),
            error_key: String::new(),
            notice: false,
            capability: "chat".into(),
            search: String::new(),
            domain_name: String::new(),
            decision: Value::Null,
            request: SAMPLE.into(),
            policy: "balanced".into(),
            request_type: String::new(),
            session: String::new(),
            stream: false,
            local_only: false,
            actual_model: None,
            output: String::new(),
        }
    }
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn selected<'a>(config: &'a Value, capability: &str) -> &'a Value {
    if capability == "chat" {
        &config["candidates"]
    } else {
        &config["capability_candidates"][capability]
    }
}

fn selected_mut<'a>(config: &'a mut Value, capability: &str) -> &'a mut Vec<Value> {
    let value = if capability == "chat" {
        &mut config["candidates"]
    } else {
        &mut config["capability_candidates"][capability]
    };
    if value.is_null() {
        *value = json!([]);
    }
    value.as_array_mut().unwrap()
}

fn model_id(qualified: &Value, upstream: &Value) -> String {
    json!([qualified, upstream]).to_string()
}

fn is_target(model: &Value, selected: &Value) -> bool {
    model["qualified"] == selected["model"] && model["upstream_id"] == selected["upstream_id"]
}

fn label_pair<'a>(choices: &'a [(&'a str, &'a str)], key: &'a str) -> &'a str {
    choices
        .iter()
        .find_map(|(id, name)| (*id == key).then_some(*name))
        .unwrap_or(key)
}

fn get(path: &str, event: &str) -> Value {
    json!({"kind":"request","path":path,"event":{"type":event}})
}

fn mutate(path: &str, method: &str, payload: Value, event: &str) -> Value {
    json!({"kind":"request","path":path,"method":method,"body":payload,"event":{"type":event}})
}

fn signal(name: &str, value: Value) -> Value {
    json!({"kind":"notify","name":name,"value":value})
}

impl State {
    fn dirty(&self) -> bool {
        !self.config.is_null() && self.config != self.saved
    }

    fn model_label<'a>(&'a self, qualified: &'a str, upstream: &str) -> &'a str {
        array(&self.catalog)
            .iter()
            .find(|model| {
                model["qualified"] == qualified
                    && (upstream.is_empty() || model["upstream_id"] == upstream)
            })
            .and_then(|model| model["name"].as_str().filter(|name| !name.is_empty()))
            .unwrap_or(qualified)
    }

    fn visible_models(&self) -> impl Iterator<Item = &Value> {
        let search = self.search.to_lowercase();
        array(&self.catalog).iter().filter(move |model| {
            let capable = if self.capability == "chat" {
                array(&model["auto_endpoints"])
                    .iter()
                    .any(|endpoint| matches!(field(endpoint), "chat_completions" | "messages"))
            } else {
                array(&model["auto_capabilities"])
                    .iter()
                    .any(|capability| capability == &self.capability)
            };
            capable
                && model["virtual"] != true
                && [
                    field(&model["name"]),
                    field(&model["qualified"]),
                    field(&model["upstream_name"]),
                ]
                .join(" ")
                .to_lowercase()
                .contains(&search)
        })
    }

    fn loading(&mut self, action: &str, event: &Value, effects: &mut Vec<Value>) {
        if action == "load" || action == "refresh" {
            if !self.busy && !self.running && !self.dirty() {
                self.error.clear();
                self.error_key.clear();
                self.busy = true;
                self.pending = Some(Pending::default());
                effects.push(get(CONFIG, "config-loaded"));
                effects.push(get(CANDIDATES, "catalog-loaded"));
            }
            return;
        }
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        let ok = event["ok"] == true;
        if !ok {
            pending.failed = true;
            self.error = field(&event["message"]).to_owned();
        }
        if action == "config-loaded" {
            pending.config = Some(event["value"].clone());
        } else {
            pending.discovery = Some(event["value"].clone());
        }
        if pending.config.is_some() && pending.discovery.is_some() {
            let pending = self.pending.take().unwrap();
            self.busy = false;
            if !pending.failed {
                let mut config = pending.config.unwrap();
                let discovery = pending.discovery.unwrap();
                if config["domains"].is_null() {
                    config["domains"] = json!(["general"]);
                }
                if config["capability_candidates"].is_null() {
                    config["capability_candidates"] = json!({});
                }
                self.policy = field(&config["policy"]).to_owned();
                self.saved = config.clone();
                self.config = config;
                self.catalog = discovery["models"].clone();
                self.routes = discovery["capability_routes"].clone();
                self.domains = discovery["domain_catalog"].clone();
                self.decision = Value::Null;
                self.notice = false;
            }
        }
    }

    fn toggle_target(&mut self, key: &str, add: bool) {
        let selected = selected_mut(&mut self.config, &self.capability);
        if let Some(index) = selected
            .iter()
            .position(|target| model_id(&target["model"], &target["upstream_id"]) == key)
        {
            selected.remove(index);
            return;
        }
        if !add {
            return;
        }
        let Some(model) = array(&self.catalog)
            .iter()
            .find(|m| model_id(&m["qualified"], &m["upstream_id"]) == key)
        else {
            return;
        };
        let target = if self.capability == "chat" {
            json!({"model":model["qualified"],"upstream_id":model["upstream_id"],"tier":"standard","tasks":[],
                    "context_tokens":32768,"max_output_tokens":4096,"image_tokens":null,"input_price":null,
                    "output_price":null,"cold_start_ms":10000})
        } else {
            json!({"model":model["qualified"],"upstream_id":model["upstream_id"]})
        };
        selected.push(target);
    }

    fn start_run(&mut self, actual: bool) -> Option<Value> {
        if self.running || self.busy || self.dirty() || self.config.is_null() {
            return None;
        }
        self.error.clear();
        self.error_key.clear();
        self.actual_model = None;
        self.output.clear();
        let Ok(Value::Object(mut body)) = serde_json::from_str::<Value>(&self.request) else {
            self.error_key = "请输入有效的 Chat Completions JSON。".into();
            return None;
        };
        self.running = true;
        body.insert("model".into(), json!("auto"));
        body.insert("stream".into(), json!(actual && self.stream));
        let mut headers = BTreeMap::from([
            ("Content-Type", "application/json".to_owned()),
            ("X-VScheduler-Auto-Policy", self.policy.clone()),
            ("X-VScheduler-Auto-Local-Only", self.local_only.to_string()),
            ("X-VScheduler-Queue-Wait-Seconds", "120".to_owned()),
        ]);
        if !self.session.is_empty() {
            headers.insert("X-VScheduler-Session-ID", self.session.clone());
        }
        if self.config["classifier"] == "request_type" && !self.request_type.is_empty() {
            headers.insert("X-VScheduler-Auto-Task", self.request_type.clone());
        }
        Some(signal(
            "run",
            json!({"actual":actual,"stream":actual && self.stream,
            "path":if actual {"/v1/chat/completions"} else {"/api/v1/auto-routing/test"},
            "headers":headers,"body":body}),
        ))
    }
}

fn edit_target(state: &mut State, event: &Value) {
    let key = field(&event["action"]);
    let value = &event["value"];
    let image = field(&event["image"]);
    let valid = if state.capability == "chat" {
        matches!(
            key,
            "tier"
                | "context_tokens"
                | "max_output_tokens"
                | "image_tokens"
                | "input_price"
                | "output_price"
                | "cold_start_ms"
                | "tasks"
        )
    } else {
        state.capability == "chat/vision" && key == "image_tokens"
    };
    if !valid {
        return;
    }
    let target = selected_mut(&mut state.config, &state.capability)
        .iter_mut()
        .find(|target| model_id(&target["model"], &target["upstream_id"]) == image);
    if let Some(target) = target {
        target[key] = if key == "tasks" {
            json!(
                field(value)
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>()
            )
        } else {
            value.clone()
        };
    }
}

fn update_state(state: &mut State, event: &Value, effects: &mut Vec<Value>) {
    let action = field(&event["type"]);
    let value = &event["value"];
    match action {
        "load" | "refresh" | "config-loaded" | "catalog-loaded" => {
            state.loading(action, event, effects)
        }
        "search" => state.search = field(value).to_owned(),
        "capability" => {
            state.capability = field(value).to_owned();
            state.search.clear();
        }
        "request" => state.request = field(value).to_owned(),
        "policy" => state.policy = field(value).to_owned(),
        "request-type" => state.request_type = field(value).to_owned(),
        "session" => state.session = field(value).to_owned(),
        "stream" => state.stream = value == true,
        "local-only" => state.local_only = value == true,
        "domain-name" => state.domain_name = field(value).to_owned(),
        "toggle-target" | "remove-target" if !state.config.is_null() => {
            state.toggle_target(field(value), action == "toggle-target");
        }
        "target" if !state.config.is_null() => edit_target(state, event),
        "config" if !state.config.is_null() => {
            let key = field(&event["action"]);
            if matches!(
                key,
                "allow_cloud"
                    | "allow_cloud_classifier"
                    | "policy"
                    | "classifier"
                    | "classifier_timeout_ms"
                    | "context_simple_max_tokens"
                    | "context_standard_max_tokens"
            ) {
                state.config[key] = value.clone();
            }
        }
        "type-tier" if !state.config.is_null() => {
            state.config["request_type_tiers"][field(&event["action"])] = value.clone();
        }
        "classifier-choice" if !state.config.is_null() => {
            if let Ok([model, upstream]) = serde_json::from_str::<[String; 2]>(field(value)) {
                state.config["jev_model"] = json!(model);
                state.config["jev_upstream_id"] = json!(upstream);
            }
        }
        "domain-toggle" if !state.config.is_null() => {
            if let Some(domains) = state.config["domains"].as_array_mut() {
                if domains.contains(value) {
                    domains.retain(|current| current != value);
                } else {
                    domains.push(value.clone());
                }
            }
        }
        "domain-add" if !state.busy && !state.running && !state.domain_name.trim().is_empty() => {
            state.busy = true;
            state.error.clear();
            state.error_key.clear();
            effects.push(mutate(
                DOMAINS,
                "POST",
                json!({"name":state.domain_name.trim()}),
                "domain-added",
            ));
        }
        "domain-added" if event["ok"] == true => {
            effects.push(json!({"kind":"request","path":DOMAINS,
                "event":{"type":"domains-reloaded","id":value["domain"]["id"]}}));
        }
        "domains-reloaded" if event["ok"] == true => {
            state.busy = false;
            state.domains = value["domains"].clone();
            if let Some(domains) = state.config["domains"].as_array_mut()
                && !event["id"].is_null()
                && !domains.contains(&event["id"])
            {
                domains.push(event["id"].clone());
            }
            state.domain_name.clear();
        }
        "save" if !state.config.is_null() && !state.busy && !state.running && state.dirty() => {
            state.busy = true;
            state.notice = false;
            state.error.clear();
            state.error_key.clear();
            effects.push(mutate(CONFIG, "PUT", state.config.clone(), "saved"));
        }
        "saved" if event["ok"] == true => {
            state.busy = false;
            state.config = value.clone();
            state.saved = value.clone();
            state.notice = true;
            state.decision = Value::Null;
        }
        "save-failed" | "saved" | "domain-added" | "domains-reloaded" => {
            state.busy = false;
            state.error = field(&event["message"]).to_owned();
        }
        "key" => effects.push(signal("model-key", json!("auto/auto"))),
        "test" | "actual" => effects.extend(state.start_run(action == "actual")),
        "abort" if state.running => effects.push(signal("abort", Value::Null)),
        "actual-start" => state.actual_model = Some(field(value).to_owned()),
        "actual-fragment" => state.output.push_str(field(value)),
        "decision" => state.decision = value.clone(),
        "run-failed" => state.error = field(value).to_owned(),
        "run-end" => state.running = false,
        _ => {}
    }
}

struct View<'a> {
    state: &'a State,
    labels: &'a Value,
}

impl<'a> View<'a> {
    fn label(&self, key: &str) -> String {
        escape_markup(self.labels[key].as_str().unwrap_or(key))
    }

    fn paragraph(&self, html: &mut String, key: &str) {
        write!(html, "<p>{}</p>", self.label(key)).unwrap();
    }

    fn button(&self, html: &mut String, text: &str, action: &str, disabled: bool, quiet: bool) {
        let class = if quiet { r#" class="quiet""# } else { "" };
        let disabled = if disabled { " disabled" } else { "" };
        write!(html,r#"<button type="button" data-action="{action}" data-focus="{action}"{class}{disabled}>{}</button>"#,self.label(text)).unwrap();
    }

    fn option(&self, html: &mut String, value: &str, text: &str, current: &str) {
        let selected = if value == current { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{}"{selected}>{}</option>"#,
            escape_markup(value),
            self.label(text)
        )
        .unwrap();
    }

    fn input(
        &self,
        html: &mut String,
        text: &str,
        action: &str,
        key: &str,
        value: &Value,
        attributes: &str,
    ) {
        let displayed = match value {
            Value::Null => String::new(),
            Value::String(text) => escape_markup(text),
            raw => escape_markup(&raw.to_string()),
        };
        write!(html,r#"<label>{}<input data-action="{action}" data-operation="{key}" data-focus="{action}:{key}" value="{displayed}" {attributes}></label>"#,self.label(text)).unwrap();
    }

    fn checkbox(&self, html: &mut String, text: &str, action: &str, key: &str, checked: bool) {
        let checked = if checked { " checked" } else { "" };
        write!(html,r#"<label class="check"><input type="checkbox" data-action="{action}" data-operation="{key}" data-focus="{action}:{key}"{checked}>{}</label>"#,self.label(text)).unwrap();
    }

    fn choices(
        &self,
        html: &mut String,
        text: &str,
        action: &str,
        key: &str,
        current: &str,
        choices: &[(&str, &str)],
    ) {
        let label = self.label(text);
        write!(html,r#"<label>{label}<select data-action="{action}" data-operation="{key}" data-focus="{action}:{key}" aria-label="{label}">"#).unwrap();
        for (id, text) in choices {
            self.option(html, id, text, current);
        }
        html.push_str("</select></label>");
    }

    fn chat_settings(&self, html: &mut String) {
        let state = self.state;
        let config = &state.config;
        let classifier = field(&config["classifier"]);
        html.push_str(r#"<div class="auto-settings">"#);
        self.choices(
            html,
            "默认策略",
            "config",
            "policy",
            field(&config["policy"]),
            POLICIES,
        );
        self.choices(
            html,
            "路由方式",
            "config",
            "classifier",
            classifier,
            CLASSIFIERS,
        );
        html.push_str("</div>");
        write!(
            html,
            r#"<fieldset><legend>{}</legend><div class="auto-settings">"#,
            self.label("适用领域（可多选）")
        )
        .unwrap();
        for domain in array(&state.domains) {
            let checked = if array(&config["domains"]).contains(&domain["id"]) {
                " checked"
            } else {
                ""
            };
            let id = escape_markup(field(&domain["id"]));
            write!(html,r#"<label class="check"><input type="checkbox" data-action="domain-toggle" data-value="{id}" data-focus="domain:{id}"{checked}>{}</label>"#,self.label(field(&domain["name"]))).unwrap();
        }
        html.push_str("</div>");
        self.paragraph(html,"只选通用时不限制领域；选择专业后仅使用所选专业，保留通用可使用通用回退模型。每次请求重新判断当前步骤的领域和复杂度。");
        write!(html,r#"<div class="auto-actions"><input data-action="domain-name" data-event="input" data-focus="domain-name" maxlength="80" placeholder="{}" value="{}">"#,
            self.label("新增共享分类名称"),escape_markup(&state.domain_name)).unwrap();
        self.button(
            html,
            "新增分类",
            "domain-add",
            state.busy || state.running || state.domain_name.trim().is_empty(),
            true,
        );
        html.push_str("</div></fieldset>");
        self.paragraph(
            html,
            "聊天候选排序相同时，优先使用已核验权重占用较小的模型。",
        );
        if classifier == "systemone" {
            self.paragraph(html,"OpenAI Decisions 使用原生 Decisions 接口，Jev 使用 System One 接口。先添加对应上游，再在下方选择分类模型；云端分类需要单独许可。");
        }
        if matches!(classifier, "jev" | "systemone" | "llm") {
            html.push_str(r#"<div class="auto-settings">"#);
            self.checkbox(
                html,
                "允许云端分类",
                "config",
                "allow_cloud_classifier",
                config["allow_cloud_classifier"] == true,
            );
            let chosen = json!([
                field(&config["jev_model"]),
                field(&config["jev_upstream_id"])
            ])
            .to_string();
            let title = self.label("分类模型");
            write!(html,r#"<label>{title}<select data-action="classifier-choice" data-focus="classifier-choice" aria-label="{title}">"#).unwrap();
            self.option(html, r#"["",""]"#, "请选择", &chosen);
            let endpoint = if classifier == "llm" {
                "chat_completions"
            } else {
                "systemone"
            };
            for model in array(&state.catalog).iter().filter(|model| {
                model["virtual"] != true
                    && array(&model["endpoints"])
                        .iter()
                        .any(|entry| entry == endpoint)
            }) {
                let id = field(&model["qualified"]);
                let upstream = field(&model["upstream_id"]);
                let key = model_id(&model["qualified"], &model["upstream_id"]);
                let text = format!(
                    "{} · {}",
                    state.model_label(id, upstream),
                    field(&model["upstream_name"])
                );
                self.option(html, &key, &text, &chosen);
            }
            html.push_str("</select></label>");
            self.input(
                html,
                "分类超时（毫秒）",
                "config",
                "classifier_timeout_ms",
                &config["classifier_timeout_ms"],
                r#"type="number" min="100" max="120000""#,
            );
            self.paragraph(
                html,
                "分类失败回退规则。仅本地请求可调用本地决策模型，不调用云端分类器。",
            );
            html.push_str("</div>");
        }
        if classifier == "request_type" {
            html.push_str(r#"<div class="auto-settings">"#);
            for (key, name) in TASKS {
                self.choices(
                    html,
                    name,
                    "type-tier",
                    key,
                    field(&config["request_type_tiers"][key]),
                    TIERS,
                );
            }
            self.paragraph(
                html,
                "通过 X-VScheduler-Auto-Task 指定请求类型；未指定时按文本规则识别，无需分类模型。",
            );
            html.push_str("</div>");
        }
        if classifier == "context_size" {
            html.push_str(r#"<div class="auto-settings">"#);
            self.input(
                html,
                "simple 上下文上限",
                "config",
                "context_simple_max_tokens",
                &config["context_simple_max_tokens"],
                r#"type="number" min="512""#,
            );
            self.input(
                html,
                "standard 上下文上限",
                "config",
                "context_standard_max_tokens",
                &config["context_standard_max_tokens"],
                r#"type="number" min="513""#,
            );
            self.paragraph(html,"按完整输入与输出上限的保守 token 预算分档；图片计入候选最大声明预算。长度不代表任务难度。");
            html.push_str("</div>");
        }
    }

    fn selection(&self, html: &mut String) {
        let state = self.state;
        let active = state.capability.as_str();
        let selected = array(selected(&state.config, active));
        self.paragraph(html,"此能力留空时使用所有可用且支持该接口的模型。勾选后只在所选模型中路由，无可用候选时返回 503。");
        write!(html,r#"<label>{}<input data-action="search" data-event="input" data-focus="search" type="search" placeholder="{}" value="{}"></label><div class="candidate-list" data-scroll="candidates">"#,
            self.label("搜索候选模型"),self.label("模型或上游名称"),escape_markup(&state.search)).unwrap();
        let mut candidates = state.visible_models().peekable();
        if candidates.peek().is_none() {
            self.paragraph(html, "没有可选模型，请先添加或注册上游。");
        }
        for model in candidates {
            let key = escape_markup(&model_id(&model["qualified"], &model["upstream_id"]));
            let id = field(&model["qualified"]);
            let upstream = field(&model["upstream_id"]);
            let checked = if selected.iter().any(|target| is_target(model, target)) {
                " checked"
            } else {
                ""
            };
            let routes = array(&model["auto_endpoints"])
                .iter()
                .map(field)
                .collect::<Vec<_>>()
                .join(", ");
            write!(html,r#"<label class="candidate check"><input type="checkbox" data-action="toggle-target" data-value="{key}" data-focus="candidate:{key}"{checked}><span><strong>{}</strong><small>{} · {} · {}</small></span></label>"#,
                escape_markup(state.model_label(id,upstream)),escape_markup(field(&model["upstream_name"])),
                escape_markup(upstream),escape_markup(&routes)).unwrap();
        }
        html.push_str("</div>");
        let chat = active == "chat";
        write!(
            html,
            "<h3>{}</h3>",
            self.label(if chat {
                "已选候选与能力档位"
            } else {
                "已选候选"
            })
        )
        .unwrap();
        if chat {
            self.paragraph(html,"上下文和能力须与实际服务配置一致；价格单位为美元/百万 token，留空表示未知。图片 token 预算留空时不承接图片请求。");
        }
        for target in selected {
            let upstream = field(&target["upstream_id"]);
            let key = escape_markup(&model_id(&target["model"], &target["upstream_id"]));
            write!(html,r#"<div class="candidate-profile"><div class="profile-title"><strong>{}</strong><code>{}</code><button type="button" class="quiet" data-action="remove-target" data-value="{key}" data-focus="remove:{key}">{}</button></div>"#,
                escape_markup(state.model_label(field(&target["model"]),upstream)),escape_markup(upstream),self.label("移除")).unwrap();
            if chat || active == "chat/vision" {
                html.push_str(r#"<div class="profile-fields">"#);
                if chat {
                    write!(html,r#"<label>{}<select data-action="target" data-image="{key}" data-operation="tier" data-focus="{key}:tier">"#,self.label("能力档位")).unwrap();
                    for (id, name) in TIERS {
                        self.option(html, id, name, field(&target["tier"]));
                    }
                    html.push_str("</select></label>");
                }
                let fields = [
                    (
                        "context_tokens",
                        "上下文 token",
                        r#"type="number" min="512""#,
                    ),
                    (
                        "max_output_tokens",
                        "最大输出 token",
                        r#"type="number" min="1""#,
                    ),
                    (
                        "image_tokens",
                        "每张图片 token 预算",
                        r#"type="number" min="1" max="2097152""#,
                    ),
                    (
                        "input_price",
                        "输入价格",
                        r#"type="number" min="0" step="any""#,
                    ),
                    (
                        "output_price",
                        "输出价格",
                        r#"type="number" min="0" step="any""#,
                    ),
                    (
                        "cold_start_ms",
                        "冷启动估计（毫秒）",
                        r#"type="number" min="0""#,
                    ),
                    (
                        "tasks",
                        "任务类型（逗号分隔，空为全部）",
                        r#"placeholder="general,code,translation,summary,reasoning""#,
                    ),
                ];
                for (id, name, attributes) in fields
                    .into_iter()
                    .filter(|(id, _, _)| chat || *id == "image_tokens")
                {
                    let value = if id == "tasks" {
                        array(&target[id])
                            .iter()
                            .map(field)
                            .collect::<Vec<_>>()
                            .join(",")
                    } else if target[id].is_number() {
                        target[id].to_string()
                    } else {
                        String::new()
                    };
                    write!(html,r#"<label>{}<input {attributes} data-action="target" data-operation="{id}" data-image="{key}" data-focus="{key}:{id}" value="{}"></label>"#,
                        self.label(name),escape_markup(&value)).unwrap();
                }
                html.push_str("</div>");
            }
            html.push_str("</div>");
        }
        if selected.is_empty() {
            self.paragraph(html, "尚未选择候选模型。");
        }
    }

    fn form(&self, html: &mut String) {
        let state = self.state;
        let disabled = state.busy || state.running;
        write!(
            html,
            r#"<section class="panel auto-section"><div class="section-head"><div><h2>{}</h2>"#,
            self.label("Auto 自动选型")
        )
        .unwrap();
        self.paragraph(html,"每种推理能力有独立的 Auto 候选。客户端在对应 API 传 model=auto，由网关使用该能力的配置。");
        html.push_str(r#"</div><div class="auto-actions">"#);
        if !state.config.is_null() {
            self.button(html, "Auto 访问 Key", "key", false, true);
        }
        self.button(html, "刷新", "refresh", disabled || state.dirty(), true);
        html.push_str("</div></div>");
        if state.config.is_null() {
            self.paragraph(html, "Auto 配置需要管理员身份。");
            html.push_str("</section>");
            return;
        }
        let label = self.label("推理能力");
        write!(html,r#"<div class="auto-settings"><label>{label}<select data-action="capability" data-focus="capability" aria-label="{label}">"#).unwrap();
        self.option(html, "chat", "对话", &state.capability);
        for route in array(&state.routes) {
            let id = field(&route["id"]);
            self.option(html, id, label_pair(CAPABILITIES, id), &state.capability);
        }
        html.push_str("</select></label>");
        self.checkbox(
            html,
            "允许 Auto 使用云端模型（所有能力）",
            "config",
            "allow_cloud",
            state.config["allow_cloud"] == true,
        );
        html.push_str("</div>");
        if let Some(route) = array(&state.routes)
            .iter()
            .find(|route| route["id"] == state.capability)
        {
            write!(
                html,
                "<p><code>{} {}</code> · <code>model=auto</code>",
                escape_markup(field(&route["method"])),
                escape_markup(field(&route["path"]))
            )
            .unwrap();
            if let Some(prediction) = route["prediction"].as_str() {
                write!(
                    html,
                    " · <code>X-VScheduler-Auto-Capability: {}</code>",
                    escape_markup(prediction)
                )
                .unwrap();
            }
            html.push_str("</p>");
        }
        match state.capability.as_str() {
            "chat" => self.chat_settings(html),
            "chat/vision" => self.paragraph(
                html,
                "图片理解适用于带图片的对话请求。请为候选填写每张图片的 token 预算。",
            ),
            "chat/tools" => {
                self.paragraph(html, "工具调用适用于提供工具或继续工具调用的对话请求。")
            }
            "chat/reasoning" => self.paragraph(
                html,
                "推理候选用于识别为推理的对话请求，以及显式设置 reasoning_effort 的请求。",
            ),
            _ => {}
        }
        self.selection(html);
        html.push_str(r#"<div class="auto-actions">"#);
        self.button(html, "保存配置", "save", disabled || !state.dirty(), false);
        if state.dirty() {
            write!(
                html,
                "<span>{}</span>",
                self.label("保存配置后测试与调用。")
            )
            .unwrap();
        }
        write!(
            html,
            "<code>revision {}</code></div></section>",
            escape_markup(&state.config["revision"].to_string())
        )
        .unwrap();
    }

    fn tester(&self, html: &mut String) {
        let state = self.state;
        let disabled = state.busy || state.running || state.dirty();
        write!(
            html,
            r#"<section class="panel auto-section"><h2>{}</h2>"#,
            self.label("测试选型与实际调用")
        )
        .unwrap();
        self.paragraph(html,"规则、请求类型和上下文策略不运行分类模型。模型分类可能消耗本地算力或云端费用，实际调用另运行回答模型。");
        html.push_str(r#"<div class="auto-settings">"#);
        self.choices(html, "本次策略", "policy", "", &state.policy, POLICIES);
        if state.config["classifier"] == "request_type" {
            let mut choices = vec![("", "自动识别")];
            choices.extend_from_slice(TASKS);
            self.choices(
                html,
                "本次请求类型",
                "request-type",
                "",
                &state.request_type,
                &choices,
            );
        }
        self.checkbox(html, "仅本地", "local-only", "", state.local_only);
        self.checkbox(html, "流式响应", "stream", "", state.stream);
        self.input(
            html,
            "会话 ID（可选）",
            "session",
            "",
            &json!(state.session),
            r#"maxlength="96" data-event="input""#,
        );
        write!(html,r#"</div><label>Chat Completions JSON<textarea data-action="request" data-event="input" data-focus="request" rows="9" spellcheck="false" aria-label="Chat Completions JSON">{}</textarea></label><div class="auto-actions">"#,
            escape_markup(&state.request)).unwrap();
        self.button(html, "测试选型", "test", disabled, false);
        self.button(html, "实际调用", "actual", disabled, true);
        if state.running {
            self.button(html, "取消", "abort", false, true);
        }
        html.push_str("</div>");
        if !state.decision.is_null() {
            self.decision(html);
        }
        if let Some(model) = &state.actual_model {
            let display = if model.is_empty() {
                "—"
            } else {
                state.model_label(model, "")
            };
            write!(
                html,
                r#"<pre class="actual-output" data-scroll="output" aria-live="polite">{}: {}
{}</pre>"#,
                self.label("实际模型"),
                escape_markup(display),
                escape_markup(&state.output)
            )
            .unwrap();
        }
        html.push_str("</section>");
    }

    fn decision(&self, html: &mut String) {
        let state = self.state;
        let decision = &state.decision;
        let classifier = &decision["classification"];
        let upstream = escape_markup(field(&decision["upstream_id"]));
        let model = state.model_label(
            field(&decision["resolved_model"]),
            field(&decision["upstream_id"]),
        );
        let resolved = if model.is_empty() {
            self.label("无合格候选")
        } else {
            escape_markup(model)
        };
        write!(html,r#"<div class="routing-result" aria-live="polite"><h3>{}</h3><p><strong>{resolved}</strong> · {upstream} · {}</p>"#,
            self.label("选型结果"),self.label(field(&decision["reason"]))).unwrap();
        let mut domains = array(&classifier["domains"])
            .iter()
            .map(field)
            .collect::<Vec<_>>();
        if domains.is_empty() {
            domains.push("general");
        }
        let domains = domains
            .into_iter()
            .map(|id| {
                let label = array(&state.domains)
                    .iter()
                    .find(|entry| entry["id"] == id)
                    .map_or(id, |entry| field(&entry["name"]));
                self.label(label)
            })
            .collect::<Vec<_>>()
            .join(" · ");
        write!(
            html,
            "<p>{} / {} · {domains} · {} · {} ms",
            escape_markup(field(&classifier["task"])),
            escape_markup(field(&classifier["complexity"])),
            escape_markup(field(&classifier["source"])),
            escape_markup(&classifier["elapsed_ms"].to_string())
        )
        .unwrap();
        if classifier["fallback"] == true {
            write!(html, " <span>· {}</span>", self.label("已回退规则")).unwrap();
        }
        html.push_str(r#"</p><div class="table-wrap"><table><thead><tr>"#);
        for heading in ["模型", "上游", "是否合格", "原因"] {
            write!(html, "<th>{}</th>", self.label(heading)).unwrap();
        }
        html.push_str("</tr></thead><tbody>");
        for candidate in array(&decision["candidates"]) {
            let upstream = field(&candidate["upstream_id"]);
            write!(
                html,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_markup(state.model_label(field(&candidate["model"]), upstream)),
                escape_markup(upstream),
                self.label(if candidate["eligible"] == true {
                    "是"
                } else {
                    "否"
                }),
                self.label(field(&candidate["reason"]))
            )
            .unwrap();
        }
        html.push_str("</tbody></table></div></div>");
    }

    fn render(&self) -> String {
        let mut html = String::from(r#"<div class="auto-routing">"#);
        if !self.state.error.is_empty() || !self.state.error_key.is_empty() {
            let error = if !self.state.error.is_empty() {
                escape_markup(&self.state.error)
            } else {
                self.label(&self.state.error_key)
            };
            write!(html, r#"<div role="alert" class="error">{error}</div>"#).unwrap();
        }
        if self.state.notice {
            write!(html, r#"<p role="status">{}</p>"#, self.label("配置已保存")).unwrap();
        }
        self.form(&mut html);
        if !self.state.config.is_null() && self.state.capability == "chat" {
            self.tester(&mut html);
        }
        html.push_str("</div>");
        html
    }
}

pub(crate) fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let event = &input["event"];
    if event["type"] == "labels" {
        let mut labels: Vec<&str> =
            serde_json::from_str(include_str!("auto_routing_labels.json")).unwrap();
        labels.extend(["是", "否", "配置已保存", "模型", "上游", "原因"]);
        for pairs in [POLICIES, TASKS, CLASSIFIERS, CAPABILITIES] {
            labels.extend(pairs.iter().map(|(_, label)| *label));
        }
        labels.sort_unstable();
        labels.dedup();
        return json!(labels);
    }
    let mut state = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let mut effects = Vec::new();
    update_state(&mut state, event, &mut effects);
    let html = View {
        state: &state,
        labels: &input["labels"],
    }
    .render();
    json!({"html":html,"state":state,"effects":effects})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dispatch(state: &Value, event: Value) -> Value {
        update(json!({"state":state,"event":event}).to_string().as_bytes())
    }

    fn configured() -> Value {
        let start = dispatch(&Value::Null, json!({"type":"load"}));
        assert_eq!(start["effects"][0]["path"], CONFIG);
        assert_eq!(start["effects"][1]["path"], CANDIDATES);
        let config = dispatch(
            &start["state"],
            json!({"type":"config-loaded","ok":true,"value":{
                "revision":5,"policy":"balanced","classifier":"request_type","candidates":[]
            }}),
        );
        assert_eq!(config["state"]["busy"], true);
        let catalog = dispatch(
            &config["state"],
            json!({"type":"catalog-loaded","ok":true,"value":{
                "models":[{"qualified":"vendor/fixture","upstream_id":"upstream-1","name":"Fixture & model",
                    "auto_endpoints":["chat_completions"],"auto_capabilities":["chat/vision"]}],
                "capability_routes":[{"id":"chat/vision","path":"/v1/chat/completions","method":"POST"}]
            }}),
        );
        assert_eq!(catalog["state"]["busy"], false);
        catalog["state"].clone()
    }

    #[test]
    fn scopes_candidates_and_budgets_to_the_selected_capability() {
        let state = configured();
        let key = r#"["vendor/fixture","upstream-1"]"#;
        let chat = dispatch(&state, json!({"type":"toggle-target","value":key}));
        assert_eq!(
            chat["state"]["config"]["candidates"][0]["context_tokens"],
            32768
        );
        let picture = dispatch(
            &chat["state"],
            json!({"type":"capability","value":"chat/vision"}),
        );
        assert!(field(&picture["html"]).contains("Fixture &amp; model"));
        let picture = dispatch(
            &picture["state"],
            json!({"type":"toggle-target","value":key}),
        );
        let edited = dispatch(
            &picture["state"],
            json!({"type":"target","action":"image_tokens","image":key,"value":2048}),
        );
        let save = dispatch(&edited["state"], json!({"type":"save"}));
        assert_eq!(save["effects"][0]["method"], "PUT");
        let config = &save["effects"][0]["body"];
        assert_eq!(
            config["capability_candidates"]["chat/vision"][0]["image_tokens"],
            2048
        );
        assert!(config["candidates"][0]["image_tokens"].is_null());
        assert_eq!(config["revision"], 5);
    }

    #[test]
    fn generates_chat_test_headers_and_keeps_streaming_optional() {
        let mut state = configured();
        state["session"] = json!("session-fixture");
        state["request_type"] = json!("summary");
        state["local_only"] = json!(true);
        state["stream"] = json!(true);
        for (event, path, stream) in [
            ("test", "/api/v1/auto-routing/test", false),
            ("actual", "/v1/chat/completions", true),
        ] {
            let result = dispatch(&state, json!({"type":event}));
            let request = &result["effects"][0]["value"];
            assert_eq!(request["path"], path);
            assert_eq!(request["stream"], stream);
            assert_eq!(request["body"]["model"], "auto");
            assert_eq!(
                request["headers"]["X-VScheduler-Session-ID"],
                "session-fixture"
            );
            assert_eq!(request["headers"]["X-VScheduler-Auto-Local-Only"], "true");
            assert_eq!(request["headers"]["X-VScheduler-Auto-Task"], "summary");
        }
        state["request"] = json!("[1,2]");
        let invalid = dispatch(&state, json!({"type":"actual"}));
        assert_eq!(invalid["state"]["running"], false);
        assert_eq!(invalid["effects"], json!([]));
        assert!(field(&invalid["html"]).contains("请输入有效的 Chat Completions JSON"));
    }
}
