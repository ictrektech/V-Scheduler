use crate::{escape_markup as esc, field};
use serde_json::{Value, json};
use std::fmt::Write;

const SOURCES: &[(&str, &str)] = &[
    ("service-health", "health"),
    ("nfs/info", "nfs"),
    ("model-hub/info", "hub"),
    ("vrouter/status", "gateway"),
    ("settings", "retention"),
];
const RETENTION: &[(&str, &str, &str, &str, u64, u64)] = &[
    (
        "health_history_keep",
        "max_health_history_keep",
        "保留探活记录",
        "Health check records",
        10,
        100,
    ),
    (
        "run_history_keep",
        "max_run_history_keep",
        "保留运行记录",
        "Run history records",
        20,
        200,
    ),
];

fn request(path: &str, key: &str) -> Value {
    json!({"kind":"request","path":path,"event":{"type":"loaded","key":key}})
}

fn item(html: &mut String, label: &str, value: &Value, copy: bool, zh: bool) {
    let text = match value {
        Value::Null => "–".into(),
        Value::Bool(true) => if zh { "是" } else { "Yes" }.into(),
        Value::Bool(false) => if zh { "否" } else { "No" }.into(),
        Value::String(text) if !text.is_empty() => esc(text),
        Value::String(_) => "–".into(),
        _ => esc(&value.to_string()),
    };
    write!(html, "<div><dt>{label}</dt><dd>").unwrap();
    if copy && text != "–" {
        write!(html,r#"<code>{text}</code> <button type="button" class="quiet" data-action="copy" data-value="{text}">{}</button>"#,if zh {"复制"} else {"Copy"}).unwrap();
    } else {
        html.push_str(&text);
    }
    html.push_str("</dd></div>");
}

fn render(state: &Value, zh: bool) -> String {
    let l = |cn, en| if zh { cn } else { en };
    let mut html = format!(
        r#"<section class="section panel inference-settings"><div class="section-title"><h2>{}</h2><button type="button" class="quiet" data-action="refresh">{}</button></div>"#,
        l("推理设置", "Inference settings"),
        l("刷新", "Refresh")
    );
    if let Some(message) = state["error"].as_str() {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            esc(message)
        )
        .unwrap();
    }
    if state["saved"] == true {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            l("设置已保存", "Settings saved")
        )
        .unwrap();
    }
    for (key, cn, en) in [
        ("health", "服务状态", "Service health"),
        ("retention", "记录保留", "History retention"),
        ("gateway", "统一网关", "Unified gateway"),
        ("hub", "Model Hub", "Model Hub"),
        ("nfs", "NFS 权重存储", "NFS model storage"),
    ] {
        write!(
            html,
            r#"<section class="inference-settings-section"><h3>{}</h3>"#,
            l(cn, en)
        )
        .unwrap();
        let data = &state["sources"][key];
        if data.is_null() {
            let message = state["failures"][key]
                .as_str()
                .unwrap_or_else(|| l("正在读取…", "Loading…"));
            write!(html, r#"<p role="status">{}</p></section>"#, esc(message)).unwrap();
            continue;
        }
        match key {
            "retention" => {
                let disabled = if state["saving"] == true {
                    " disabled"
                } else {
                    ""
                };
                write!(html, r#"<form data-submit="save"><fieldset{disabled}>"#).unwrap();
                for (name, max, cn, en, default, limit) in RETENTION {
                    let value = state["edit"][*name]
                        .as_u64()
                        .or_else(|| data[*name].as_u64())
                        .unwrap_or(*default);
                    let limit = data[*max].as_u64().unwrap_or(*limit);
                    write!(html,r#"<label>{}<input type="number" required min="1" max="{limit}" value="{value}" data-event="input" data-action="edit" data-operation="{name}" data-focus="{name}"></label>"#,l(cn,en)).unwrap();
                }
                write!(
                    html,
                    r#"<button type="submit">{}</button></fieldset></form>"#,
                    l("保存", "Save")
                )
                .unwrap();
            }
            "health" => {
                html.push_str("<dl>");
                item(&mut html, l("状态", "Status"), &data["status"], false, zh);
                item(
                    &mut html,
                    l("服务版本", "Service version"),
                    &data["version"],
                    false,
                    zh,
                );
                item(
                    &mut html,
                    l("数据库就绪", "Database ready"),
                    &data["db_ready"],
                    false,
                    zh,
                );
                item(
                    &mut html,
                    l("平台凭据已就绪", "Platform credentials present"),
                    &data["platform_token_present"],
                    false,
                    zh,
                );
                html.push_str("</dl>");
            }
            "gateway" => {
                html.push_str("<dl>");
                for (name, cn, en) in [
                    ("installed", "已安装", "Installed"),
                    ("reachable", "可访问", "Reachable"),
                    ("credential_present", "凭据已就绪", "Credentials present"),
                    ("registered_count", "已注册部署数", "Registered deployments"),
                    ("message", "状态信息", "Status message"),
                ] {
                    item(&mut html, l(cn, en), &data[name], false, zh);
                }
                html.push_str("</dl>");
            }
            "hub" => {
                html.push_str("<dl>");
                for (name, cn, en, copy) in [
                    ("dir", "模型目录", "Model directory", true),
                    ("exists", "目录存在", "Directory available", false),
                    (
                        "hf_count",
                        "Hugging Face 权重数",
                        "Hugging Face weights",
                        false,
                    ),
                    ("ms_count", "ModelScope 权重数", "ModelScope weights", false),
                ] {
                    item(&mut html, l(cn, en), &data[name], copy, zh);
                }
                html.push_str("</dl><ul>");
                for model in data["models"].as_array().into_iter().flatten() {
                    write!(
                        html,
                        "<li><code>{}:{}</code></li>",
                        esc(field(&model["source"])),
                        esc(field(&model["model_id"]))
                    )
                    .unwrap();
                }
                html.push_str("</ul>");
            }
            _ => {
                html.push_str("<dl>");
                for (name, cn, en, copy) in [
                    ("config_name", "配置名称", "Configuration", false),
                    ("host_path", "宿主机路径", "Host path", true),
                    ("volume_name", "卷", "Volume", false),
                    ("volume_uuid", "卷 UUID", "Volume UUID", true),
                    ("nfs_server", "NFS 服务器", "NFS server", false),
                    ("nfs_export_path", "导出路径", "Export path", true),
                    ("sub_path", "子路径", "Subpath", false),
                    ("mount_source", "挂载源", "Mount source", true),
                    ("mounted", "已挂载", "Mounted", false),
                    ("read_only", "只读", "Read-only", false),
                ] {
                    item(&mut html, l(cn, en), &data[name], copy, zh);
                }
                html.push_str("</dl>");
            }
        }
        html.push_str("</section>");
    }
    html.push_str("</section>");
    html
}

pub(crate) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    let event = &input["event"];
    let mut state = input["state"].clone();
    let mut effects = Vec::new();
    let key = field(&event["key"]);
    let zh = field(&input["context"]["locale"]).starts_with("zh");
    match field(&event["type"]) {
        "labels" => return json!([]),
        "load" | "refresh" if state["saving"] != true => {
            state["error"] = Value::Null;
            state["saved"] = json!(false);
            effects.extend(SOURCES.iter().map(|(path, key)| request(path, key)));
        }
        "loaded" if event["ok"] == true => {
            state["sources"][key] = event["value"].clone();
            state["failures"][key] = Value::Null;
        }
        // Session recovery is shown once by the workspace, not per source.
        "loaded" if event["status"] == 401 => {}
        "loaded" => {
            let fallback = if zh {
                "暂时无法加载"
            } else {
                "Unavailable"
            };
            state["failures"][key] = json!(event["message"].as_str().unwrap_or(fallback));
        }
        "edit" if state["saving"] != true => {
            state["edit"][field(&event["action"])] = event["value"].clone();
            state["saved"] = json!(false);
        }
        "save" if state["saving"] != true && state["sources"]["retention"].is_object() => {
            let mut body = json!({});
            for (name, max, _, _, default, limit) in RETENTION {
                let current = &state["sources"]["retention"];
                let maximum = current[*max].as_u64().unwrap_or(*limit);
                let value = state["edit"][*name]
                    .as_u64()
                    .or_else(|| current[*name].as_u64())
                    .unwrap_or(*default);
                body[*name] = json!(value.clamp(1, maximum.max(1)));
            }
            state["saving"] = json!(true);
            state["error"] = Value::Null;
            effects.push(json!({"kind":"request","path":"settings","method":"PUT","body":body,"event":{"type":"saved"}}));
        }
        "saved" => {
            state["saving"] = json!(false);
            if event["ok"] == true {
                state["saved"] = json!(true);
                state["edit"] = Value::Null;
                state["sources"]["retention"] = event["value"].clone();
            } else {
                let fallback = if zh {
                    "保存失败，请重试"
                } else {
                    "Could not save, please retry"
                };
                state["error"] = json!(event["message"].as_str().unwrap_or(fallback));
            }
        }
        "copy" => {
            effects.push(json!({"kind":"copy","text":event["value"],"event":{"type":"copied"}}))
        }
        "copied" if event["ok"] != true => {
            state["error"] = json!(if zh { "复制失败" } else { "Copy failed" })
        }
        _ => {}
    }
    json!({"html":render(&state,zh),"state":state,"effects":effects})
}
