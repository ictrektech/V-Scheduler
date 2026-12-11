use crate::{escape_markup, field};
use serde_json::Value;
use std::fmt::Write;

pub(crate) fn render(input: &[u8]) -> Value {
    let Ok(state) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let label = |key: &str| escape_markup(field(&state["labels"][key]));
    if state["loading"] == true {
        return format!("<p role=\"status\">{}</p>", label("loading")).into();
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
            let name = state["labels"]["services"][service]
                .as_str()
                .unwrap_or(service);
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
    html.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_safe_installed_component_details_and_fallbacks() {
        let input = json!({
            "labels":{"unknown":"未知","loading":"读取中","failed":"版本不可用",
                "model_hub":"模型仓库","missing":"缺少镜像","services":{"scheduler":"调度器"}},
            "info":{"version":"<fixture>","images":[
                {"service":"scheduler","image":"registry.example/path/app:demo","components":["router","model-management"]},
                {"service":"<test>"}]},
            "failed":true
        });
        let result = render(input.to_string().as_bytes());
        let html = result.as_str().unwrap();
        assert!(html.contains("v&lt;fixture&gt;"));
        assert!(html.contains("调度器<span> · Router · 模型仓库</span>"));
        assert!(html.contains("<code>app:demo</code>"));
        assert!(html.contains("&lt;test&gt;"));
        assert!(html.contains("缺少镜像"));
        assert!(html.contains("未知"));
        assert!(html.contains("role=\"alert\">版本不可用"));
        assert_eq!(
            render(br#"{"loading":true,"labels":{"loading":"Reading"}}"#),
            "<p role=\"status\">Reading</p>"
        );
    }
}
