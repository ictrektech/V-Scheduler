use crate::{encode_path_segment, escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const ALIASES: &str = "/api/v1/aliases";
const CONTAINERS: &str = "/api/v1/containers";
const DESCRIPTION: &str = "已绑定的模型会阻止删除；解除引用不会停止外部容器。";
const LABELS: &[&str] = &[
    "别名与引用",
    "模型别名",
    "别名",
    "创建别名",
    "删除",
    "容器引用",
    DESCRIPTION,
    "引用计数",
    "绑定",
    "解除引用",
];

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>) {
    if state["busy"] != true {
        state["busy"] = json!(true);
        effects.push(
            json!({"kind":"requests","requests":[{"path":ALIASES},{"path":CONTAINERS}],
            "event":{"type":"loaded"}}),
        );
    }
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let enabled = input["context"]["enabled"] == true;
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"count":1});
    }
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => return json!(LABELS),
        "load" | "refresh" if enabled => refresh(&mut state, &mut effects),
        "loaded" => {
            state["busy"] = json!(false);
            state["error"] = event["message"].clone();
            if event["ok"] == true {
                state["aliases"] = event["value"][0].clone();
                state["bindings"] = event["value"][1].clone();
            }
        }
        field @ ("alias" | "target" | "container" | "model" | "count") => {
            state[field] = event["value"].clone()
        }
        action @ ("create" | "delete" | "bind" | "unbind") if enabled && state["busy"] != true => {
            if let Some(request) = mutate(action, &state, event) {
                state["busy"] = json!(true);
                state["error"] = Value::Null;
                effects.push(request);
            }
        }
        "saved" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                if event["created_alias"].is_string() && event["created_alias"] == state["alias"] {
                    state["alias"] = Value::Null;
                }
                if enabled {
                    refresh(&mut state, &mut effects);
                }
            } else {
                state["error"] = event["message"].clone();
            }
        }
        _ => {}
    }
    json!({"html":render(&state,&input["labels"]),"state":state,"effects":effects})
}

fn mutate(action: &str, state: &Value, event: &Value) -> Option<Value> {
    let id = field(&event["value"]);
    let valid = |input| {
        state[input]
            .as_str()
            .filter(|value| !value.trim().is_empty())
    };
    let request = match action {
        "create" => {
            let alias = valid("alias")?;
            json!({"path":ALIASES,"body":{"alias":alias,"target_model_id":valid("target")?},
                "method":"POST","event":{"type":"saved","created_alias":alias}})
        }
        "delete" if rows(&state["aliases"]).iter().any(|row| row["alias"] == id) => {
            json!({"path":format!("{ALIASES}/{}",encode_path_segment(id)),"method":"DELETE","event":{"type":"saved"}})
        }
        "bind" => {
            let count = state["count"]
                .as_f64()
                .filter(|value| *value >= 1.0 && value.fract() == 0.0)?;
            json!({"path":format!("{CONTAINERS}/bind"),"body":{"container_id":valid("container")?,
                "model_id":valid("model")?,"ref_count":count as u64},"method":"POST","event":{"type":"saved"}})
        }
        "unbind"
            if rows(&state["bindings"])
                .iter()
                .any(|row| row["container_id"] == id) =>
        {
            json!({"path":format!("{CONTAINERS}/unbind"),"body":{"container_id":id},"method":"DELETE","event":{"type":"saved"}})
        }
        _ => return None,
    };
    let mut request = request;
    request["kind"] = json!("request");
    Some(request)
}

fn render(state: &Value, labels: &Value) -> String {
    let label = |text: &str| escape_markup(labels[text].as_str().unwrap_or(text));
    let text = |value: &Value| escape_markup(field(value));
    let disabled = if state["busy"] == true {
        " disabled"
    } else {
        ""
    };
    let mut html = format!(
        r#"<section class="panel hub-card"><h2>{}</h2>"#,
        label("别名与引用")
    );
    let error = text(&state["error"]);
    if !error.is_empty() {
        write!(html, r#"<p class="error" role="alert">{error}</p>"#).unwrap();
    }
    write!(html,r#"<h3>{}</h3><form class="hub-toolbar" data-submit="create"><input data-action="alias" data-event="input" data-focus="alias" required placeholder="{}" value="{}"><input data-action="target" data-event="input" data-focus="alias-target" required placeholder="hf://org/repo" value="{}"><button type="submit"{disabled}>{}</button></form><div class="hub-file-list" data-scroll="aliases">"#,
        label("模型别名"),label("别名"),text(&state["alias"]),text(&state["target"]),label("创建别名")).unwrap();
    for alias in rows(&state["aliases"]) {
        let name = text(&alias["alias"]);
        write!(html,r#"<div><code>{name} → {}</code><button type="button" data-action="delete" data-value="{name}"{disabled}>{}</button></div>"#,
            text(&alias["target_model_id"]),label("删除")).unwrap();
    }
    let count = state["count"]
        .as_f64()
        .map_or_else(String::new, |value| value.to_string());
    write!(html,r#"</div><h3>{}</h3><p>{}</p><form class="hub-toolbar" data-submit="bind"><input data-action="container" data-event="input" data-focus="container" required placeholder="container_id" value="{}"><input data-action="model" data-event="input" data-focus="container-model" required placeholder="hf://org/repo" value="{}"><input data-action="count" data-event="input" data-focus="reference-count" type="number" min="1" required aria-label="{}" value="{count}"><button type="submit"{disabled}>{}</button></form><div class="hub-file-list" data-scroll="containers">"#,
        label("容器引用"),label(DESCRIPTION),text(&state["container"]),text(&state["model"]),
        label("引用计数"),label("绑定")).unwrap();
    for binding in rows(&state["bindings"]) {
        let id = text(&binding["container_id"]);
        let count = binding["ref_count"].as_u64().unwrap_or_default();
        write!(html,r#"<div><code>{id} → {} × {count}</code><button type="button" data-action="unbind" data-value="{id}"{disabled}>{}</button></div>"#,
            text(&binding["model_id"]),label("解除引用")).unwrap();
    }
    html.push_str("</div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mutates_only_persisted_reference_rows_and_encodes_alias_id() {
        let state = json!({"aliases":[{"alias":"fixture/path"}],
            "bindings":[{"container_id":"b/k"}]});
        let delete = mutate("delete", &state, &json!({"value":"fixture/path"})).unwrap();
        assert_eq!(delete["path"], "/api/v1/aliases/fixture%2Fpath");
        assert_eq!(delete["method"], "DELETE");
        let unbind = mutate("unbind", &state, &json!({"value":"b/k"})).unwrap();
        assert_eq!(unbind["body"], json!({"container_id":"b/k"}));
        assert!(mutate("unbind", &state, &json!({"value":"unknown"})).is_none());
    }
}
