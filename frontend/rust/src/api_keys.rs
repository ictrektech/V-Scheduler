use crate::{encode_path_segment, escape_markup, field, first_nonempty};
use serde_json::{Value, json};
use std::fmt::Write;

const PERSONAL: &str = "/api/v1/api-keys";
const MODEL: &str = "/api/v1/models/access-key";
const OWNER: &str = "模型 Key 所属的 VOS 账户不可用。";
const DESCRIPTION: &str =
    "外部 Agent 使用 Key 调用；VOS 账户鉴权继续可用。Key 只允许推理和查询模型，不允许管理配置。";
const PERSONAL_DESCRIPTION: &str =
    "个人 Key 的模型权限跟随所属 VOS 用户，账户停用或 Key 撤销后无法再访问私有模型。";
const MODEL_DESCRIPTION: &str =
    "模型专用 Key 仅授权选中的私有模型；public 模型无需 Key，也接受有效或任意填写的 Key。";
const AUTO_DESCRIPTION: &str =
    "只要还有有效的 Auto 专用 Key，匿名 Auto 调用就会关闭。VOS 登录和个人 Key 仍可调用。";
const CLIENT_MODEL: &str = "在客户端选择 OpenAI 兼容接口，并填写下列三项。";
const CLIENT_PERSONAL: &str =
    "在客户端选择 OpenAI 兼容接口，填写下列地址和 Key。模型 ID 从该 Key 可见的模型列表中选择。";
const LAN_URL: &str = "从远程入口打开时，将 Base URL 的主机名改成客户端可访问的 VOS 局域网地址。";
const SECRET_ONCE: &str = "请立即复制，关闭后将无法再次查看完整 Key。";
const AUTH_HEADERS: &str = "OpenAI 使用 Authorization: Bearer KEY；Anthropic 使用 x-api-key: KEY。";
const RECOVER: &str = "正在恢复 VOS 会话，已加载的数据仍可查看。";
const RETRY: &str = "连接恢复后可重试，输入已保留。";
const STALE_LIST: &str = "Key 操作已成功，暂时无法刷新列表。";
const COPY_ERROR: &str = "无法自动复制，请选中文本后手动复制。";
const GENERIC_ERROR: &str = "Key 操作失败，请稍后重试。";
const ERRORS: &[(u64, &str)] = &[
    (403, "当前账户没有管理此 Key 的权限。"),
    (404, "所选模型或 Key 已不存在，请重新打开面板。"),
    (409, "当前配置已变更，或所填 Key 已被使用或撤销。"),
    (422, "Key 设置无效，请检查输入后重试。"),
    (503, "暂时无法验证 VOS 账户或保存 Key，请稍后重试。"),
];
const LABELS: &[&str] = &[
    "Auto 访问 Key",
    "模型访问 Key",
    "API Key 管理",
    "关闭",
    DESCRIPTION,
    "个人 Key",
    "模型专用 Key",
    RECOVER,
    PERSONAL_DESCRIPTION,
    AUTO_DESCRIPTION,
    MODEL_DESCRIPTION,
    "模型",
    "选择模型",
    "Key 名称",
    "例如：外部 Agent",
    "有效期",
    "不设到期时间",
    "天",
    "生成 Key",
    "使用自定义 Key",
    "访问 Key（至少 16 个字符）",
    "新增自定义 Key",
    "局域网客户端配置",
    CLIENT_MODEL,
    CLIENT_PERSONAL,
    "复制 Base URL",
    "复制 Key",
    "模型 ID",
    "复制模型 ID",
    LAN_URL,
    SECRET_ONCE,
    "已复制",
    AUTH_HEADERS,
    "我的 Key",
    "此模型的 Key",
    "还没有 API Key。",
    "可用",
    "已撤销",
    "Key 已过期",
    "创建时间",
    "撤销",
    "确认撤销",
    "取消",
    OWNER,
    RETRY,
    STALE_LIST,
    COPY_ERROR,
    GENERIC_ERROR,
];

