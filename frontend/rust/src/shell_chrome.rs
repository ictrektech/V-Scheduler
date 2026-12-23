use crate::{escape_markup, field, icons::icon};
use serde_json::{Value, json};
use std::fmt::Write;

const PAGES: &[(&str, &str)] = &[
    ("overview", "模型与调用"),
    ("models", "模型与上游"),
    ("upstreams", "模型与上游"),
    ("playground", "试聊"),
    ("auto", "Auto 自动选型"),
    ("api", "API 文档"),
    ("resources", "资源与任务"),
    ("nodes", "节点管理"),
    ("model-hub", "权重管理"),
    ("backup", "备份与恢复"),
    ("logs", "诊断日志"),
    ("inference", "推理部署"),
    ("images", "推理镜像"),
    ("image-hub", "镜像仓库"),
];
const DOCS: &[(&str, &str, bool)] = &[
    ("gateway", "模型与网关 API", false),
    ("scheduler", "调度管理 API", true),
    ("model-hub", "模型管理 API", false),
    ("image-hub", "镜像仓库 API", false),
    ("guide", "应用接入", false),
    ("weight-transfer", "跨节点模型权重传输", true),
];
const NODE_TABS: &[(&str, &str)] = &[
    ("nodes", "节点概览"),
    ("permissions", "节点与权限"),
    ("integrations", "应用统一接入"),
    ("backends", "应用后端"),
    ("ollama", "分节点后端"),
];
const LABELS: &[&str] = &[
    "模型路由与资源调度",
    "主导航",
    "高级管理",
    "调度管理需管理员身份",
    "演示模式",
    "已连接",
    "调度未连接",
    "按能力分配",
    "确认停止后释放",
    "接口标准、认证方式与可复制的请求示例。",
    "登记、审批与管理执行节点和服务权限。",
    "查看执行资源、预约与排队任务。",
    "统一管理模型、上游和调用；本地计算经过资源准入。",
    "界面语言",
    "跟随 VOS",
    "返回入口页面",
    "登录未完成，请重试。",
    "使用 VOS 登录",
    "设备与浏览器时间相差超过 5 分钟。请核对 VOS 主机和电脑时间，校准后重新登录 VOS。",
    "正在恢复 VOS 会话。若持续失败，请检查设备时间并重新登录 VOS。",
    "正在等待调度服务恢复，页面会自动重新连接。",
    "正在恢复 VOS 会话，已加载的数据仍可查看。",
    "重试连接",
    "请求 ID",
    "恢复旧数据库连接",
    "模型接入与调用",
    "调用概览",
    "去配置上游模型",
    "先连接模型来源，再试聊或接入应用。模型、上游和调度设置集中管理。",
    "就绪节点",
    "正在执行",
    "等待队列",
    "外部云模型不占本地资源预约",
    "连接 VOS",
];
fn title(page: &str) -> &str {
    PAGES
        .iter()
        .find(|(id, _)| *id == page)
        .map_or(page, |(_, title)| *title)
}
fn l(labels: &Value, key: &str) -> String {
    escape_markup(labels[key].as_str().unwrap_or(key))
}
pub(super) fn layout(_: &[u8]) -> Value {
    json!(
        r#"<div class="shell"><aside data-region="sidebar"></aside><main>
        <header><div data-region="title"></div><div class="header-actions">
          <div data-region="language"></div><div data-region="keys"></div><div data-region="about"></div>
        </div></header>
        <div data-region="notices"></div><div data-region="auto"></div><div data-region="backup"></div><div data-region="logs"></div>
        <div data-region="model"></div><div data-region="model-docs"></div><div data-region="registry-docs"></div>
        <div data-region="node-tabs"></div><div data-region="ollama"></div><div data-region="backends"></div>
        <div data-region="managed"></div><div data-region="nodes"></div>
        <div data-region="runtime"></div><div data-region="images"></div><div data-region="login"></div>
        <div data-region="guide"></div><div data-region="gateway" class="gateway-workspace"></div>
        <div data-region="resources"></div><div data-region="docs"></div>
        </main><div data-region="task"></div></div>"#
    )
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let ctx = &input["context"];
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(
            LABELS
                .iter()
                .copied()
                .chain(PAGES.iter().chain(NODE_TABS).map(|(_, title)| *title))
                .chain(DOCS.iter().map(|(_, title, _)| *title))
                .collect::<Vec<_>>()
        );
    }
    let mut effects = Vec::new();
    if matches!(
        kind,
        "page"
            | "open_page"
            | "language"
            | "connect"
            | "resume"
            | "recover"
            | "sign_in"
            | "docs"
            | "node_tab"
    ) {
        effects.push(json!({"kind":"notify","name":kind,"value":event["value"]}));
    }
    let labels = &input["labels"];
    let body = match field(&ctx["region"]) {
        "sidebar" => sidebar(ctx, labels),
        "title" => header(ctx, labels),
        "language" => language(ctx, labels),
        "notices" => notices(ctx, labels),
        "nodes" => node_tabs(ctx, labels),
        "login" => login(ctx, labels),
        _ => String::new(),
    };
    json!({"html":body,"state":null,"effects":effects})
}
fn button(html: &mut String, kind: &str, value: &str, title: &str, css: &str, busy: bool) {
    let value = escape_markup(value);
    let disabled = if busy { " disabled" } else { "" };
    write!(html,r#"<button type="button" class="{css}" data-action="{kind}" data-value="{value}" data-focus="{kind}:{value}"{disabled}>{title}</button>"#).unwrap();
}
fn side_link(html: &mut String, labels: &Value, selected: &str, id: &str) {
    let active = selected == id
        || (id == "models" && selected == "upstreams")
        || (id == "inference" && selected == "images");
    let icon = icon(match id {
        "resources" => "queue",
        "logs" | "api" => "book",
        _ => "server",
    });
    let title = label_link(labels, id);
    button(
        html,
        "page",
        id,
        &format!("{icon}{title}"),
        if active { "current" } else { "" },
        false,
    );
}
fn label_link(labels: &Value, page: &str) -> String {
    l(labels, title(page))
}
fn sidebar(ctx: &Value, labels: &Value) -> String {
    let selected = field(&ctx["page"]);
    let connected = ctx["connected"] == true;
    let limited = ctx["viewer"] == true;
    let demo = ctx["demo"] == true;
    let l = |key| l(labels, key);
    let mut html = format!(
        r#"<div class="brand"><img src="{}" alt=""><div>V-Scheduler<small>{}</small></div></div><nav aria-label="{}">"#,
        escape_markup(field(&ctx["logo"])),
        l("模型路由与资源调度"),
        l("主导航")
    );
    let render = |html: &mut String, id| side_link(html, labels, selected, id);
    render(&mut html, "overview");
    render(&mut html, "models");
    if connected && !demo {
        render(&mut html, if limited { "images" } else { "inference" });
    }
    render(&mut html, "playground");
    render(&mut html, "model-hub");
    if connected && !demo && !limited {
        render(&mut html, "image-hub");
    }
    render(&mut html, "resources");
    let open = if matches!(selected, "auto" | "nodes" | "backup" | "logs") {
        " open"
    } else {
        ""
    };
    write!(
        html,
        r#"<details class="advanced-nav" data-disclosure="advanced"{open}><summary>{}</summary>"#,
        l("高级管理")
    )
    .unwrap();
    for id in ["auto", "nodes", "backup", "logs"] {
        if id == "backup" && (!connected || limited || demo) { continue; }
        render(&mut html, id);
    }
    html.push_str("</details>");
    render(&mut html, "api");
    let status = if ctx["error"] == "FORBIDDEN" {
        "调度管理需管理员身份"
    } else if demo {
        "演示模式"
    } else if connected {
        "已连接"
    } else {
        "调度未连接"
    };
    write!(html,r#"</nav><div class="aside-note"><span class="connection-dot{}"></span>{}<small>{}<br>{}</small>"#,
        if connected{" on"}else{""},l(status),l("按能力分配"),l("确认停止后释放")).unwrap();
    if let Some(version) = ctx["version"]
        .as_str()
        .filter(|version| !version.is_empty())
    {
        write!(html, "<small>v{}</small>", escape_markup(version)).unwrap();
    }
    html.push_str("</div>");
    html
}
fn header(ctx: &Value, labels: &Value) -> String {
    let page = field(&ctx["page"]);
    let mut html = format!("<h1>{}</h1>", label_link(labels, page));
    let note = match page {
        "inference" | "images" | "image-hub" => "",
        "api" => "接口标准、认证方式与可复制的请求示例。",
        "nodes" => "登记、审批与管理执行节点和服务权限。",
        "resources" => "查看执行资源、预约与排队任务。",
        _ => "统一管理模型、上游和调用；本地计算经过资源准入。",
    };
    if !note.is_empty() {
        write!(html, "<p>{}</p>", l(labels, note)).unwrap();
    }
    html
}
fn language(ctx: &Value, labels: &Value) -> String {
    let mut html = format!(
        r#"<label class="locale-control">{}<select aria-label="{}" data-action="language" data-focus="language">"#,
        icon("globe"),
        l(labels, "界面语言")
    );
    let option = |html: &mut String, id: &str, title: &str| {
        let selected = if ctx["preference"] == id {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<option value="{}"{selected}>{}</option>"#,
            escape_markup(id),
            escape_markup(title)
        )
        .unwrap();
    };
    option(
        &mut html,
        "auto",
        labels["跟随 VOS"].as_str().unwrap_or("跟随 VOS"),
    );
    for locale in ctx["locales"].as_array().into_iter().flatten() {
        option(&mut html, field(&locale[0]), field(&locale[1]));
    }
    html.push_str("</select></label>");
    html
}
fn alerts(html: &mut String, ctx: &Value, labels: &Value) {
    let l = |key| l(labels, key);
    let busy = ctx["busy"] == true;
    let page = field(&ctx["page"]);
    let vos = field(&ctx["vos_page"]);
    if !vos.is_empty() && vos != page {
        html.push_str(r#"<div class="vos-return">"#);
        button(html, "page", vos, &l("返回入口页面"), "quiet", false);
        html.push_str("</div>");
    }
    let stale = ctx["session_stale"] == true;
    let runtime = ctx["runtime_stale"] == true;
    if page != "api" && stale && ctx["clock_skew"] == true {
        write!(html, r#"<div class="error" role="alert">{}</div>"#, l("设备与浏览器时间相差超过 5 分钟。请核对 VOS 主机和电脑时间，校准后重新登录 VOS。")).unwrap();
    }
    if page != "api" && ctx["remote"] == true && stale {
        html.push_str(r#"<div class="panel session-notice" role="status">"#);
        if ctx["sign_in_failed"] == true {
            write!(html, "<span>{}</span>", l("登录未完成，请重试。")).unwrap();
        }
        button(
            html,
            "sign_in",
            "",
            &l("使用 VOS 登录"),
            "quiet",
            ctx["signing_in"] == true,
        );
        html.push_str("</div>");
    } else if page != "api"
        && (stale || runtime)
        && (ctx["connected"] != true || !matches!(page, "inference" | "image-hub"))
        && ctx["viewer"] != true
    {
        write!(
            html,
            r#"<div class="panel session-notice" role="status"><span>{}</span>"#,
            l(if runtime {
                "正在等待调度服务恢复，页面会自动重新连接。"
            } else if ctx["connected"] != true {
                "正在恢复 VOS 会话。若持续失败，请检查设备时间并重新登录 VOS。"
            } else {
                "正在恢复 VOS 会话，已加载的数据仍可查看。"
            })
        )
        .unwrap();
        button(html, "resume", "", &l("重试连接"), "quiet", false);
        html.push_str("</div>");
    }
    if matches!(page, "resources" | "nodes" | "inference" | "image-hub" | "images") && !field(&ctx["error"]).is_empty() {
        write!(
            html,
            r#"<div class="error" role="alert">{}"#,
            escape_markup(field(&ctx["error_label"]))
        )
        .unwrap();
        for key in ["error_code", "error_request_id"] {
            if let Some(value) = ctx[key].as_str().filter(|value| !value.is_empty()) {
                write!(html, "<code>{}</code>", escape_markup(value)).unwrap();
            }
        }
        html.push_str("</div>");
    }
    let setup = field(&ctx["setup_error"]);
    if !setup.is_empty() {
        write!(
            html,
            r#"<div class="error" role="alert">{}"#,
            escape_markup(field(&ctx["setup_label"]))
        )
        .unwrap();
        if let Some(id) = ctx["setup_request_id"].as_str().filter(|id| !id.is_empty()) {
            write!(
                html,
                "<small> {} {}</small>",
                l("请求 ID"),
                escape_markup(id)
            )
            .unwrap();
        }
        if setup == "PGV_EXISTING_DATABASE" {
            button(html, "recover", "", &l("恢复旧数据库连接"), "", busy);
        }
        button(html, "connect", "", &l("重试连接"), "", busy);
        html.push_str("</div>");
    }
}
fn notices(ctx: &Value, labels: &Value) -> String {
    let l = |key| l(labels, key);
    let mut html = String::new();
    alerts(&mut html, ctx, labels);
    if ctx["page"] == "overview" {
        write!(html,r#"<section class="overview-entry" aria-label="{}"><div class="overview-entry-tabs"><span aria-current="page">{}</span>"#,
            l("模型接入与调用"),l("调用概览")).unwrap();
        button(
            &mut html,
            "open_page",
            "models",
            &format!("{}{}{}", icon("server"), l("去配置上游模型"), icon("arrow")),
            "configure-models",
            false,
        );
        write!(
            html,
            "</div><p>{}</p></section>",
            l("先连接模型来源，再试聊或接入应用。模型、上游和调度设置集中管理。")
        )
        .unwrap();
        if ctx["connected"] == true {
            html.push_str(r#"<section class="unified-summary panel">"#);
            for (title, value) in [
                (
                    "就绪节点",
                    format!("{} / {}", ctx["ready_nodes"], ctx["nodes"]),
                ),
                ("正在执行", ctx["active"].to_string()),
                ("等待队列", ctx["queued"].to_string()),
            ] {
                button(
                    &mut html,
                    "open_page",
                    "resources",
                    &format!("{} {value}", l(title)),
                    "quiet",
                    false,
                );
            }
            write!(
                html,
                "<span>{}</span></section>",
                l("外部云模型不占本地资源预约")
            )
            .unwrap();
        }
    }
    if ctx["page"] == "api" {
        html.push_str(r#"<div class="documentation-tabs api-tabs">"#);
        for (key, title, pressed) in DOCS {
            let active = ctx["doc_mode"] == *key;
            let aria = if *pressed {
                format!(r#" aria-pressed="{active}""#)
            } else {
                String::new()
            };
            write!(html,r#"<button type="button" class="{}" data-action="docs" data-value="{key}" data-focus="docs:{key}"{aria}>{}</button>"#,
                if active{"current"}else{""},l(title)).unwrap();
        }
        html.push_str("</div>");
    }
    html
}
fn node_tabs(ctx: &Value, labels: &Value) -> String {
    let mut html = format!(
        r#"<nav class="documentation-tabs" aria-label="{}">"#,
        l(labels, "节点管理")
    );
    for (id, title) in NODE_TABS {
        button(
            &mut html,
            "node_tab",
            id,
            &l(labels, title),
            if ctx["node_tab"] == *id {
                "current"
            } else {
                ""
            },
            false,
        );
    }
    html.push_str("</nav>");
    html
}
fn login(ctx: &Value, labels: &Value) -> String {
    let mut html = format!(
        r#"<section class="login"><h2>{}</h2>"#,
        l(labels, "连接 VOS")
    );
    button(
        &mut html,
        "connect",
        "",
        &l(labels, "重试连接"),
        "",
        ctx["busy"] == true,
    );
    html.push_str("</section>");
    html
}

#[test]
fn cold_start_notices_are_visible_before_mount() {
    for page in ["inference", "image-hub"] {
        let ctx = json!({"page":page,"session_stale":true,"clock_skew":true,"connected":false});
        let html = notices(&ctx, &Value::Null);
        assert!(html.contains("5 分钟") && html.contains("resume"));
        assert!(notices(&json!({"page":page,"runtime_stale":true}), &Value::Null).contains("resume"));
    }
}
