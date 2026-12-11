use crate::{escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const PATH: &str = "/api/v1/inference-queue";
const LABELS: &[&str] = &[
    "推理等待队列",
    "刷新",
    "交互请求优先；后台请求随等待时间提升优先级。仅显示当前身份可见的请求。",
    "位置",
    "模型 / 应用",
    "优先级",
    "等待",
    "原因",
    "操作",
    "高优先级",
    "交互",
    "后台",
    "取消",
    "没有等待中的推理请求",
    "正在读取推理等待队列…",
    "暂时无法刷新推理等待队列。",
    "连接恢复后可重试，输入已保留。",
    "取消推理请求失败，请刷新队列后重试。",
];

fn cell(value: &Value) -> String {
    if value.is_number() {
        value.to_string()
    } else {
        escape_markup(field(value))
    }
}

fn encode_segment(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>, enabled: bool) {
    if enabled && state["busy"] != true {
        state["busy"] = json!(true);
        effects.push(json!({"kind":"request","path":PATH,"event":{"type":"read"}}));
    }
}

fn cancelling(queue: &Value, id: &Value) -> bool {
    queue["cancelling"]
        .as_array()
        .is_some_and(|ids| ids.contains(id))
}

pub(crate) fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let event = &input["event"];
    let enabled = input["context"]["enabled"] == true;
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({});
    }
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => return json!(LABELS),
        "load" | "poll" | "refresh" => refresh(&mut state, &mut effects, enabled),
        "read" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                state["items"] = event["value"]["items"].clone();
                state["loaded"] = json!(true);
                state["error"] = Value::Null;
            } else if event["session"] != true {
                state["error"] = json!("暂时无法刷新推理等待队列。");
            }
        }
        "cancel" if enabled => {
            let id = field(&event["value"]);
            let listed = state["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["request_id"] == id));
            if listed && !id.is_empty() && !cancelling(&state, &event["value"]) {
                if !state["cancelling"].is_array() {
                    state["cancelling"] = json!([]);
                }
                state["cancelling"].as_array_mut().unwrap().push(json!(id));
                effects.push(json!({"kind":"request","method":"DELETE",
                    "path":format!("{PATH}/{}",encode_segment(id)),
                    "event":{"type":"cancelled","request":id}}));
            }
        }
        "cancelled" => {
            if let Some(ids) = state["cancelling"].as_array_mut() {
                ids.retain(|id| id != &event["request"]);
            }
            if event["ok"] == true {
                // Discard any older poll rather than showing a request that has just been cancelled.
                if let Some(items) = state["items"].as_array_mut() {
                    items.retain(|item| item["request_id"] != event["request"]);
                }
                state["error"] = Value::Null;
                if state["busy"] == true {
                    state["refresh_after_read"] = json!(true);
                } else {
                    refresh(&mut state, &mut effects, enabled);
                }
            } else {
                state["error"] = json!(if event["session"] == true {
                    "连接恢复后可重试，输入已保留。"
                } else {
                    "取消推理请求失败，请刷新队列后重试。"
                });
            }
        }
        _ => {}
    }
    if event["type"] == "read" && state["refresh_after_read"] == true {
        state["refresh_after_read"] = Value::Null;
        // The read began before cancellation, so it cannot replace the current queue.
        state["items"] = input["state"]["items"].clone();
        refresh(&mut state, &mut effects, enabled);
    }
    let html = render(&state, &input["labels"], enabled);
    json!({"state":state,"effects":effects,"html":html})
}

fn render(queue: &Value, labels: &Value, enabled: bool) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let disabled = if queue["busy"] == true || !enabled {
        " disabled"
    } else {
        ""
    };
    let mut html = format!(
        "<section class=\"section panel\"><div class=\"section-head\"><h2>{}</h2><button type=\"button\" class=\"quiet\" data-action=\"refresh\" data-focus=\"refresh\"{disabled}>{}</button></div><p>{}</p>",
        label("推理等待队列"),
        label("刷新"),
        label("交互请求优先；后台请求随等待时间提升优先级。仅显示当前身份可见的请求。")
    );
    if let Some(error) = queue["error"].as_str() {
        write!(html, "<p role=\"status\">{}</p>", label(error)).unwrap();
    }
    html.push_str("<div class=\"table-wrap\"><table><thead><tr>");
    for column in ["位置", "模型 / 应用", "优先级", "等待", "原因", "操作"] {
        write!(html, "<th>{}</th>", label(column)).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    let items = queue["items"].as_array().map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        let state = if queue["loaded"] == true {
            "没有等待中的推理请求"
        } else {
            "正在读取推理等待队列…"
        };
        write!(html, "<tr><td colspan=\"6\">{}</td></tr>", label(state)).unwrap();
    }
    for item in items {
        let priority = match field(&item["priority"]) {
            "high" => "高优先级",
            "interactive" => "交互",
            _ => "后台",
        };
        let wait = item["wait_ms"]
            .as_f64()
            .map(|wait| format!("{:.1}s", wait / 1000.0))
            .unwrap_or_else(|| "—".to_owned());
        let id = cell(&item["request_id"]);
        let disabled = if !enabled || cancelling(queue, &item["request_id"]) {
            " disabled"
        } else {
            ""
        };
        write!(
            html,
            "<tr><td>{}</td><td>{}<small>{}</small></td><td>{}</td><td>{wait}</td><td>{}</td><td><button type=\"button\" class=\"quiet\" data-action=\"cancel\" data-value=\"{id}\" data-focus=\"cancel:{id}\"{disabled}>{}</button></td></tr>",
            cell(&item["position"]),cell(&item["model_id"]),cell(&item["app_id"]),label(priority),
            cell(&item["reason"]), label("取消")
        ).unwrap();
    }
    html.push_str("</tbody></table></div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_escapes_metadata_and_cancels_the_selected_request() {
        let state = json!({"busy":true,"items":[{"position":1,"model_id":"<model>",
            "app_id":"app&tools","priority":"high","wait_ms":2240,"reason":"等待","request_id":"id/\"安全"}]});
        let html = render(&state, &json!({}), true);
        assert!(html.contains("&lt;model&gt;<small>app&amp;tools</small>"));
        assert!(html.contains("<td>高优先级</td><td>2.2s</td>"));
        assert!(html.contains("data-focus=\"cancel:id/&quot;安全\""));
        let run = |state: Value, event: Value| {
            update(
                json!({"state":state,"event":event,
            "context":{"enabled":true}})
                .to_string()
                .as_bytes(),
            )
        };
        let cancel = run(state.clone(), json!({"type":"cancel","value":"id/\"安全"}));
        assert_eq!(cancel["effects"][0]["method"], "DELETE");
        assert_eq!(
            cancel["effects"][0]["path"],
            format!("{PATH}/id%2F%22%E5%AE%89%E5%85%A8")
        );
        let finished = run(
            cancel["state"].clone(),
            json!({"type":"cancelled","ok":true,"request":"id/\"安全"}),
        );
        assert_eq!(finished["state"]["items"], json!([]));
        let stale = run(
            finished["state"].clone(),
            json!({"type":"read","ok":true,"value":{"items":state["items"]}}),
        );
        assert_eq!(stale["state"]["items"], json!([]));
        assert_eq!(stale["effects"][0]["path"], PATH);
    }
}
