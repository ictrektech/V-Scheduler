use crate::{api_contract, escape_markup as esc, field, gateway_overview::table};
use serde_json::{Value, json};
use std::fmt::Write;

const PROVIDER_CATALOG: &str = "供应商目录来自 Models.dev，V-Scheduler 使用 Rust 实现原生协议和鉴权，并支持兼容供应商的透明代理。目录可以离线查看；调用模型需要相应的账号权限。";
const PROVIDER_SETUP: &str = "在模型与上游配置一次，VOS 内应用按权限共享使用。原生供应商通过 v-scheduler 的对话、Responses 和 Messages 接口访问。凭据保存在应用私有目录。OAuth 使用已有授权，可自动续期。应用注册的字段为 protocol=pi、provider 和 provider_credentials。";
const HEARTBEAT: &str = "手动上游与单模型是持久配置，不会过期。主动发现服务不可用时自动移除；程序注册服务按 heartbeat_after_seconds 发送心跳，heartbeat_timeout_seconds 默认 90 秒，兼容 ttl_seconds。healthy=false 立即下线；携带完整注册快照的心跳可在短暂掉线或网关重启后自动恢复。目录下线不释放运行中的资源，仍需停止确认。";
const AUTH_ENABLED: &str = "已启用身份校验：请求可携带有效 VOS token 或 <span class='mono'>Authorization: Bearer &lt;key&gt;</span>";
const LABELS: &[&str] = &[
    PROVIDER_CATALOG,
    PROVIDER_SETUP,
    HEARTBEAT,
    AUTH_ENABLED,
    "调用方",
    "地址",
    "VOS 内应用（正式地址）",
    "容器网络直连",
    "内网免鉴权",
    "携带",
    "则按用户归集",
    "VOS 内应用（兼容地址）",
    "正式地址统一使用 v-scheduler；其他名称均为兼容地址。新应用和已有应用后续适配均推荐使用 v-scheduler。",
    "局域网客户端",
    "为安装参数",
    "默认",
    "同域页面 / 其他 VOS 应用前端",
    "携带自身",
    "即可",
    "无需向",
    "注册",
    "鉴权",
    "内网免鉴权；宿主机端口暴露到不可信网络时建议在安装参数中开启",
    "8080、38120、6005 分别是网关、调度和模型管理入口。现有 host alias 保留。Ollama 容器内运行三个角色进程。",
    "以下文档由运行中的网关实时生成",
    "与当前版本支持的接口保持一致",
    "复制示例",
    "用量按用户归集",
    "可在",
    "总览",
    "按用户",
    "查看",
    "上游按可见范围共享，修改与路由配置仅限所有者和管理员",
    "服务凭据使用独立",
    "身份与权限",
    "无需鉴权",
    "内网匿名 / Key / OIDC 归因",
    "需 VOS 用户或网关 Key",
    "项操作",
];

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn span(value: &Value) -> String {
    format!(r#"<span class="mono">{}</span>"#, esc(field(value)))
}

fn sample(example: &Value, copy: &str) -> String {
    let example = field(example);
    if example.is_empty() {
        return String::new();
    }
    let text = esc(example);
    format!(
        r#"<pre class="ep-example">{text}</pre><button type="button" class="btn" data-copy-example>{copy}</button>"#
    )
}

pub(crate) fn render(bytes: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(bytes).unwrap_or_default();
    if input["operation"] == "labels" {
        return json!(LABELS);
    }
    let label = |key: &str| {
        esc(input["labels"]
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(key))
    };
    let doc = &input["doc"];
    let bases = &doc["base_urls"];
    let intro = table(
        vec![label("调用方"), label("地址")],
        [
            vec![
                label("VOS 内应用（正式地址）"),
                format!(r#"{}<div class="hint">{}，{}；{} fastpath token {}</div>"#,span(&bases["internal"]),label("容器网络直连"),label("内网免鉴权"),label("携带"),label("则按用户归集")),
            ],
            vec![
                label("VOS 内应用（兼容地址）"),
                format!(r#"{}<div class="hint">{}</div>"#,items(&bases["compatibility_aliases"]).map(|url| format!("<div>{}</div>",span(url))).collect::<String>(),label("正式地址统一使用 v-scheduler；其他名称均为兼容地址。新应用和已有应用后续适配均推荐使用 v-scheduler。")),
            ],
            vec![
                label("局域网客户端"),
                format!(r#"{}<div class="hint">host-port {} V_ROUTER_HOST_PORT（{} 22888）</div>"#,span(&input["lan"]),label("为安装参数"),label("默认")),
            ],
            vec![
                label("同域页面 / 其他 VOS 应用前端"),
                format!(r#"{}<div class="hint">{} VOS fastpath token {}，{} V-Router {}</div>"#,span(&bases["same_origin"]),label("携带自身"),label("即可"),label("无需向"),label("注册")),
            ],
            vec![
                label("鉴权"),
                if doc["key_required"] == true {
                    label(AUTH_ENABLED).replace("&lt;span class=&#39;mono&#39;&gt;", "<span class='mono'>").replace("&amp;lt;key&amp;gt;&lt;/span&gt;", "&lt;key&gt;</span>")
                } else {
                    label("内网免鉴权；宿主机端口暴露到不可信网络时建议在安装参数中开启")
                },
            ],
        ].into(),
        &[],
        "",
    ) + &format!(r#"<p class="hint">{}</p><div class="hint" style="margin-top:10px">{}（v{}），{}。</div>"#,
         label("8080、38120、6005 分别是网关、调度和模型管理入口。现有 host alias 保留。Ollama 容器内运行三个角色进程。"),
         label("以下文档由运行中的网关实时生成"),esc(field(&doc["version"])),label("与当前版本支持的接口保持一致"));
    let mut identity = String::new();
    for row in items(&doc["identity"]) {
        write!(identity,r#"<div class="ep"><div class="ep-head"><span class="pill kind">{}</span></div><div class="ep-desc">{}</div><div class="ep-desc">{}</div></div>"#,
            esc(field(&row["channel"])),span(&row["method"]),esc(field(&row["effect"]))).unwrap();
    }
    let copy = label("复制示例");
    for row in items(&doc["integration"]) {
        write!(
            identity,
            r#"<div class="ep"><strong>{}</strong><div class="ep-desc">{}</div>{}</div>"#,
            esc(field(&row["title"])),
            esc(field(&row["note"])),
            sample(&row["example"], &copy)
        )
        .unwrap();
    }
    write!(
        identity,
        r#"<div class="hint" style="margin-top:6px">{}，{}「{} · {}」{}。{}，{} Key {}。</div>"#,
        label("用量按用户归集"),
        label("可在"),
        label("总览"),
        label("按用户"),
        label("查看"),
        label("上游按可见范围共享，修改与路由配置仅限所有者和管理员"),
        label("服务凭据使用独立"),
        label("身份与权限")
    )
    .unwrap();
    let mut groups = String::new();
    let zh = field(&input["language"]).starts_with("zh");
    let spec = &input["spec"];
    for group in items(&doc["groups"]) {
        let title = esc(field(&group["title"]));
        let endpoints = items(&group["endpoints"]);
        let resource = group["id"] == "resource";
        groups.push_str(r#"<section class="card">"#);
        if resource {
            write!(
                groups,
                "<details><summary><strong>{title}</strong> · {} {}</summary>",
                endpoints.count(),
                label("项操作")
            )
            .unwrap();
        } else {
            write!(groups, "<h2>{title}</h2>").unwrap();
        }
        for endpoint in items(&group["endpoints"]) {
            let method = field(&endpoint["method"]);
            let path = field(&endpoint["path"]);
            let operation = &spec["paths"][path.replace("...}", "}")][method.to_ascii_lowercase()];
            let schema = if operation.is_object() {
                api_contract::operation(spec, operation, zh)
            } else {
                String::new()
            };
            let auth = label(match field(&endpoint["auth"]) {
                "public" => "无需鉴权",
                "inference" => "内网匿名 / Key / OIDC 归因",
                "manage" => "需 VOS 用户或网关 Key",
                other => other,
            });
            write!(groups,r#"<details class="ep"><summary class="ep-head"><span class="pill method m-{}">{}</span><span class="mono ep-path">{}</span><span class="muted">{}</span><span class="auth-tag">{auth}</span></summary><div class="ep-desc">{}</div>{schema}{}</details>"#,
             esc(&method.to_ascii_lowercase()),esc(method),esc(path),esc(field(&endpoint["summary"])),esc(field(&endpoint["desc"])),sample(&endpoint["example"],&copy)).unwrap();
        }
        if resource {
            groups.push_str("</details>");
        }
        groups.push_str("</section>");
    }
    let plain = |key: &str| {
        input["labels"]
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_owned()
    };
    json!({"intro":intro,"identity":identity,"groups":groups,"heartbeat":plain(HEARTBEAT),"provider":format!("{} {}",plain(PROVIDER_CATALOG),plain(PROVIDER_SETUP))})
}
