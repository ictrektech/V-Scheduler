use crate::{encode_path_segment, escape_markup, field, model_inventory::file_size};
use serde_json::{Value, json};
use std::fmt::Write;

const SERVICES: &str = "/api/v1/inference-services";
const PRELOAD: &str = "gateway:/api/v1/ollama-preload";
const LABELS: &[&str] = &[
    "刷新",
    "Ollama 实例",
    "其他推理服务",
    "在线",
    "离线",
    "槽位",
    "上下文",
    "自动预热",
    "关闭",
    "等待预热",
    "正在预热",
    "预热完成",
    "预热失败",
    "运行中",
    "已下载",
    "失败",
    "启动模型",
    "停止模型",
    "模型名称",
    "运行指标",
    "删除服务注册",
    "注册或更新推理服务",
    "名称",
    "类型",
    "管理地址",
    "推理网关地址",
    "用途",
    "关联仓库模型",
    "暂不关联",
    "后端实际模型名称",
    "保存",
    "服务不可达",
    "操作已确认",
    "请求已接受，尚未确认完成",
    "服务已注册",
];

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn label<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}

fn request(effects: &mut Vec<Value>, path: &str, method: &str, body: Option<Value>, event: Value) {
    let mut request = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        request["body"] = body;
    }
    effects.push(request);
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>, quiet: bool) {
    if state["loading"] == true {
        return;
    }
    let revision = state["revision"].as_u64().unwrap_or_default() + 1;
    state["revision"] = json!(revision);
    state["loading"] = json!(true);
    state["remaining"] = json!(3);
    for (name, path) in [
        ("models", "/api/v1/models?status=all"),
        ("builtin", "/api/v1/ollama/runtime"),
        ("registered", SERVICES),
    ] {
        request(
            effects,
            path,
            "GET",
            None,
            json!({"type":"loaded","source":name,"revision":revision,"quiet":quiet}),
        );
    }
    if state["preload_busy"] != true {
        request(
            effects,
            PRELOAD,
            "GET",
            None,
            json!({"type":"preloads","preload_revision":state["preload_revision"]}),
        );
    }
}

fn set_preloads(state: &mut Value, value: &Value) {
    if let Some(items) = value["items"].as_array() {
        state["preloads"] = json!({});
        for item in items {
            let role = field(&item["role"]);
            state["preloads"][role] = item.clone();
        }
    }
}

fn service<'a>(state: &'a Value, id: &Value) -> &'a Value {
    rows(&state["builtin"])
        .iter()
        .chain(rows(&state["registered"]))
        .find(|service| service["service_id"] == *id)
        .unwrap_or(&Value::Null)
}

fn focus_target(state: &mut Value, effects: &mut Vec<Value>, target: &Value) {
    if let Some(id) = target.as_str().filter(|value| !value.is_empty()) {
        if state["focused"] != id && !service(state, target).is_null() {
            state["focused"] = json!(id);
            effects.push(json!({"kind":"focus","target":format!("runtime-service-{id}"),"block":"center","event":{"type":"focused"}}));
        }
    } else {
        state["focused"] = Value::Null;
    }
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let labels = &input["labels"];
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(LABELS);
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        let contract = json!({"health_path":"/health","models_path":"/v1/models","running_models_path":"/v1/models",
            "runtime_status_path":null,"metrics_path":null,"start_model_path":null,"stop_model_path":null,
            "model_action_status_path":null});
        state = json!({"draft":{"service_id":"","name":"","kind":"ollama","base_url":"","gateway_url":"","role":"generate"},
            "contract":serde_json::to_string_pretty(&contract).unwrap(),"actions":{},"launch":{},"preloads":{}});
    }
    let context = &input["context"];
    let visible = context["enabled"] == true;
    let mut effects = Vec::new();
    if state["enabled"] != visible {
        state["enabled"] = json!(visible);
        state["error"] = Value::Null;
        if visible {
            refresh(&mut state, &mut effects, false);
        }
    }
    if kind == "localize" {
        state["notice"] = Value::Null;
    }
    handle(&mut state, &mut effects, event, labels, visible);
    if visible {
        focus_target(&mut state, &mut effects, &context["target"]);
    }
    let html = if visible {
        render(&state, labels)
    } else {
        String::new()
    };
    json!({"html":html,"state":state,"effects":effects})
}

