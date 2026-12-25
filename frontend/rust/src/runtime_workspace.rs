use crate::{escape_markup, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

const INFERENCE: &[(&str, &str)] = &[
    ("/runs", "部署列表"),
    ("/cards", "模型卡片"),
    ("/plaza", "模型广场"),
    ("/nodes", "节点监控"),
    ("/settings", "推理设置"),
];
const REGISTRY: &[(&str, &str)] = &[("/images", "镜像仓库")];

const LOADING: &str = "正在处理";
const RECOVERING: &str = "正在恢复 VOS 会话，已加载的数据仍可查看。";
const RETRYING: &str = "运行时暂不可用。应用正在自动重试，请检查 VOS 应用配置和服务状态。";
const LEGACY: &str = "正在等待 VOS 确认旧版 ModelInfer 状态。若旧应用仅已停用，请先导入旧部署，或在 VOS 应用配置中开启接管。";
const INFERENCE_UNAVAILABLE: &str = "推理运行时尚未就绪。";
const REGISTRY_UNAVAILABLE: &str = "镜像仓库尚未就绪。";
const LABELS: &[&str] = &[
    "推理部署",
    "镜像仓库",
    "推理镜像",
    "重试连接",
    "节点管理",
    LOADING,
    RECOVERING,
    RETRYING,
    LEGACY,
    "正在等待节点服务完成初始化。",
    "无法确认旧版应用状态。请检查内网 VOS 服务、设备时间和应用授权。",
    "旧版 ModelInfer 仍占用部署管理。请确认旧应用已停止。",
    "推理进程启动失败，正在重试。请检查数据库和 Temporal 服务。",
    "内置推理服务未启用。",

    INFERENCE_UNAVAILABLE,
    REGISTRY_UNAVAILABLE,
];

#[derive(Deserialize, Serialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Health {
    #[default]
    Loading,
    Ready,
    Session,
    Unavailable,
}

#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
struct State {
    health: Health,
    checking: bool,
    started: bool,
    route: String,
    initial_route: String,
    detail: String,
    detail_is_label: bool,
}

fn notify(name: &str, value: Value) -> Value {
    json!({"kind":"notify","name":name,"value":value})
}

fn valid_inference_route(route: &str) -> bool {
    INFERENCE.iter().any(|(page, _)| *page == route)
        || ["/runs/", "/nodes/"].into_iter().any(|prefix| {
            route
                .strip_prefix(prefix)
                .is_some_and(|id| !id.is_empty() && !id.contains('/'))
        })
}

pub(crate) fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let context = &input["context"];
    let registry = context["kind"] == "image-hub";
    let images = context["images"] == true;
    let (kind, title, views) = if registry {
        ("image-hub", "镜像仓库", REGISTRY)
    } else {
        ("inference", "推理部署", INFERENCE)
    };
    let event = &input["event"];
    let mut state: State = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    if state.route.is_empty() {
        let requested = field(&context["route"]);
        state.route = if !registry && valid_inference_route(requested) {
            requested
        } else {
            views[0].0
        }
        .to_owned();
        state.initial_route = state.route.clone();
    }
    let mut effects = Vec::new();
    let action = field(&event["type"]);
    match action {
        "labels" => {
            return json!(
                LABELS
                    .iter()
                    .copied()
                    .chain(INFERENCE.iter().map(|(_, text)| *text))
                    .collect::<Vec<_>>()
            );
        }
        "authentication" => {
            state.health = Health::Session;
            state.detail.clear();
        }
        "load" | "context" if context["recovering"] == true => {
            state.health = Health::Session;
            state.detail.clear();
        }
        "health" => {
            state.checking = false;
            let result = &event["value"];
            let ready = result[if registry {
                "registry_reachable"
            } else {
                "ready"
            }] == true;
            if event["ok"] == true && ready {
                if state.health == Health::Session || (state.started && state.health == Health::Unavailable) {
                    effects.push(notify("session-restored", Value::Null));
                }
                state.health = Health::Ready;
                state.started = true;
                state.detail.clear();
            } else if event["session"] == true {
                state.health = Health::Session;
                state.detail.clear();
            } else {
                state.health = Health::Unavailable;
                state.detail_is_label = event["ok"] == true;
                state.detail = if !state.detail_is_label {
                    field(&event["message"])
                } else if result["enabled"] == false {
                    match field(&result["phase"]) {
                        "waiting_nodes" => "正在等待节点服务完成初始化。",
                        "waiting_vos" => "无法确认旧版应用状态。请检查内网 VOS 服务、设备时间和应用授权。",
                        "legacy_owner" => "旧版 ModelInfer 仍占用部署管理。请确认旧应用已停止。",
                        "retrying" => "推理进程启动失败，正在重试。请检查数据库和 Temporal 服务。",
                        "disabled" => "内置推理服务未启用。",
                        _ => LEGACY,
                    }
                } else if registry {
                    REGISTRY_UNAVAILABLE
                } else {
                    INFERENCE_UNAVAILABLE
                }
                .to_owned();
            }
        }
        "select" => {
            let next = field(&event["value"]);
            if views.iter().any(|(route, _)| *route == next) {
                state.route = next.to_owned();
                if !state.started {
                    state.initial_route = next.to_owned();
                }
                if images {
                    effects.push(notify("runtime", Value::Null));
                }
                effects.push(notify("navigate", json!(next)));
            }
        }
        "images" if !registry => effects.push(notify("images", Value::Null)),
        "nodes" if !registry => effects.push(notify("nodes", Value::Null)),
        "open" if !registry => {
            let route = field(&event["value"]);
            if valid_inference_route(route) {
                state.route = route.to_owned();
                effects.push(notify("navigate", json!(state.route)));
            }
        }
        "frame-route" if !registry => {
            let route = field(&event["value"]);
            state.route = if valid_inference_route(route) {
                route
            } else {
                views[0].0
            }
            .to_owned();
        }
        "localize" => effects.push(notify("locale", Value::Null)),
        _ => {}
    }
    let retry = action == "poll" && !images;
    if !state.checking && (matches!(action, "load" | "refresh") || retry) {
        state.checking = true;
        effects.push(json!({"kind":"request","path":format!("{kind}/runtime/health"),"event":{"type":"health"}}));
    }
    let html = render(&state, &input["labels"], views, title, registry, images);
    json!({"html":html,"state":state,"effects":effects})
}