fn entries(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn model_id(model: &Value) -> String {
    format!(
        "{}/{}",
        field(&model["upstream_id"]),
        first_nonempty(&model["key_model_id"], &model["id"])
    )
}

fn active_model(state: &Value) -> Option<&Value> {
    let selected = field(&state["model"]);
    entries(&state["models"])
        .iter()
        .find(|model| model_id(model) == selected)
}

fn model_mode(state: &Value) -> bool {
    state["mode"] == "model"
}

fn locked(state: &Value) -> bool {
    state["busy"] == true || state["recovering"] == true || state["ready"] != true
}

fn clear_result(state: &mut Value) {
    state["connection"] = Value::Null;
    state["copied"] = json!(false);
}

fn model_path(model: &Value, id: Option<&str>) -> String {
    let query = |key| encode_path_segment(field(&model[key]));
    let mut path = format!(
        "{MODEL}?upstream_id={}&model={}",
        query("upstream_id"),
        query("qualified")
    );
    if let Some(id) = id {
        write!(path, "&key_id={}", encode_path_segment(id)).unwrap();
    }
    path
}

fn request(state: &Value, path: &str, method: &str, body: Option<Value>, done: &str) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,
        "event":{"type":done,"generation":state["generation"]}});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}

fn load_catalog(state: &mut Value, effects: &mut Vec<Value>) {
    state["busy"] = json!(true);
    effects.push(request(state, "/api/v1/models", "GET", None, "catalog"));
}

fn finish_read(state: &mut Value) {
    state["recovering"] = json!(false);
    state["ready"] = json!(true);
    state["busy"] = json!(false);
    state["after_write"] = json!(false);
}

fn failure(state: &mut Value, event: &Value, effects: &mut Vec<Value>, write: bool) {
    let status = event["status"].as_u64();
    let owner = status == Some(401) && event["code"] == "KEY_OWNER_UNAVAILABLE";
    let recover = !owner && event["session"] == true;
    state["recovering"] = json!(recover);
    state["busy"] = json!(false);
    let diagnostic = if recover {
        "AUTH_REQUEST_REJECTED".to_owned()
    } else {
        status.map_or_else(
            || "API_KEY_OPERATION_FAILED".into(),
            |status| format!("API_KEY_HTTP_{status}"),
        )
    };
    effects.push(json!({"kind":"notify","name":"diagnostic","value":diagnostic}));
    if recover {
        if write {
            state["error"] = json!(RETRY);
        }
        return;
    }
    state["error"] = json!(if state["after_write"] == true {
        STALE_LIST
    } else if owner {
        OWNER
    } else {
        ERRORS
            .iter()
            .find(|(code, _)| Some(*code) == status)
            .map_or(GENERIC_ERROR, |(_, message)| *message)
    });
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(
            LABELS
                .iter()
                .copied()
                .chain(ERRORS.iter().map(|(_, text)| *text))
                .collect::<Vec<_>>()
        );
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"generation":0});
    }
    let generation = state["generation"].as_u64().unwrap_or_default();
    let stale = event["generation"]
        .as_u64()
        .is_some_and(|reply| reply != generation);
    let mut effects = Vec::new();
    if kind == "open" && state["open"] != true {
        let model = field(&event["value"]);
        let contextual = !model.is_empty();
        state = json!({"generation":generation + 1,"open":true,"model":model,
            "mode":if contextual {"model"} else {"personal"},"contextual":contextual,
            "days":0,"lan":input["context"]["default_lan"]});
        load_catalog(&mut state, &mut effects);
        effects.push(request(&state, "/api/v1/status", "GET", None, "lan"));
    } else if kind == "close" {
        state = json!({"generation":generation + 1});
    } else if state["open"] == true && !stale {
        handle(kind, event, &mut state, &mut effects);
    }
    let html = if state["open"] == true {
        render(&state, &input["labels"])
    } else {
        String::new()
    };
    json!({"state":state,"html":html,"effects":effects})
}