fn mark_completed(state: &mut Value) {
    let remaining = state["remaining"].as_u64().unwrap_or(1).saturating_sub(1);
    state["remaining"] = json!(remaining);
    if remaining == 0 {
        state["loading"] = json!(false);
        if state["details"].is_array() {
            state["registered"] = std::mem::take(&mut state["details"]);
        }
    }
}

fn results(state: &mut Value, effects: &mut Vec<Value>, event: &Value, visible: bool) {
    let name = field(&event["source"]);
    let value = &event["value"];
    if event["ok"] != true {
        if event["quiet"] != true {
            state["error"] = event["message"].clone();
        }
        mark_completed(state);
    } else if name == "registered" {
        let pending = rows(value).to_vec();
        let number = state["remaining"].as_u64().unwrap_or_default() + pending.len() as u64;
        state["remaining"] = json!(number);
        state["details"] = json!(pending);
        for entry in pending {
            let id = field(&entry["service_id"]);
            request(
                effects,
                &format!("{SERVICES}/{}", encode_path_segment(id)),
                "GET",
                None,
                json!({"type":"details","id":id,"revision":event["revision"]}),
            );
        }
        if rows(&state["details"]).is_empty() {
            state["registered"] = json!([]);
        }
        mark_completed(state);
    } else {
        state[name] = if name == "builtin" {
            value["runtimes"].clone()
        } else {
            value.clone()
        };
        mark_completed(state);
    }
    reload_pending(state, effects, visible);
}

fn reload_pending(state: &mut Value, effects: &mut Vec<Value>, visible: bool) {
    if state["loading"] != true && state["changes_pending"] == true {
        state["changes_pending"] = json!(false);
        if visible {
            refresh(state, effects, true);
        }
    }
}

fn after_change(state: &mut Value, effects: &mut Vec<Value>, visible: bool) {
    state["changes_pending"] = json!(true);
    reload_pending(state, effects, visible);
}

