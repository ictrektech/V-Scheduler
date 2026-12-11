use super::{Labels, State, button, item, request};
use crate::{escape_markup as esc, field};
use serde_json::{Value, json};
use std::fmt::Write;

fn port(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| *value > 0)
}

fn host_port(host: &str, port: u16) -> String {
    let host = host.trim_matches(['[', ']']);
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn proxy_url(access: &Value, host: &str, comfy: bool) -> String {
    let proxy = &access["local_proxy"];
    let Some(port) = port(&proxy["published_port"]).or_else(|| port(&proxy["active_port"])) else {
        return String::new();
    };
    if host.is_empty() {
        return String::new();
    }
    let prefix = field(&access["url_prefix"]);
    let prefix = if comfy || !prefix.starts_with('/') || prefix.starts_with("//") {
        ""
    } else {
        prefix
    };
    format!("http://{}{prefix}", host_port(host, port))
}

pub(super) fn handle(
    state: &mut State,
    event: &Value,
    base: &str,
    effects: &mut Vec<Value>,
) -> bool {
    if !matches!(
        field(&event["type"]),
        "proxy_open"
            | "proxy_port"
            | "proxy_save"
            | "proxy_toggle"
            | "register"
            | "copy_access"
            | "access_saved"
    ) {
        return false;
    }
    match field(&event["type"]) {
        "proxy_open" => {
            state.modal = "proxy".into();
            state.draft = json!(state.access["local_proxy"]["port"].as_u64().unwrap_or(0));
        }
        "proxy_port" => state.draft = event["value"].clone(),
        "proxy_save" | "proxy_toggle" if state.pending.is_empty() => {
            let save = event["type"] == "proxy_save";
            let enabled = if save {
                state.access["local_proxy"]["enabled"] == true
            } else {
                event["value"] == true
            };
            let port = if save {
                state.draft.as_u64().unwrap_or(0)
            } else {
                state.access["local_proxy"]["port"].as_u64().unwrap_or(0)
            };
            state.pending = "proxy".into();
            state.error.clear();
            effects.push(request(
                &format!("{base}/local-proxy"),
                "PUT",
                Some(json!({"enabled":enabled,"port":port})),
                json!({"type":"access_saved","close":save}),
            ));
        }
        "register" if state.pending.is_empty() => {
            state.pending = "register".into();
            state.error.clear();
            effects.push(request(
                &format!("{base}/vrouter/register"),
                "POST",
                None,
                json!({"type":"access_saved"}),
            ));
        }
        "copy_access" => {
            let key = field(&event["value"]);
            let text = match key {
                "api_key" | "openai_base_url" | "web_url" => field(&state.access[key]),
                "model_id" => field(&state.access["vrouter"]["model_id"]),
                _ => "",
            };
            if !text.is_empty() {
                effects.push(json!({"kind":"copy","text":text,"event":{"type":"copied"}}));
            }
        }
        "access_saved" => {
            state.pending.clear();
            if event["ok"] == true {
                state.access = event["value"].clone();
                if event["close"] == true {
                    state.modal.clear();
                }
            } else {
                state.failure(event);
            }
        }
        _ => {}
    }
    true
}

pub(super) fn render(html: &mut String, state: &State, context: &Value, l: Labels) {
    let access = &state.access;
    let proxy = &access["local_proxy"];
    let comfy = state.deployment["engine"] == "comfyui";
    let heading = if comfy {
        l("访问信息", "Access information")
    } else {
        l("接入配置", "Access configuration")
    };
    write!(
        html,
        r#"<section class="inference-settings-section"><h3>{heading}</h3>"#
    )
    .unwrap();
    if access.is_null() {
        write!(
            html,
            "<p>{}</p></section>",
            l("正在读取接入配置", "Loading access configuration")
        )
        .unwrap();
        return;
    }
    let endpoint = if comfy {
        Some(field(&access["web_url"]).to_owned())
            .filter(|url| !url.is_empty())
            .or_else(|| {
                let host = field(&access["host"]);
                port(&access["port"])
                    .filter(|_| !host.is_empty())
                    .map(|port| format!("http://{}", host_port(host, port)))
            })
            .unwrap_or_default()
    } else {
        field(&access["openai_base_url"]).to_owned()
    };
    html.push_str("<dl>");
    item(
        html,
        &if comfy {
            l("访问地址", "Web address")
        } else {
            l("OpenAI 端点", "OpenAI endpoint")
        },
        &endpoint,
    );
    if !comfy {
        item(html, &l("模型名称", "Model name"), field(&access["model"]));
        if !field(&access["api_key"]).is_empty() {
            write!(html, "<div><dt>API Key</dt><dd>").unwrap();
            button(
                html,
                &l("复制 API Key", "Copy API key"),
                "copy_access",
                "api_key",
                false,
            );
            html.push_str("</dd></div>");
        }
        let status = field(&access["vrouter"]["state"]);
        let status_label = match status {
            "registered" => l("已注册", "Registered"),
            "unregistered" => l("未注册", "Unregistered"),
            "disabled" => l("已停用", "Disabled"),
            "error" => l("注册失败", "Registration failed"),
            _ => esc(status),
        };
        write!(
            html,
            "<div><dt>{}</dt><dd>{status_label}</dd></div>",
            l("统一网关", "Unified gateway")
        )
        .unwrap();
        item(
            html,
            &l("网关模型名", "Gateway model"),
            field(&access["vrouter"]["model_id"]),
        );
        if let Some(error) = access["vrouter"]["last_error"]
            .as_str()
            .filter(|text| !text.is_empty())
        {
            write!(
                html,
                r#"<div><dt>{}</dt><dd class="error">{}</dd></div>"#,
                l("注册错误", "Registration error"),
                esc(error)
            )
            .unwrap();
        }
    }
    html.push_str("</dl>");
    if !endpoint.is_empty() && !comfy {
        button(
            html,
            &l("复制端点", "Copy endpoint"),
            "copy_access",
            "openai_base_url",
            false,
        );
    }
    if !comfy {
        button(
            html,
            &l("注册到统一网关", "Register with unified gateway"),
            "register",
            "",
            !state.pending.is_empty(),
        );
    }
    write!(
        html,
        r#"<h4>{}</h4><div class="deployment-actions">"#,
        l("本地反代", "Local reverse proxy")
    )
    .unwrap();
    let checked = if proxy["enabled"] == true {
        " checked"
    } else {
        ""
    };
    let disabled = if state.pending.is_empty() {
        ""
    } else {
        " disabled"
    };
    write!(html,r#"<label><input type="checkbox" data-action="proxy_toggle" data-focus="proxy-toggle"{checked}{disabled}>{}</label>"#,l("开启本地反代","Enable local reverse proxy")).unwrap();
    button(
        html,
        &l("端口设置", "Port settings"),
        "proxy_open",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</div><dl>");
    item(
        html,
        &l("实际监听端口", "Listening port"),
        &port(&proxy["active_port"])
            .map(|port| port.to_string())
            .unwrap_or_default(),
    );
    item(
        html,
        &l("期望端口", "Requested port"),
        &port(&proxy["port"])
            .map(|port| port.to_string())
            .unwrap_or_else(|| {
                if field(&context["locale"]).starts_with("zh") {
                    "自动"
                } else {
                    "Automatic"
                }
                .into()
            }),
    );
    item(
        html,
        &l("转发目标", "Forwarding target"),
        field(&proxy["target"]),
    );
    let url = proxy_url(access, field(&context["host"]), comfy);
    if !url.is_empty() {
        let label = l("反代访问地址", "Reverse proxy URL");
        let url = esc(&url);
        write!(html,r#"<div><dt>{label}</dt><dd><a href="{url}" target="_blank" rel="noopener noreferrer">{url}</a> "#).unwrap();
        button(
            html,
            &l("复制地址", "Copy URL"),
            "copy",
            &proxy_url(access, field(&context["host"]), comfy),
            false,
        );
        html.push_str("</dd></div>");
    }
    html.push_str("</dl>");
    if let Some(error) = proxy["last_error"].as_str().filter(|text| !text.is_empty()) {
        write!(html, r#"<p class="error" role="alert">{}</p>"#, esc(error)).unwrap();
    }
    html.push_str("</section>");
}

pub(super) fn modal(html: &mut String, state: &State, l: Labels) {
    let title = l("反代端口设置", "Reverse proxy port settings");
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-labelledby="inference-proxy-title"><header><h3 id="inference-proxy-title">{title}</h3>"#).unwrap();
    button(
        html,
        &l("关闭", "Close"),
        "close",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</header>");
    state.error_markup(html, l);
    let disabled = if state.pending.is_empty() {
        ""
    } else {
        " disabled"
    };
    write!(html,r#"<form data-submit="proxy_save"><label>{}<input type="number" value="{}" min="0" max="65535" data-action="proxy_port" data-event="input" data-focus="proxy-port"{disabled}></label><button type="submit"{disabled}>{}</button></form></dialog>"#,
        l("代理端口（0 为自动）","Proxy port (0 for automatic)"),state.draft.as_u64().map(|port|port.to_string()).unwrap_or_default(),l("保存","Save")).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_proxy_uses_browser_host_published_port_and_protocol_prefix() {
        let access =
            json!({"url_prefix":"/v1","local_proxy":{"active_port":31007,"published_port":32198}});
        assert_eq!(
            proxy_url(&access, "[2001:db8::5]", false),
            "http://[2001:db8::5]:32198/v1"
        );
        assert_eq!(
            proxy_url(&access, "scheduler.test", true),
            "http://scheduler.test:32198"
        );
        let access = json!({"url_prefix":"/v1","local_proxy":{"active_port":31100}});
        assert_eq!(
            proxy_url(&access, "127.0.0.1", false),
            "http://127.0.0.1:31100/v1"
        );
    }
}
