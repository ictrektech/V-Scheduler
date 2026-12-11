use crate::{escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const LABELS: &[(&str, &str)] = &[
    ("unknown", "未知"),
    ("profile", "运行配置"),
    ("loading", "正在读取版本…"),
    ("failed", "无法读取当前镜像版本"),
    ("missing", "未提供镜像信息"),
    ("model_hub", "模型仓库"),
    ("source", "镜像信息来自当前安装配置。"),
    ("scheduler", "Scheduler 与界面"),
    ("model-management", "模型管理"),
    ("node-backend", "节点后端"),
    ("router", "Router"),
    ("ollama", "Ollama"),
    ("ollama-qa", "Ollama · 聊天"),
    ("ollama-embedding", "Ollama · 向量"),
    ("ollama-rerank", "Ollama · 重排"),
];

pub(crate) fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let event = &input["event"];
    let mut state = input["state"].clone();
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => return json!(LABELS.iter().map(|(_, label)| label).collect::<Vec<_>>()),
        "load" | "refresh" if state["loading"] != true => {
            state = json!({"loading":true,"failed":false});
            effects.push(
                json!({"kind":"request","path":"/api/v1/version","event":{"type":"version"}}),
            );
        }
        "version" if event["ok"] == true => {
            state = json!({"loading":false,"failed":false,"info":event["value"]});
        }
        "version" => {
            effects.push(json!({"kind":"request","path":"/setup","event":{"type":"setup"}}));
        }
        "setup" => {
            state = json!({"loading":false,"failed":true,
                "info":{"version":event["value"]["data"]["version"],"images":[]}});
        }
        _ => {}
    }
    let labels = LABELS
        .iter()
        .map(|(key, text)| (*key, input["labels"][*text].as_str().unwrap_or(text)))
        .collect::<std::collections::BTreeMap<_, _>>();
    json!({"html":render(&state, &labels),"state":state,"effects":effects})
}

fn render(state: &Value, labels: &std::collections::BTreeMap<&str, &str>) -> String {
    let label = |key: &str| escape_markup(labels.get(key).copied().unwrap_or_default());
    if state["loading"] == true {
        return format!("<p role=\"status\">{}</p>", label("loading"));
    }
    let info = &state["info"];
    let version = match field(&info["version"]) {
        "" => label("unknown"),
        version => format!("v{}", escape_markup(version)),
    };
    let profile = match field(&info["profile"]) {
        "" => label("unknown"),
        profile => escape_markup(profile),
    };
    let mut html = format!(
        "<dl class=\"version-summary\"><div><dt>VOS App</dt><dd>{version}</dd></div><div><dt>{}</dt><dd>{profile}</dd></div></dl>",
        label("profile")
    );
    if state["failed"] == true {
        write!(
            html,
            "<p class=\"error\" role=\"alert\">{}</p>",
            label("failed")
        )
        .unwrap();
    }
    if let Some(images) = info["images"].as_array() {
        for image in images {
            let service = field(&image["service"]);
            let name = labels.get(service).copied().unwrap_or(service);
            let name = escape_markup(name);
            let tag = match field(&image["image"])
                .rsplit('/')
                .next()
                .unwrap_or_default()
            {
                "" => label("missing"),
                tag => escape_markup(tag),
            };
            let mut components = String::new();
            if let Some(names) = image["components"]
                .as_array()
                .filter(|_| service == "scheduler")
            {
                if names.iter().any(|name| name == "router") {
                    components.push_str("<span> · Router");
                    if names.iter().any(|name| name == "model-management") {
                        write!(components, " · {}", label("model_hub")).unwrap();
                    }
                    components.push_str("</span>");
                }
            }
            write!(html, "<div class=\"image-version\"><div><strong>{name}{components}</strong></div><code>{tag}</code></div>").unwrap();
        }
    }
    write!(html, "<p class=\"version-note\">{}</p>", label("source")).unwrap();
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_safe_installed_component_details_and_fallbacks() {
        let state = json!({
            "info":{"version":"<fixture>","images":[
                {"service":"scheduler","image":"registry.example/path/app:demo","components":["router","model-management"]},
                {"service":"<test>"}]},
            "failed":true
        });
        let labels = std::collections::BTreeMap::from([
            ("unknown", "未知"),
            ("loading", "读取中"),
            ("failed", "版本不可用"),
            ("model_hub", "模型仓库"),
            ("missing", "缺少镜像"),
            ("scheduler", "调度器"),
        ]);
        let html = render(&state, &labels);
        assert!(html.contains("v&lt;fixture&gt;"));
        assert!(html.contains("调度器<span> · Router · 模型仓库</span>"));
        assert!(html.contains("<code>app:demo</code>"));
        assert!(html.contains("&lt;test&gt;"));
        assert!(html.contains("缺少镜像"));
        assert!(html.contains("未知"));
        assert!(html.contains("role=\"alert\">版本不可用"));
        assert_eq!(
            render(&json!({"loading":true}), &labels),
            "<p role=\"status\">读取中</p>"
        );
    }

    #[test]
    fn retries_current_version_and_recovers_installed_version_from_setup() {
        let opening = update(br#"{"event":{"type":"load"}}"#);
        assert_eq!(opening["effects"][0]["path"], "/api/v1/version");
        let checking =
            update(br#"{"state":{"loading":true},"event":{"type":"version","ok":false}}"#);
        assert_eq!(checking["effects"][0]["path"], "/setup");
        let fallback = update(
            br#"{"event":{"type":"setup","ok":true,"value":{"data":{"version":"fixture"}}}}"#,
        );
        assert!(field(&fallback["html"]).contains("vfixture"));
        assert_eq!(fallback["state"]["failed"], true);
    }
}