fn render(
    state: &State,
    labels: &Value,
    views: &[(&str, &str)],
    title: &str,
    registry: bool,
    images: bool,
) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let mut html = String::new();
    if !registry {
        write!(
            html,
            "<div class=\"documentation-tabs\" aria-label=\"{}\">",
            label(title)
        )
        .unwrap();
        for (route, text) in views {
            // Keep existing plaza deep links, grouped under Model cards.
            if *route == "/plaza" {
                continue;
            }
            let current = !images
                && (state.route == *route || (*route == "/cards" && state.route == "/plaza")
                    || state
                        .route
                        .strip_prefix(route)
                        .is_some_and(|suffix| suffix.starts_with('/')));
            let current = if current {
                " class=\"current\" aria-current=\"page\""
            } else {
                ""
            };
            write!(html,"<button type=\"button\" data-action=\"select\" data-value=\"{route}\" data-focus=\"{route}\"{current}>{}</button>",label(text)).unwrap();
        }
        let current = if images {
            " class=\"current\" aria-current=\"page\""
        } else {
            ""
        };
        write!(html,"<button type=\"button\" data-action=\"images\" data-focus=\"images\"{current}>{}</button></div>",label("推理镜像")).unwrap();
    }
    if !images && state.health != Health::Ready {
        html.push_str("<section class=\"section panel\" aria-live=\"polite\">");
        let message = match state.health {
            Health::Loading => LOADING,
            Health::Session => RECOVERING,
            Health::Unavailable => RETRYING,
            Health::Ready => unreachable!("ready health does not render a status"),
        };
        write!(html, "<p>{}</p>", label(message)).unwrap();
        if !state.detail.is_empty() {
            let detail = if state.detail_is_label {
                label(&state.detail)
            } else {
                escape_markup(&state.detail)
            };
            write!(html, "<p>{detail}</p>").unwrap();
        }
        if state.health != Health::Loading {
            let disabled = if state.checking { " disabled" } else { "" };
            write!(html,"<button type=\"button\" class=\"quiet\" data-action=\"refresh\" data-focus=\"refresh\"{disabled}>{}</button>",label("重试连接")).unwrap();
        }
        if !registry && state.health == Health::Unavailable {
            write!(html,"<button type=\"button\" class=\"quiet\" data-action=\"nodes\" data-focus=\"nodes\">{}</button>",label("节点管理")).unwrap();
        }
        html.push_str("</section>");
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_session_and_preserves_the_frame_entry_across_tab_navigation() {
        let context = json!({"kind":"inference","images":false});
        let dispatch = |state: &Value, event: Value| {
            update(
                json!({"context":context,"state":state,
            "event":event})
                .to_string()
                .as_bytes(),
            )
        };
        let mounted = dispatch(&Value::Null, json!({"type":"load"}));
        assert_eq!(mounted["effects"][0]["path"], "inference/runtime/health");
        let blocked = dispatch(&mounted["state"], json!({"type":"health","ok":true,"value":{"enabled":false,"phase":"waiting_vos"}}));
        assert!(field(&blocked["html"]).contains("内网 VOS"));
        let tab = dispatch(&mounted["state"], json!({"type":"select","value":"/plaza"}));
        assert_eq!(tab["state"]["initial_route"], "/plaza");
        let unauthorized = dispatch(
            &tab["state"],
            json!({"type":"health","ok":false,"session":true}),
        );
        assert_eq!(unauthorized["state"]["health"], "session");
        let retry = dispatch(&unauthorized["state"], json!({"type":"poll"}));
        assert_eq!(retry["effects"][0]["path"], "inference/runtime/health");
        let ready = dispatch(
            &retry["state"],
            json!({"type":"health","ok":true,"value":{"ready":true}}),
        );
        assert_eq!(ready["effects"][0]["name"], "session-restored");
        assert_eq!(ready["state"]["started"], true);
        let cards = dispatch(&ready["state"], json!({"type":"select","value":"/cards"}));
        assert_eq!(cards["effects"][0]["value"], "/cards");
        assert_eq!(cards["state"]["initial_route"], "/plaza");
        assert!(
            field(&cards["html"])
                .contains("data-value=\"/cards\" data-focus=\"/cards\" class=\"current\"")
        );
    }

    #[test]
    fn uses_registry_readiness_without_deployment_navigation() {
        let opened = update(br#"{"context":{"kind":"image-hub"},"event":{"type":"load"}}"#);
        assert_eq!(opened["effects"][0]["path"], "image-hub/runtime/health");
        let health = update(br#"{"context":{"kind":"image-hub"},"event":{"type":"health","ok":true,"value":{"ready":true,"registry_reachable":false}}}"#);
        assert_eq!(health["state"]["health"], "unavailable");
        assert!(!field(&health["html"]).contains("部署列表"));
        assert!(field(&health["html"]).contains(REGISTRY_UNAVAILABLE));
    }
}