fn handle(kind: &str, event: &Value, state: &mut Value, effects: &mut Vec<Value>) {
    match kind {
        "lan" if event["ok"] == true => state["lan"] = event["value"].clone(),
        "poll" if state["recovering"] == true && state["busy"] != true => {
            load_catalog(state, effects)
        }
        "catalog" if event["ok"] == true => {
            state["models"] = json!(
                entries(&event["value"]["models"])
                    .iter()
                    .filter(|model| model["visibility_manageable"] == true)
                    .collect::<Vec<_>>()
            );
            let path = if !model_mode(state) {
                Some(PERSONAL.to_owned())
            } else {
                active_model(state).map(|model| model_path(model, None))
            };
            if let Some(path) = path {
                effects.push(request(state, &path, "GET", None, "list"));
            } else {
                state["keys"] = json!([]);
                finish_read(state);
            }
        }
        "list" if event["ok"] == true => {
            let mut keys = entries(&event["value"]["keys"])
                .iter()
                .filter(|key| model_mode(state) || !key["models"].is_array())
                .collect::<Vec<_>>();
            keys.sort_by(|a, b| {
                (b["active"] == true)
                    .cmp(&(a["active"] == true))
                    .then_with(|| field(&b["created_at"]).cmp(field(&a["created_at"])))
            });
            state["keys"] = json!(keys);
            finish_read(state);
        }
        "catalog" | "list" => failure(state, event, effects, false),
        "mode" | "model"
            if state["busy"] != true
                && state["recovering"] != true
                && state["contextual"] != true =>
        {
            state[kind] = event["value"].clone();
            clear_result(state);
            for field in ["confirm", "name", "supplied", "error"] {
                state[field] = Value::Null;
            }
            state["keys"] = json!([]);
            state["days"] = json!(0);
            state["ready"] = json!(false);
            load_catalog(state, effects);
        }
        "name" | "days" | "supplied" => state[kind] = event["value"].clone(),
        "confirm" if !locked(state) => state["confirm"] = event["value"].clone(),
        "unconfirm" => state["confirm"] = Value::Null,
        "create" | "custom" | "revoke" if !locked(state) => {
            if let Some(effect) = mutation(kind, state, event) {
                clear_result(state);
                state["error"] = Value::Null;
                state["busy"] = json!(true);
                effects.push(effect);
            }
        }
        "created" | "revoked" if event["ok"] == true => {
            if kind == "revoked" {
                state["confirm"] = Value::Null;
            } else {
                state["name"] = Value::Null;
                state["supplied"] = Value::Null;
                if let Some(secret) = event["value"]["api_key"]
                    .as_str()
                    .filter(|key| !key.is_empty())
                {
                    state["connection"] = json!({"key":secret,"model":active_model(state).filter(|_|model_mode(state))
                        .map(|model| field(&model["qualified"]))});
                    effects.push(json!({"kind":"focus","target":"key-connection","block":"nearest","event":{"type":"focused"}}));
                }
            }
            state["after_write"] = json!(true);
            load_catalog(state, effects);
        }
        "created" | "revoked" => failure(state, event, effects, true),
        "copy" if !state["connection"].is_null() => {
            let value = match field(&event["value"]) {
                "base" => &state["lan"],
                "key" => &state["connection"]["key"],
                "model" => &state["connection"]["model"],
                _ => &Value::Null,
            };
            if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
                effects.push(json!({"kind":"copy","text":text,"event":{"type":"copied","generation":state["generation"]}}));
            }
        }
        "copied" if event["ok"] == true => state["copied"] = json!(true),
        "copied" => state["error"] = json!(COPY_ERROR),
        _ => {}
    }
}

fn mutation(kind: &str, state: &Value, event: &Value) -> Option<Value> {
    let model = if model_mode(state) {
        Some(active_model(state)?)
    } else {
        None
    };
    if kind == "revoke" {
        let id = event["value"].as_str()?;
        if state["confirm"] != id
            || !entries(&state["keys"])
                .iter()
                .any(|key| key["active"] == true && key["id"] == id)
        {
            return None;
        }
        let path = model.map_or_else(
            || format!("{PERSONAL}/{}", encode_path_segment(id)),
            |model| model_path(model, Some(id)),
        );
        return Some(request(state, &path, "DELETE", None, "revoked"));
    }
    let name = field(&state["name"]);
    if name.trim().is_empty() || name.encode_utf16().count() > 80 {
        return None;
    }
    let expiry = field(&state["days"]).parse::<u64>().unwrap_or_default();
    if ![0, 30, 90, 365].contains(&expiry) {
        return None;
    }
    let mut body = json!({"name":name,"expires_in_days":expiry});
    if let Some(model) = model {
        body["upstream_id"] = model["upstream_id"].clone();
        body["model"] = model["qualified"].clone();
    }
    if kind == "custom" {
        model?;
        let secret = field(&state["supplied"]);
        if !(16..=512).contains(&secret.encode_utf16().count()) {
            return None;
        }
        body["access_key"] = json!(secret);
    }
    Some(request(
        state,
        if model.is_some() { MODEL } else { PERSONAL },
        "POST",
        Some(body),
        "created",
    ))
}

