use super::{Labels, Value, button, esc};
use std::fmt::Write;

fn display(key: &str, value: &Value, l: Labels) -> String {
    if value.is_null() || value == "" {
        return l("未设置", "Not set");
    }
    let name = key.to_ascii_lowercase().replace('-', "_");
    let raw = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string());
    let lower = raw.to_ascii_lowercase();
    let sensitive = [
        "secret",
        "password",
        "passwd",
        "credential",
        "api_key",
        "apikey",
        "authorization",
        "access_key",
        "private_key",
        "cookie",
        "auth_token",
        "token_key",
    ]
    .iter()
    .any(|s| name.contains(s) || lower.contains(s))
        || name == "token"
        || name.ends_with("_token")
        || name.starts_with("token_")
        || name.ends_with("_key")
        || lower.contains("bearer ")
        || lower.contains("token=")
        || lower.contains("api-key")
        || lower.contains("://") && lower.contains('@');
    if sensitive {
        "••••••".to_owned()
    } else {
        esc(&raw)
    }
}

pub(super) fn render(html: &mut String, row: &Value, l: Labels) {
    let title = l("参数详情", "Parameter details");
    write!(html,r#"<dialog class="inference-dialog deployment-parameters" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", false);
    write!(
        html,
        "</header><p>{}</p>",
        l(
            "当前部署保存的参数，只读。敏感值已隐藏。",
            "Saved parameters for this deployment. Read-only. Sensitive values are hidden."
        )
    )
    .unwrap();
    for (key, label) in [
        ("configs", l("卡片参数", "Card parameters")),
        (
            "extra_env",
            l("额外环境变量", "Additional environment variables"),
        ),
        ("lifecycle_order", l("执行顺序", "Execution order")),
    ] {
        let entries = row[key].as_object().filter(|m| !m.is_empty());
        let Some(entries) = entries else {
            if key == "configs" {
                write!(
                    html,
                    "<p>{}</p>",
                    l("没有保存的卡片参数", "No saved card parameters")
                )
                .unwrap();
            }
            continue;
        };
        write!(
            html,
            "<h4>{label} · {}</h4><table><thead><tr><th>{}</th><th>{}</th></tr></thead><tbody>",
            entries.len(),
            l("参数名", "Parameter"),
            l("当前值", "Current value")
        )
        .unwrap();
        for (name, value) in entries {
            write!(
                html,
                r#"<tr><th scope="row"><code>{}</code></th><td><code>{}</code></td></tr>"#,
                esc(name),
                display(name, value, l)
            )
            .unwrap();
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("</dialog>");
}

#[test]
fn saved_values_are_read_only_and_secrets_hidden() {
    let mut html = String::new();
    render(
        &mut html,
        &serde_json::json!({"configs":{"TF_RANK_SECRET_SEED":"hidden-seed","MAX_NEW_TOKENS":512,"enabled":false,"tag":"<test>","args":"--api-key hidden-arg"},"extra_env":{"HF_TOKEN":"hidden-token","count":0}}),
        super::en,
    );
    for value in ["512", "false", "&lt;test&gt;", "HF_TOKEN", ">0<"] {
        assert!(html.contains(value));
    }
    assert!(!html.contains("hidden-") && !html.contains("<input"));
}
