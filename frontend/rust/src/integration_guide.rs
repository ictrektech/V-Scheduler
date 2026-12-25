use std::fmt::Write;

use serde_json::{Value, json};

use crate::{escape_markup, field};

const GUIDE: &str = include_str!("integration_guide.html");
const SECTIONS: &[(&str, &str)] = &[
    ("addresses", "接入地址"),
    ("keys", "API Key 设置与修改"),
    ("key-responses", "模型 Key 的请求与响应"),
    ("deepseek", "DeepSeek Flash 调用"),
    ("auto", "Auto 自动选型"),
    ("providers", "模型与上游"),
    ("anthropic-auth", "Anthropic 上游鉴权"),
    ("register", "模型注册 API 与自动能力识别"),
    ("scheduling", "注册调度模式与直接放行"),
    ("reference", "完整 API 索引与错误处理"),
    ("online-cards", "在线模型卡片"),
    ("nodes", "节点注册与资源查询"),
    ("token-images", "阿里云 Token Plan 图片生成与编辑"),
    ("application-backends", "为接入应用指定执行节点"),
    ("remote-ollama", "分节点后端"),
    ("lifecycle", "节点、应用、预算与停止的统一流程"),
    ("controls", "计算启动与停止 API"),
    ("queue", "推理等待队列"),
    ("residency", "模型驻留与卸载"),
    ("diagnostics", "诊断日志"),
];

fn label(labels: &Value, key: &str) -> String {
    escape_markup(labels[key].as_str().unwrap_or(key))
}

fn available_labels() -> Value {
    let mut labels: Vec<_> = GUIDE
        .split("{@label:")
        .skip(1)
        .filter_map(|part| part.split_once("@}").map(|(key, _)| key))
        .chain(SECTIONS.iter().map(|(_, name)| *name))
        .chain(std::iter::once("兼容"))
        .collect();
    labels.sort_unstable();
    labels.dedup();
    json!(labels)
}

fn navigation(labels: &Value) -> String {
    SECTIONS.iter().fold(String::new(), |mut nav, (id, key)| {
        write!(
            nav,
            "<li><button type=\"button\" class=\"quiet\" data-action=\"jump\" data-value=\"{id}\" data-focus=\"{id}\">{}</button></li>",
            label(labels, key)
        )
        .unwrap();
        nav
    })
}

fn endpoints(items: &Value, labels: &Value, host: &str) -> String {
    let mut body = String::new();
    let compatibility = label(labels, "兼容");
    for item in items.as_array().into_iter().flatten() {
        let name = escape_markup(field(&item["name"]));
        let internal = escape_markup(field(&item["internal"]));
        let suffix = escape_markup(field(&item["path"]));
        let port = if let Some(port) = item["host_port"].as_u64() {
            port.to_string()
        } else {
            escape_markup(field(&item["host_port"]))
        };
        write!(
            body,
            "<tr><td>{name}</td><td><code>{internal}{suffix}</code></td><td>"
        )
        .unwrap();
        let aliases = item["aliases"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let old = item["compatibility_aliases"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for alias in aliases {
            write!(
                body,
                "<div><code>{}</code></div>",
                escape_markup(field(alias))
            )
            .unwrap();
        }
        for alias in old {
            write!(
                body,
                "<div>{compatibility}：<code>{}</code></div>",
                escape_markup(field(alias))
            )
            .unwrap();
        }
        if aliases.is_empty() && old.is_empty() {
            body.push_str("<span>—</span>");
        }
        write!(
            body,
            "</td><td><code>http://{host}:{port}{suffix}</code></td></tr>"
        )
        .unwrap();
    }
    body
}

fn render(items: &Value, labels: &Value, host: &str) -> String {
    let mut guide = GUIDE;
    let mut html = String::with_capacity(GUIDE.len());
    let host = escape_markup(if host.is_empty() { "<vos-host>" } else { host });
    while let Some((literal, slot)) = guide.split_once("{@") {
        html.push_str(literal);
        let Some((marker, rest)) = slot.split_once("@}") else {
            html.push_str("{@");
            html.push_str(slot);
            return html;
        };
        guide = rest;
        match marker {
            "navigation" => html.push_str(&navigation(labels)),
            "endpoints" => html.push_str(&endpoints(items, labels, &host)),
            "host" => html.push_str(&host),
            key => html.push_str(&label(labels, key.strip_prefix("label:").unwrap_or(key))),
        }
    }
    html.push_str(guide);
    html
}

pub fn update(raw: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(raw) else {
        return Value::Null;
    };
    let event = &input["event"];
    let mut items = input["state"].clone();
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => return available_labels(),
        "load" => effects
            .push(json!({"kind":"request","path":"/api/v1/integration","event":{"type":"loaded"}})),
        "loaded" if event["ok"] == true => items = event["value"]["endpoints"].clone(),
        "jump" => {
            let id = field(&event["value"]);
            if SECTIONS.iter().any(|(section, _)| *section == id) {
                effects.push(json!({"kind":"focus","target":format!("integration-{id}"),"event":{"type":"focused"}}));
            }
        }
        _ => {}
    }
    json!({"state":items,"html":render(&items,&input["labels"],field(&input["context"]["host"])),"effects":effects})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_current_ports_and_escapes_catalog_values() {
        let requests = json!({"event":{"type":"loaded","ok":true,"value":{
            "endpoints":[{"name":"<node backend>","host_port":6005,"internal":"v-scheduler-node-backend:6005","path":"/v1",
                         "compatibility_aliases":["<old>"]}]
        }},"context":{"host":"host.example"},"labels":{"应用接入":"Application integration","兼容":"Compatibility"}});
        let update = update(requests.to_string().as_bytes());
        let html = update["html"].as_str().unwrap();
        assert!(html.contains("Application integration"));
        assert!(html.contains("&lt;node backend&gt;"));
        assert!(html.contains("v-scheduler-node-backend:6005/v1"));
        assert!(html.contains("http://host.example:6005/v1"));
        assert!(html.contains("Compatibility：<code>&lt;old&gt;</code>"));
        assert!(!html.contains("{@"));
        for (id, _) in SECTIONS {
            assert!(html.contains(&format!("id=\"integration-{id}\"")));
        }
    }
}
