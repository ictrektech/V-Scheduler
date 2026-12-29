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
            | "proxy_mode"
            | "proxy_hint"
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
            state.error.clear();
            let fixed = port(&state.access["local_proxy"]["port"]).filter(|p| (62000..=62019).contains(p));
            state.draft = json!({"manual":fixed.is_some(),"port":fixed,"loading":true});
            effects.push(request(&format!("{base}/access?suggest_port=true"), "GET", None,
                json!({"type":"proxy_hint"})));
        }
        "proxy_hint" if state.modal == "proxy" => {
            state.draft["loading"] = json!(false);
            let hint = &event["value"]["local_proxy"]["suggested_port"];
            state.draft["hint"] = hint.clone();
            if state.draft["port"].is_null() && state.draft["edited"] != true {
                state.draft["port"] = json!(port(hint));
            }
        }
        "proxy_mode" => {
            state.draft["manual"] = json!(event["value"] == "manual");
            state.error.clear();
        }
        "proxy_port" => {
            state.draft["edited"] = json!(true);
            state.draft["port"] = event["value"].clone();
            state.error.clear();
        }
        "proxy_save" | "proxy_toggle" if state.pending.is_empty() => {
            let save = event["type"] == "proxy_save";
            let enabled = if save {
                state.access["local_proxy"]["enabled"] == true
            } else {
                event["value"] == true
            };
            let port = if save {
                if state.draft["manual"] == true {
                    let Some(value) = crate::deployment_port(&state.draft["port"]).filter(|p| (62000..=62019).contains(p)) else {
                        state.error = "proxy_range".into();
                        return true;
                    };
                    value
                } else { 0 }
            } else {
                port(&state.access["local_proxy"]["port"]).filter(|p| (62000..=62019).contains(p)).unwrap_or(0)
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
        let status = if access["vrouter"]["enabled"] == false { "disabled" } else { field(&access["vrouter"]["state"]) };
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
    if !comfy {
        let guide = if access["vrouter"]["enabled"] == false {
            l("要分享此模型，请先在部署设置中启用网关注册。", "To share this model, enable gateway registration in deployment settings.")
        } else {
            l("部署健康并注册成功后，前往「模型与上游 → modelinfer」打开「分享到 VOS」。注册不会自动开启分享。", "Once healthy and registered, go to Models & Upstreams → modelinfer and turn on Share via VOS. Registration alone keeps sharing off.")
        };
        write!(html, r#"<p class="hint">{}</p>"#, esc(&guide)).unwrap();
    }
    if !endpoint.is_empty() && !comfy {
        button(
            html,
            &l("复制端点", "Copy endpoint"),
            "copy_access",
            "openai_base_url",
            false,
        );
    }
    if !comfy && access["vrouter"]["enabled"] != false {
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
        &port(&proxy["port"]).filter(|p| (62000..=62019).contains(p))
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
    let manual = state.draft["manual"] == true;
    let selected = if manual { " selected" } else { "" };
    write!(html, r#"<form class="proxy-settings" data-submit="proxy_save"><label>{}<select data-action="proxy_mode" data-focus="proxy-mode"{disabled}><option value="auto">{}</option><option value="manual"{selected}>{}</option></select></label>"#,
        l("分配方式","Allocation"), l("自动分配","Automatic"), l("手动指定","Manual")).unwrap();
    if manual {
        let draft = &state.draft["port"];
        let value = port(draft).map(|p| p.to_string()).unwrap_or_else(|| esc(field(draft)));
        write!(html,r#"<label>{}<input type="text" inputmode="numeric" required value="{value}" pattern="620[01][0-9]" data-action="proxy_port" data-event="input" data-focus="proxy-port"{disabled}></label>"#,
            l("监听端口（62000–62019）","Listening port (62000–62019)")).unwrap();
    } else {
        let hint = if state.draft["loading"] == true {
            l("正在检测…", "Checking…")
        } else if let Some(p) = port(&state.draft["hint"]) {
            p.to_string()
        } else if state.draft["hint"] == 0 {
            l("暂无可用端口", "No available port")
        } else { l("启用时检测", "Check on enable") };
        write!(html, r#"<label>{}<output aria-live="polite">{hint}</output></label><p>{}</p>"#,
            l("预计监听端口","Suggested listener"),
            l("启用时从 62000–62019 自动选择空闲端口。局域网调用请使用下方的反代访问地址。","An available port in 62000–62019 is selected on enable. Use the reverse proxy URL for LAN access.")).unwrap();
    }
    write!(html,r#"<button type="submit"{disabled}>{}</button></form></dialog>"#, l("保存","Save")).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_is_not_a_reservation_and_invalid_manual_ports_never_submit() {
        let mut s = State::default();
        s.access = json!({"local_proxy":{"enabled":true,"port":8080}});
        let mut effects = Vec::new();
        let mut send = |s: &mut State, e: Value| {
            effects.clear();
            handle(s, &e, "deployments/test", &mut effects);
            effects.first().cloned().unwrap_or_default()
        };
        assert_eq!(send(&mut s,json!({"type":"proxy_open"}))["path"],"deployments/test/access?suggest_port=true");
        send(&mut s,json!({"type":"proxy_hint","ok":true,"value":{"local_proxy":{"suggested_port":62003}}}));
        let mut html = String::new();
        modal(&mut html,&s,super::super::en);
        assert!(html.contains("62003") && !html.contains("8080"));
        send(&mut s,json!({"type":"proxy_mode","value":"manual"}));
        assert_eq!(s.draft["port"],62003);
        send(&mut s,json!({"type":"proxy_port","value":"62007"}));
        html.clear();
        modal(&mut html,&s,super::super::en);
        assert!(html.contains(r#"type="text" inputmode="numeric" required value="62007""#));
        assert_eq!(send(&mut s,json!({"type":"proxy_save"}))["body"]["port"],62007);
        s.pending.clear();
        for v in [0, 8080, 31101, 113808] {
            send(&mut s,json!({"type":"proxy_port","value":v}));
            assert!(send(&mut s,json!({"type":"proxy_save"})).is_null());
        }
        send(&mut s,json!({"type":"proxy_mode","value":"auto"}));
        assert_eq!(send(&mut s,json!({"type":"proxy_save"}))["body"],json!({"enabled":true,"port":0}));
    }

    #[test]
    fn reverse_proxy_uses_browser_host_published_port_and_protocol_prefix() {
        let access =
            json!({"url_prefix":"/v1","local_proxy":{"active_port":62007,"published_port":32198}});
        assert_eq!(
            proxy_url(&access, "[2001:db8::5]", false),
            "http://[2001:db8::5]:32198/v1"
        );
        assert_eq!(
            proxy_url(&access, "scheduler.test", true),
            "http://scheduler.test:32198"
        );
        let access = json!({"url_prefix":"/v1","local_proxy":{"active_port":62019}});
        assert_eq!(
            proxy_url(&access, "127.0.0.1", false),
            "http://127.0.0.1:62019/v1"
        );
    }
}