fn handle(
    state: &mut Value,
    effects: &mut Vec<Value>,
    event: &Value,
    labels: &Value,
    visible: bool,
) {
    let kind = field(&event["type"]);
    let value = &event["value"];
    let busy = state["busy"] == true;
    match kind {
        "refresh" if visible => {
            state["error"] = Value::Null;
            refresh(state, effects, false);
        }
        "poll" if visible && !busy => refresh(state, effects, true),
        "loaded" if event["revision"] == state["revision"] => {
            results(state, effects, event, visible)
        }
        "details" if event["revision"] == state["revision"] => {
            if let Some(entry) = state["details"].as_array_mut().and_then(|entries| {
                entries
                    .iter_mut()
                    .find(|entry| entry["service_id"] == event["id"])
            }) {
                if let (true, Some(fields)) = (event["ok"] == true, value.as_object()) {
                    entry.as_object_mut().unwrap().extend(fields.clone());
                } else if event["session_error"] != true {
                    entry["healthy"] = json!(false);
                    entry["error_key"] = json!("服务不可达");
                    entry["models"] = json!([]);
                }
            }
            mark_completed(state);
            reload_pending(state, effects, visible);
        }
        "preloads" if event["preload_revision"] == state["preload_revision"] => {
            if event["ok"] == true {
                set_preloads(state, value);
            } else if event["status"] == 403 {
                state["preloads"] = json!({});
            }
        }
        "toggle_preload" if !busy => {
            let role = field(&event["action"]);
            if !state["preloads"][role].is_null() {
                state["busy"] = json!(true);
                state["error"] = Value::Null;
                state["preload_busy"] = json!(true);
                state["preload_revision"] =
                    json!(state["preload_revision"].as_u64().unwrap_or_default() + 1);
                request(
                    effects,
                    PRELOAD,
                    "PUT",
                    Some(json!({"role":role,"enabled":value})),
                    json!({"type":"preload_changed"}),
                );
            }
        }
        "preload_changed" => {
            state["busy"] = json!(false);
            state["preload_busy"] = json!(false);
            state["preload_revision"] =
                json!(state["preload_revision"].as_u64().unwrap_or_default() + 1);
            if event["ok"] == true {
                set_preloads(state, value);
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "launch" => state["launch"][field(&event["action"])] = value.clone(),
        "start" | "stop" | "start_typed" => {
            let id = value;
            let model = if kind == "start_typed" {
                field(&state["launch"][field(id)])
            } else {
                field(&event["action"])
            };
            let service = service(state, id);
            let operation = if kind == "stop" { "stop" } else { "start" };
            let key = format!("{}/{}", field(id), model);
            if !service.is_null() && !model.is_empty() && state["actions"][&key] != true {
                let body = json!({"model":model,"mode":service["role"],"keep_alive":
                    service["keep_alive"].as_str().filter(|value|!value.is_empty()).unwrap_or("-1m"),
                    "confirm_timeout_seconds":8});
                state["actions"][&key] = json!(true);
                request(
                    effects,
                    &format!(
                        "{SERVICES}/{}/models/{operation}",
                        encode_path_segment(field(id))
                    ),
                    "POST",
                    Some(body),
                    json!({"type":"model_action","key":key}),
                );
            }
        }
        "model_action" => {
            if let Some(actions) = state["actions"].as_object_mut() {
                actions.remove(field(&event["key"]));
            }
            if event["ok"] == true {
                state["notice"] = json!(if value["confirmed"] == true {
                    "操作已确认"
                } else {
                    "请求已接受，尚未确认完成"
                });
                after_change(state, effects, visible);
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "draft" => {
            let key = field(&event["action"]);
            if state["draft"].get(key).is_some() {
                state["draft"][key] = value.clone();
            }
        }
        "contract" | "repository_model" | "served_model" => state[kind] = value.clone(),
        "register" if !busy => register(state, effects),
        "remove_service" if !busy => {
            let service = service(state, value);
            if !service.is_null() && service["metadata"]["builtin"] != true {
                effects.push(json!({"kind":"confirm","text":format!("{} {}?",label(labels,"删除服务注册"),field(&service["name"])),
                    "event":{"type":"remove_confirmed","service_id":value}}));
            }
        }
        "remove_confirmed" if event["ok"] == true && !busy => {
            let id = encode_path_segment(field(&event["service_id"]));
            state["busy"] = json!(true);
            state["error"] = Value::Null;
            state["error_key"] = Value::Null;
            state["notice"] = Value::Null;
            request(
                effects,
                &format!("{SERVICES}/{id}"),
                "DELETE",
                None,
                json!({"type":"changed"}),
            );
        }
        "changed" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                if event["registration"] == true {
                    state["notice"] = json!("服务已注册");
                }
                after_change(state, effects, visible);
            } else {
                state["error"] = event["message"].clone();
            }
        }
        "focused" => effects.push(json!({"kind":"notify","name":"focused"})),
        _ => {}
    }
}

fn register(state: &mut Value, effects: &mut Vec<Value>) {
    state["error"] = Value::Null;
    state["error_key"] = Value::Null;
    state["notice"] = Value::Null;
    let mut payload = state["draft"].clone();
    if field(&payload["gateway_url"]).is_empty() {
        payload["gateway_url"] = Value::Null;
    }
    if let Some(id) = state["repository_model"]
        .as_str()
        .filter(|id| !id.is_empty())
    {
        let served = field(&state["served_model"]);
        payload["metadata"] = json!({"model_bindings":{(served):id}});
    }
    if payload["kind"] != "ollama" {
        match serde_json::from_str::<Value>(field(&state["contract"])) {
            Ok(contract) => payload["api_contract"] = contract,
            Err(error) => {
                state["error"] = json!(error.to_string());
                return;
            }
        }
    }
    state["busy"] = json!(true);
    request(
        effects,
        &format!("{SERVICES}/register"),
        "POST",
        Some(payload),
        json!({"type":"changed","registration":true}),
    );
}

fn print(value: &Value, fallback: &str) -> String {
    match value {
        Value::Null => fallback.into(),
        Value::String(text) => escape_markup(text),
        value => escape_markup(&value.to_string()),
    }
}
fn first<'a>(first: &'a Value, second: &'a Value) -> &'a Value {
    if first.is_null() || first == "" || first == 0 {
        second
    } else {
        first
    }
}
fn properties(value: &Value) -> String {
    if value.is_null() {
        String::new()
    } else {
        escape_markup(&serde_json::to_string_pretty(value).unwrap())
    }
}
fn button(
    html: &mut String,
    title: &str,
    action: &str,
    value: &str,
    operation: &str,
    blocked: bool,
) {
    let disabled = if blocked { " disabled" } else { "" };
    let class = if action == "remove_service" {
        "danger"
    } else {
        ""
    };
    write!(html,r#"<button type="button" class="{class}" data-action="{action}" data-value="{}" data-operation="{}"{disabled}>{}</button>"#,
        escape_markup(value),escape_markup(operation),escape_markup(title)).unwrap();
}
fn slot_version(service: &Value) -> String {
    let version = &service["version"];
    print(
        if version.is_object() {
            &version["version"]
        } else {
            version
        },
        "—",
    )
}

fn render_preload(html: &mut String, service: &Value, state: &Value, labels: &Value) {
    if service["metadata"]["builtin"] != true {
        return;
    }
    let role = field(&service["id"]);
    let data = &state["preloads"][role];
    if data.is_null() {
        return;
    }
    let current = match field(&data["state"]) {
        "disabled" => "关闭",
        "pending" => "等待预热",
        "preparing" => "正在预热",
        "completed" => "预热完成",
        "failed" => "预热失败",
        other => other,
    };
    let checked = if data["enabled"] == true {
        " checked"
    } else {
        ""
    };
    let disabled = if state["busy"] == true {
        " disabled"
    } else {
        ""
    };
    write!(html,r#"<div class="preload"><label><input type="checkbox" data-action="toggle_preload" data-operation="{}" data-focus="preload:{}"{checked}{disabled}>{}</label><code>{}</code><small role="status">{}</small>"#,
        escape_markup(role),escape_markup(role),escape_markup(label(labels,"自动预热")),
        print(&data["model"],""),escape_markup(label(labels,current))).unwrap();
    if let Some(error) = data["error"].as_str().filter(|message| !message.is_empty()) {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            escape_markup(error)
        )
        .unwrap();
    }
    html.push_str("</div>");
}

fn render_model(
    html: &mut String,
    model: &Value,
    id: &str,
    state: &Value,
    labels: &Value,
    ollama: bool,
) {
    let running = model["running"] == true;
    let name = field(&model["name"]);
    let (phase, class) = if running {
        ("运行中", "ready")
    } else if ollama && model["phase"] == "failed" {
        ("失败", "failed")
    } else {
        ("已下载", "downloaded")
    };
    write!(html,r#"<div class="hub-runtime-model"><div><strong>{}</strong><span class="hub-state {class}">{}</span></div>"#,
        escape_markup(name),escape_markup(label(labels,phase))).unwrap();
    if ollama {
        let details = &model["details"];
        write!(
            html,
            "<small>{} {} · {} · VRAM {}</small>",
            print(
                first(&details["parameter_size"], &model["parameter_size"]),
                ""
            ),
            print(
                first(&details["quantization_level"], &model["quantization_level"]),
                ""
            ),
            file_size(&model["size"]),
            file_size(&model["size_vram"])
        )
        .unwrap();
        write!(
            html,
            "<p>{} · {} / {} · {} token/s · Prefill {}</p>",
            print(&model["phase"], ""),
            print(&model["active_slots"], "0"),
            print(&model["total_slots"], "—"),
            print(
                first(
                    &model["tokens_per_second"],
                    &model["decode_tokens_per_second"]
                ),
                "0"
            ),
            print(&model["prefill_tokens_per_second"], "0")
        )
        .unwrap();
    } else {
        write!(
            html,
            "<p>{} · {} / {} · {} token/s</p>",
            print(&model["phase"], ""),
            print(&model["active_slots"], "—"),
            print(&model["total_slots"], "—"),
            print(&model["tokens_per_second"], "—")
        )
        .unwrap();
    }
    button(
        html,
        label(
            labels,
            if running {
                "停止模型"
            } else {
                "启动模型"
            },
        ),
        if running { "stop" } else { "start" },
        id,
        name,
        state["actions"][format!("{id}/{name}")] == true,
    );
    html.push_str("</div>");
}

fn render_service(html: &mut String, service: &Value, state: &Value, labels: &Value, ollama: bool) {
    let l = |key| escape_markup(label(labels, key));
    let id = field(&service["service_id"]);
    let safe_id = escape_markup(id);
    let healthy = service["healthy"] == true;
    let phase = if healthy { "ready" } else { "failed" };
    write!(html,r#"<article id="runtime-service-{safe_id}" data-focus="runtime-service:{safe_id}" tabindex="-1" class="panel hub-card"><div class="hub-card-title"><h3>{}</h3><span class="hub-state {phase}">{}</span></div>"#,
        print(&service["name"],""),l(if healthy{"在线"}else{"离线"})).unwrap();
    if ollama {
        write!(
            html,
            "<p>{} · {}</p><code>{}</code><p><code>{}</code></p><p>{} {} / {} · {} {}</p>",
            print(&service["role"], ""),
            slot_version(service),
            print(&service["base_url"], ""),
            print(&service["gateway_url"], ""),
            l("槽位"),
            print(&service["active_slots"], "—"),
            print(&service["total_slots"], "—"),
            l("上下文"),
            print(&service["context_length"], "—")
        )
        .unwrap();
    } else {
        write!(
            html,
            "<code>{}</code><p>{} · {}</p>",
            print(&service["base_url"], ""),
            print(&service["kind"], ""),
            print(&service["role"], "")
        )
        .unwrap();
    }
    if let Some(key) = service["error_key"].as_str() {
        write!(html, r#"<p class="error">{}</p>"#, l(key)).unwrap();
    } else if let Some(error) = service["error"]
        .as_str()
        .filter(|message| !message.is_empty())
    {
        write!(html, r#"<p class="error">{}</p>"#, escape_markup(error)).unwrap();
    }
    if ollama {
        render_preload(html, service, state, labels);
    }
    for model in rows(&service["models"]) {
        render_model(html, model, id, state, labels, ollama);
    }
    let placeholder = if ollama {
        print(&service["preload_model"], "model")
    } else {
        l("模型名称")
    };
    write!(html,r#"<div class="hub-toolbar"><input data-event="input" data-action="launch" data-operation="{safe_id}" data-focus="launch:{safe_id}" placeholder="{placeholder}" aria-label="{}" value="{}">"#,
        l("模型名称"),print(&state["launch"][id],"")).unwrap();
    button(
        html,
        label(labels, "启动模型"),
        "start_typed",
        id,
        "",
        false,
    );
    let metrics = if ollama {
        service["metrics"].clone()
    } else {
        json!({"runtime":service["runtime_status"],"metrics":service["metrics"],"version":service["version"]})
    };
    write!(html,r#"</div><details data-disclosure="metrics:{safe_id}"><summary>{}</summary><pre>{}</pre></details>"#,
        l("运行指标"),properties(&metrics)).unwrap();
    if service["metadata"]["builtin"] != true {
        button(
            html,
            label(labels, "删除服务注册"),
            "remove_service",
            id,
            "",
            state["busy"] == true,
        );
    }
    html.push_str("</article>");
}

fn select_option(html: &mut String, key: &str, name: &str, value: &Value) {
    let selected = if value == key { " selected" } else { "" };
    write!(
        html,
        r#"<option value="{}"{selected}>{}</option>"#,
        escape_markup(key),
        escape_markup(name)
    )
    .unwrap();
}
fn draft_input(html: &mut String, state: &Value, key: &str, name: &str, attributes: &str) {
    write!(html,r#"<label>{}<input data-event="input" data-action="draft" data-operation="{key}" data-focus="draft:{key}" value="{}" {attributes}></label>"#,
        escape_markup(name),print(&state["draft"][key],"")).unwrap();
}
fn render_registration(html: &mut String, state: &Value, labels: &Value) {
    let l = |key| escape_markup(label(labels, key));
    let draft = &state["draft"];
    write!(html,r#"<details class="panel hub-card" data-disclosure="service-registration"><summary>{}</summary><form data-submit="register"><div class="hub-form">"#,
        l("注册或更新推理服务")).unwrap();
    draft_input(html, state, "service_id", "Service ID", "required");
    draft_input(html, state, "name", label(labels, "名称"), "required");
    write!(
        html,
        r#"<label>{}<select data-action="draft" data-operation="kind" data-focus="draft:kind">"#,
        l("类型")
    )
    .unwrap();
    for (key, name) in [
        ("ollama", "Ollama"),
        ("openai_compatible", "OpenAI compatible / vLLM"),
        ("custom", "Custom"),
    ] {
        select_option(html, key, name, &draft["kind"]);
    }
    html.push_str("</select></label>");
    draft_input(
        html,
        state,
        "base_url",
        label(labels, "管理地址"),
        r#"required placeholder="http://service:8000""#,
    );
    draft_input(
        html,
        state,
        "gateway_url",
        label(labels, "推理网关地址"),
        r#"placeholder="http://service:8000""#,
    );
    write!(
        html,
        r#"<label>{}<select data-action="draft" data-operation="role" data-focus="draft:role">"#,
        l("用途")
    )
    .unwrap();
    for (key, name) in [
        ("generate", "Generate"),
        ("embedding", "Embedding"),
        ("rerank", "Rerank"),
    ] {
        select_option(html, key, name, &draft["role"]);
    }
    write!(html,r#"</select></label></div><div class="hub-form"><label>{}<select data-action="repository_model" data-focus="repository_model" aria-label="{}">"#,
        l("关联仓库模型"),l("关联仓库模型")).unwrap();
    select_option(
        html,
        "",
        label(labels, "暂不关联"),
        &state["repository_model"],
    );
    for model in rows(&state["models"]) {
        let id = field(&model["model_id"]);
        select_option(html, id, id, &state["repository_model"]);
    }
    html.push_str("</select></label>");
    if !field(&state["repository_model"]).is_empty() {
        write!(html,r#"<label>{}<input required data-action="served_model" data-event="input" data-focus="served_model" placeholder="served-model-name" value="{}"></label>"#,
            l("后端实际模型名称"),print(&state["served_model"],"")).unwrap();
    }
    html.push_str("</div>");
    if draft["kind"] != "ollama" {
        write!(html,r#"<label>API contract<textarea aria-label="API contract" rows="12" spellcheck="false" data-action="contract" data-event="input" data-focus="contract">{}</textarea></label>"#,
            print(&state["contract"],"")).unwrap();
    }
    let disabled = if state["busy"] == true {
        " disabled"
    } else {
        ""
    };
    write!(
        html,
        r#"<button type="submit"{disabled}>{}</button></form></details>"#,
        l("保存")
    )
    .unwrap();
}
fn render(state: &Value, labels: &Value) -> String {
    let l = |key| escape_markup(label(labels, key));
    let mut html = String::new();
    if let Some(error) = state["error"]
        .as_str()
        .filter(|message| !message.is_empty())
    {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            escape_markup(error)
        )
        .unwrap();
    }
    if let Some(key) = state["notice"].as_str() {
        write!(
            html,
            r#"<p class="hub-notice" role="status">{}</p>"#,
            l(key)
        )
        .unwrap();
    }
    html.push_str(r#"<div class="hub-toolbar">"#);
    button(
        &mut html,
        label(labels, "刷新"),
        "refresh",
        "",
        "",
        state["busy"] == true,
    );
    write!(
        html,
        r#"</div><h2>{}</h2><div class="hub-cards">"#,
        l("Ollama 实例")
    )
    .unwrap();
    for service in rows(&state["builtin"]).iter().chain(
        rows(&state["registered"])
            .iter()
            .filter(|item| item["kind"] == "ollama"),
    ) {
        render_service(&mut html, service, state, labels, true);
    }
    write!(
        html,
        r#"</div><h2>{}</h2><div class="hub-cards">"#,
        l("其他推理服务")
    )
    .unwrap();
    for service in rows(&state["registered"])
        .iter()
        .filter(|item| item["kind"] != "ollama")
    {
        render_service(&mut html, service, state, labels, false);
    }
    html.push_str("</div>");
    render_registration(&mut html, state, labels);
    html
}