fn render(state: &Value, labels: &Value) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let text = |value: &Value| escape_markup(field(value));
    let contextual = state["contextual"] == true;
    let is_model = model_mode(state);
    let active = active_model(state);
    let blocked = if locked(state) { " disabled" } else { "" };
    let mut html = format!(
        r#"<div class="title"><h2>{}</h2><button type="button" class="quiet" data-action="close" aria-label="{}">×</button></div><p>{}</p>"#,
        label(if contextual {
            if state["model"] == "auto/auto" {
                "Auto 访问 Key"
            } else {
                "模型访问 Key"
            }
        } else {
            "API Key 管理"
        }),
        label("关闭"),
        label(DESCRIPTION)
    );
    if !contextual {
        let disabled = if state["busy"] == true || state["recovering"] == true {
            " disabled"
        } else {
            ""
        };
        write!(html,r#"<div class="tabs"><button type="button" data-action="mode" data-focus="personal" class="quiet" data-value="personal" aria-pressed="{}"{disabled}>{}</button><button type="button" class="quiet" data-action="mode" data-focus="model-mode" data-value="model" aria-pressed="{is_model}"{disabled}>{}</button></div>"#,
            !is_model,label("个人 Key"),label("模型专用 Key")).unwrap();
    }
    if let Some(error) = state["error"].as_str() {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            label(error)
        )
        .unwrap();
    }
    if state["recovering"] == true {
        write!(html, r#"<p role="status">{}</p>"#, label(RECOVER)).unwrap();
    }
    if !is_model {
        write!(html, "<p>{}</p>", label(PERSONAL_DESCRIPTION)).unwrap();
    } else {
        let disabled = if contextual { " disabled" } else { blocked };
        let placeholder = if active.is_none() { " selected" } else { "" };
        write!(html,r#"<section><p>{}</p><label>{}<select data-action="model" data-focus="model"{disabled}><option value="" disabled{placeholder}>{}</option>"#,
            label(if state["model"] == "auto/auto" {AUTO_DESCRIPTION} else {MODEL_DESCRIPTION}),
            label("模型"),label("选择模型")).unwrap();
        for model in entries(&state["models"]) {
            let id = model_id(model);
            let selected = if state["model"] == id {
                " selected"
            } else {
                ""
            };
            let visibility = field(&model["effective_visibility"]);
            let visibility = if visibility.is_empty() {
                String::new()
            } else {
                format!(" · {}", escape_markup(visibility))
            };
            write!(
                html,
                r#"<option value="{}"{selected}>{}{visibility}</option>"#,
                escape_markup(&id),
                text(&model["qualified"])
            )
            .unwrap();
        }
        html.push_str("</select></label></section>");
    }
    let name = field(&state["name"]);
    let create_disabled = if locked(state) || name.trim().is_empty() {
        " disabled"
    } else {
        ""
    };
    if !is_model || active.is_some() {
        write!(html,r#"<form data-submit="create"><label>{}<input data-action="name" data-event="input" data-focus="name" required maxlength="80" placeholder="{}" value="{}"></label><label>{}<select data-action="days" data-focus="days">"#,
            label("Key 名称"),label("例如：外部 Agent"),escape_markup(name),label("有效期")).unwrap();
        let configured_days = state["days"]
            .as_u64()
            .or_else(|| field(&state["days"]).parse().ok())
            .unwrap_or_default();
        for days in [0, 30, 90, 365] {
            let selected = if days == configured_days {
                " selected"
            } else {
                ""
            };
            let title = if days == 0 {
                label("不设到期时间")
            } else {
                format!("{days} {}", label("天"))
            };
            write!(html, r#"<option value="{days}"{selected}>{title}</option>"#).unwrap();
        }
        write!(html,r#"</select></label><button type="submit" data-focus="create"{create_disabled}>{}</button></form>"#,label("生成 Key")).unwrap();
    }
    if is_model && active.is_some() {
        let supplied = field(&state["supplied"]);
        let disabled = if supplied.encode_utf16().count() < 16 {
            " disabled"
        } else {
            create_disabled
        };
        // The password input's live value is synchronized by the DOM bridge.
        write!(html,r#"<details data-disclosure="custom"><summary>{}</summary><label>{}<input data-action="supplied" data-event="input" data-focus="supplied" data-private-input type="password" autocomplete="off" minlength="16" maxlength="512"></label><button type="button" data-action="custom" data-focus="custom"{disabled}>{}</button></details>"#,
            label("使用自定义 Key"),label("访问 Key（至少 16 个字符）"),label("新增自定义 Key")).unwrap();
    }
    if let Some(secret) = state["connection"]["key"].as_str() {
        let model = field(&state["connection"]["model"]);
        write!(html,r#"<section id="key-connection" data-focus="key-connection" class="new-secret" aria-labelledby="key-lan-title" tabindex="-1"><h3 id="key-lan-title">{}</h3><p>{}</p><dl class="connection-fields">"#,
            label("局域网客户端配置"),label(if model.is_empty() {CLIENT_PERSONAL} else {CLIENT_MODEL})).unwrap();
        for (id, title, value, button) in [
            ("base", "Base URL", field(&state["lan"]), "复制 Base URL"),
            ("key", "API Key", secret, "复制 Key"),
            ("model", "模型 ID", model, "复制模型 ID"),
        ] {
            if id == "model" && value.is_empty() {
                continue;
            }
            write!(html,r#"<dt>{}</dt><dd><code>{}</code><button type="button" class="quiet" data-action="copy" data-focus="copy-{id}" data-value="{id}">{}</button></dd>"#,
                label(title),escape_markup(value),label(button)).unwrap();
        }
        write!(
            html,
            "</dl><p>{}</p><p>{}</p>",
            label(LAN_URL),
            label(SECRET_ONCE)
        )
        .unwrap();
        if state["copied"] == true {
            write!(html, r#"<p role="status">{}</p>"#, label("已复制")).unwrap();
        }
        html.push_str("</section>");
    }
    write!(html, "<p>{}</p>", label(AUTH_HEADERS)).unwrap();
    if !is_model || active.is_some() {
        write!(
            html,
            "<h3>{}</h3>",
            label(if is_model {
                "此模型的 Key"
            } else {
                "我的 Key"
            })
        )
        .unwrap();
        let keys = entries(&state["keys"]);
        if keys.is_empty() && !locked(state) {
            write!(html, "<p>{}</p>", label("还没有 API Key。")).unwrap();
        }
        for key in keys {
            let id = text(&key["id"]);
            let status = if key["active"] == true {
                "可用"
            } else if !field(&key["revoked_at"]).is_empty() {
                "已撤销"
            } else {
                "Key 已过期"
            };
            let expires = if field(&key["expires_at"]).is_empty() {
                label("不设到期时间")
            } else {
                text(&key["expires_display"])
            };
            write!(html,r#"<div class="key-row"><div><strong>{}</strong><code>{}…</code><small>{} · {expires}</small><small>{} {}</small></div>"#,
                text(&key["name"]),text(&key["prefix"]),label(status),label("创建时间"),text(&key["created_display"])).unwrap();
            if state["confirm"] == key["id"] {
                write!(html,r#"<div><button type="button" data-action="revoke" data-value="{id}"{blocked}>{}</button><button type="button" class="quiet" data-action="unconfirm">{}</button></div>"#,
                    label("确认撤销"),label("取消")).unwrap();
            } else if key["active"] == true {
                write!(html,r#"<button type="button" class="quiet" data-action="confirm" data-focus="confirm:{id}" data-value="{id}"{blocked}>{}</button>"#,label("撤销")).unwrap();
            }
            html.push_str("</div>");
        }
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_creation_recovers_without_losing_input_and_drops_late_secrets_after_close() {
        let run = |state: Value, event: Value| {
            update(json!({"state":state,"event":event}).to_string().as_bytes())
        };
        let opened = run(Value::Null, json!({"type":"open","value":"fixture/routed"}));
        let state = opened["state"].clone();
        let models = json!({"models":[{"upstream_id":"fixture", "key_model_id":"routed","qualified":"qualified/☃","visibility_manageable":true}]});
        let catalog = run(
            state,
            json!({"type":"catalog","generation":1,"ok":true,"value":models}),
        );
        assert_eq!(
            catalog["effects"][0]["path"],
            "/api/v1/models/access-key?upstream_id=fixture&model=qualified%2F%E2%98%83"
        );
        let list = run(
            catalog["state"].clone(),
            json!({"type":"list","generation":1,"ok":true,"value":{"keys":[]}}),
        );
        let edit = run(
            list["state"].clone(),
            json!({"type":"name","value":"Own key"}),
        );
        let edit = run(
            edit["state"].clone(),
            json!({"type":"supplied","value":"protected-demo-value"}),
        );
        assert!(!field(&edit["html"]).contains("protected-demo-value"));
        let create = run(edit["state"].clone(), json!({"type":"custom"}));
        assert_eq!(create["effects"][0]["body"]["model"], "qualified/☃");
        let rejected = run(
            create["state"].clone(),
            json!({"type":"created","generation":1,"ok":false,"session":true,"status":401}),
        );
        assert_eq!(rejected["state"]["supplied"], "protected-demo-value");
        assert!(field(&rejected["html"]).contains(RETRY));
        let closed = run(rejected["state"].clone(), json!({"type":"close"}));
        let reopened = run(closed["state"].clone(), json!({"type":"open"}));
        let late = run(
            reopened["state"].clone(),
            json!({"type":"created","generation":1,"ok":true,"value":{"api_key":"must-not-render"}}),
        );
        assert!(!late.to_string().contains("must-not-render"));
    }
}
