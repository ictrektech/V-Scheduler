use crate::{escape_markup, field};
use serde_json::Value;
use std::fmt::Write;

fn cell(value: &Value) -> String {
    if value.is_number() {
        value.to_string()
    } else {
        escape_markup(field(value))
    }
}

pub(crate) fn render(input: &[u8]) -> Value {
    let Ok(queue) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let label = |key: &str| escape_markup(field(&queue["labels"][key]));
    let items = queue["items"].as_array().map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        let state = if queue["loaded"] == true {
            "empty"
        } else {
            "loading"
        };
        return format!("<tr><td colspan=\"6\">{}</td></tr>", label(state)).into();
    }
    let mut html = String::new();
    for item in items {
        let priority = match field(&item["priority"]) {
            "high" => "high",
            "interactive" => "interactive",
            _ => "background",
        };
        let wait = item["wait_ms"]
            .as_f64()
            .map(|wait| format!("{:.1}s", wait / 1000.0))
            .unwrap_or_else(|| "—".to_owned());
        write!(
            html,
            "<tr><td>{}</td><td>{}<small>{}</small></td><td>{}</td><td>{wait}</td><td>{}</td><td><button type=\"button\" class=\"quiet\" data-queue-request=\"{}\">{}</button></td></tr>",
            cell(&item["position"]),
            cell(&item["model_id"]),
            cell(&item["app_id"]),
            label(priority),
            cell(&item["reason"]),
            cell(&item["request_id"]),
            label("cancel")
        ).unwrap();
    }
    html.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_waits_actions_and_safe_queue_metadata() {
        let state = json!({
            "labels":{"cancel":"取消","empty":"无请求","high":"高优先级","loading":"读取中"},
            "items":[{"position":1,"model_id":"<model>","app_id":"app&tools","priority":"high",
                "wait_ms":2240,"reason":"等待","request_id":"id\"safe"}],
        });
        let html = render(state.to_string().as_bytes());
        let html = html.as_str().unwrap();
        assert!(html.contains("<td>1</td>"));
        assert!(html.contains("&lt;model&gt;<small>app&amp;tools</small>"));
        assert!(html.contains("<td>高优先级</td><td>2.2s</td>"));
        assert!(html.contains("data-queue-request=\"id&quot;safe\">取消"));
        assert_eq!(
            render(r#"{"loaded":true,"labels":{"empty":"无请求"}}"#.as_bytes()),
            "<tr><td colspan=\"6\">无请求</td></tr>"
        );
    }
}
