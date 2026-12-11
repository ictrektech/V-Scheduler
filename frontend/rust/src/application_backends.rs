use crate::{encode_path_segment, escape_markup, field, node_identity};
use serde_json::{Value, json};
use std::fmt::Write;

const STATES: &[(&str, &str)] = &[
    ("pending", "等待部署"),
    ("running", "运行中"),
    ("failed", "部署失败"),
    ("stopped", "已停止"),
    ("stopping", "正在停止"),
    ("deleting", "正在删除"),
    ("removed", "已删除"),
    ("cleanup_failed", "清理未确认"),
];
const ERRORS: &[(&str, &str)] = &[
    (
        "BACKEND_DEPLOYMENT_FORBIDDEN",
        "当前应用身份或镜像不符合部署要求。",
    ),
    (
        "BACKEND_IMAGE_NOT_PUBLISHED",
        "应用没有为此节点的硬件 Profile 发布匹配镜像。",
    ),
    (
        "BACKEND_IMAGE_CATALOG_INVALID",
        "应用的发布镜像清单格式无效，请检查已安装的软件包。",
    ),
    (
        "BACKEND_TARGET_UNAVAILABLE",
        "目标节点未登记、地址已更改或暂不可读。",
    ),
    (
        "BACKEND_PROFILE_UNSUPPORTED",
        "目标节点与所选 Profile 不兼容。",
    ),
    (
        "BACKEND_PORT_IN_USE",
        "宿主机端口已被占用，请选择其他端口。",
    ),
    ("BACKEND_NO_PORTS", "该节点的部署端口已全部分配。"),
    (
        "BACKEND_IMAGE_PULL_FAILED",
        "镜像拉取失败，请检查目标节点的仓库访问权限和镜像地址。",
    ),
    (
        "BACKEND_DOCKER_ACCESS_DENIED",
        "SSH 已连接，但登录账户无法访问 Docker。",
    ),
    (
        "BACKEND_SSH_AUTH_REJECTED",
        "SSH 拒绝了已保存的凭据，请在节点管理中更新。",
    ),
    ("BACKEND_SSH_UNREACHABLE", "无法建立到目标节点的 SSH 连接。"),
    (
        "BACKEND_CLUSTER_PEER_UNAVAILABLE",
        "无法访问 VOS 集群对端，请检查入会状态和 HTTPS 信任。",
    ),
    (
        "BACKEND_CLUSTER_PROJECT_FAILED",
        "VOS Projects 部署失败，请查看目标节点的项目任务。",
    ),
    ("BACKEND_RUNTIME_UNAVAILABLE", "暂时无法读取后端运行状态。"),
    (
        "BACKEND_WEIGHT_CLEANUP_FAILED",
        "未能清理目标节点的权重副本，请检查目标镜像和连接后重试删除。",
    ),
    (
        "BACKEND_WEIGHT_DELETE_CONFLICT",
        "此部署的删除选项已提交，请用相同选项重试。",
    ),
    (
        "BACKEND_WEIGHT_DELETE_UNSUPPORTED",
        "只有支持权重传输的 SSH 后端可以清理权重副本。",
    ),
    (
        "BACKEND_CLEANUP_FAILED",
        "目标上未确认清理，请检查连接后重试删除。",
    ),
    (
        "BACKEND_START_FAILED",
        "容器启动失败，请检查镜像入口、运行时和端口。",
    ),
    ("BACKEND_BUSY", "正在处理上一次操作，请稍后重试。"),
];
const BAD_CONFIG: &str = "后端配置必须是 JSON 对象。";
const LABELS: &[&str] = &[
    "可用节点与 Profile",
    "API 文档",
    "SSH 节点",
    "VOS 集群成员",
    "模型权重：SSH 传输",
    "模型权重：优先 NFS",
    "尚未识别硬件 Profile",
    "暂无已登记的部署节点。",
    "后端部署",
    "刷新",
    "部署后端",
    "应用 ID",
    "目标节点与 Profile",
    "镜像地址",
    "容器端口",
    "宿主机端口",
    "自动分配",
    "CPU 限制（mCPU）",
    "不限",
    "内存限制（MiB）",
    "后端 JSON 配置",
    "应用镜像可从 V_SCHEDULER_BACKEND_CONFIG_B64 读取配置。",
    "取消",
    "部署参数",
    "内存",
    "启动后端",
    "停止",
    "删除",
    "暂无应用后端部署。",
    "删除此部署并释放端口？",
    "同时删除此部署在节点上的权重副本",
    "默认保留权重副本。选择删除时，仅清理此部署的传输目录，并保留 NFS 和其他应用数据。",
    "确认删除",
    "连接恢复后可重试，输入已保留。",
    "无法读取应用后端",
    BAD_CONFIG,
];
const DEPLOYMENTS: &str = "backend-deployments";
const LOAD: &[(&str, &str)] = &[
    ("nodes", "managed-nodes"),
    ("profiles", "compute-profiles"),
    ("options", "backend-deployment-access"),
    ("deployments", DEPLOYMENTS),
];
fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn translate<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}
fn lookup<'a>(entries: &[(&str, &'a str)], key: &'a str) -> &'a str {
    entries
        .iter()
        .find(|(id, _)| *id == key)
        .map_or(key, |(_, value)| *value)
}
fn record<'a>(values: &'a Value, field: &str, key: &Value) -> &'a Value {
    rows(values)
        .iter()
        .find(|row| row[field] == *key)
        .unwrap_or(&Value::Null)
}
fn request(effects: &mut Vec<Value>, path: &str, method: &str, body: Option<Value>, event: Value) {
    let mut output = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        output["body"] = body;
    }
    effects.push(output);
}
fn available(state: &Value) -> impl Iterator<Item = &Value> {
    rows(&state["options"]).iter().filter(|entry| {
        !rows(&entry["targets"]).is_empty() && !rows(&entry["repositories"]).is_empty()
    })
}
fn current_app(state: &Value) -> &Value {
    record(&state["options"], "app_id", &state["draft"]["app_id"])
}
fn target_key(target: &Value) -> String {
    serde_json::to_string(target).unwrap()
}
fn current_target(state: &Value) -> &Value {
    rows(&current_app(state)["targets"])
        .iter()
        .find(|target| target_key(target) == state["draft"]["target"].as_str().unwrap_or_default())
        .unwrap_or(&Value::Null)
}
fn select_default_target(state: &mut Value) {
    let first = rows(&current_app(state)["targets"])
        .first()
        .map(target_key)
        .unwrap_or_default();
    state["draft"]["target"] = json!(first);
}
fn selected_image(state: &Value) -> &str {
    let app = current_app(state);
    if app["automatic"] == true {
        field(&app["images"][field(&current_target(state)["profile"])])
    } else {
        field(&state["draft"]["image"]).trim()
    }
}
fn reload(state: &mut Value, effects: &mut Vec<Value>, initial: bool) {
    if state["reading"] == true {
        return;
    }
    let revision = state["revision"].as_u64().unwrap_or_default() + 1;
    state["revision"] = json!(revision);
    state["read_remaining"] = json!(if initial { 4 } else { 1 });
    state["reading"] = json!(true);
    state["read_failed"] = json!(false);
    for (key, path) in LOAD {
        if initial || *path == DEPLOYMENTS {
            request(
                effects,
                path,
                "GET",
                None,
                json!({"type":"loaded","key":key,"revision":revision,"initial":initial}),
            );
        }
    }
}
fn problem(event: &Value, user: bool) -> Value {
    if event["session_error"] == true && user {
        return json!({"label":"连接恢复后可重试，输入已保留。"});
    }
    if event["session_error"] == true || (!user && event["temporary"] == true) {
        return Value::Null;
    }
    let code = field(&event["code"]);
    let translated = lookup(ERRORS, code);
    if translated != code {
        json!({"label":translated})
    } else if !code.is_empty() {
        json!({"message":code})
    } else if let Some(message) = event["message"].as_str() {
        json!({"message":message})
    } else {
        json!({"label":"无法读取应用后端"})
    }
}
fn diag(event: &Value, effects: &mut Vec<Value>) {
    if event["session_error"] == true {
        effects.push(json!({"kind":"notify","name":"session"}));
    }
}
fn submit_body(state: &Value) -> Result<Option<Value>, ()> {
    let draft = &state["draft"];
    let target = current_target(state);
    let image = selected_image(state);
    if target.is_null() || image.is_empty() {
        return Ok(None);
    }
    let config = field(&draft["config"]);
    let config: Value =
        serde_json::from_str(if config.is_empty() { "{}" } else { config }).map_err(|_| ())?;
    if !config.is_object() {
        return Err(());
    }
    let mut body = json!({"app_id":draft["app_id"],"request_key":draft["request_key"],"target":target,"image":image,
        "container_port":draft["container_port"],"config":config});
    for key in ["host_port", "cpu_millicores", "memory_mib"] {
        if draft[key].as_u64().unwrap_or_default() > 0 {
            body[key] = draft[key].clone();
        }
    }
    Ok(Some(body))
}
fn mutate(
    state: &mut Value,
    effects: &mut Vec<Value>,
    path: &str,
    method: &str,
    body: Option<Value>,
    kind: &str,
) {
    state["busy"] = json!(true);
    state["error"] = Value::Null;
    request(
        effects,
        path,
        method,
        body,
        json!({"type":"mutated","kind":kind}),
    );
}
pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    if event["type"] == "labels" {
        return json!(
            LABELS
                .iter()
                .copied()
                .chain(STATES.iter().chain(ERRORS).map(|(_, label)| *label))
                .collect::<Vec<_>>()
        );
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({});
    }
    let mut effects = Vec::new();
    handle(&mut state, &mut effects, event, &input["context"]);
    let html = render(&state, &input["labels"]);
    json!({"html":html,"state":state,"effects":effects})
}
fn handle(state: &mut Value, effects: &mut Vec<Value>, event: &Value, context: &Value) {
    let kind = field(&event["type"]);
    let value = &event["value"];
    let busy = state["busy"] == true;
    match kind {
        "load" | "refresh" if !busy => {
            state["error"] = Value::Null;
            state["ready"] = json!(false);
            state["reading"] = json!(false);
            reload(state, effects, true);
        }
        "poll" if !busy => {
            let initial = state["ready"] != true;
            reload(state, effects, initial);
        }
        "loaded" if event["revision"] == state["revision"] => {
            let key = field(&event["key"]);
            if event["ok"] == true {
                state[key] = if key == "nodes" {
                    value.clone()
                } else {
                    value["items"].clone()
                };
            } else if event["initial"] == true {
                diag(event, effects);
                state["read_failed"] = json!(true);
                if state["error"].is_null() {
                    state["error"] = problem(event, false);
                }
            }
            let remaining = state["read_remaining"]
                .as_u64()
                .unwrap_or_default()
                .saturating_sub(1);
            state["read_remaining"] = json!(remaining);
            if remaining == 0 {
                state["reading"] = json!(false);
                if event["initial"] == true && state["read_failed"] != true {
                    state["ready"] = json!(true);
                }
            }
        }
        "api" => effects.push(json!({"kind":"notify","name":"api"})),
        "new" if !busy => {
            let app = available(state).next().map(|entry| entry["app_id"].clone());
            if let Some(app) = app {
                state["draft"] = json!({"app_id":app,"request_key":context["request_key"],"target":"",
                    "image":"","container_port":8080,"host_port":null,"cpu_millicores":null,"memory_mib":null,"config":"{}"});
                select_default_target(state);
            }
        }
        "draft" if !state["draft"].is_null() => {
            let key = field(&event["action"]);
            if state["draft"].get(key).is_some() {
                state["draft"][key] = value.clone();
                if key == "app_id" {
                    select_default_target(state);
                }
            }
        }
        "cancel_draft" => state["draft"] = Value::Null,
        "submit" if !busy && !state["draft"].is_null() => match submit_body(state) {
            Ok(Some(body)) => mutate(state, effects, DEPLOYMENTS, "POST", Some(body), "submit"),
            Ok(None) => {}
            Err(()) => state["error"] = json!({"label":BAD_CONFIG}),
        },
        "open_remove" if !busy => {
            let item = record(&state["deployments"], "id", value).clone();
            if !item.is_null() {
                state["remove_weights"] = json!(item["delete_weights"] == true);
                state["removing"] = item;
            }
        }
        "close_remove" if !busy => state["removing"] = Value::Null,
        "remove_weights" if state["removing"]["delete_weights"].is_null() => {
            state["remove_weights"] = value.clone()
        }
        "remove" if !busy && !state["removing"].is_null() => {
            let id = encode_path_segment(field(&state["removing"]["id"]));
            let query = if state["removing"]["can_delete_weights"] == true {
                format!("?delete_weights={}", state["remove_weights"] == true)
            } else {
                String::new()
            };
            mutate(
                state,
                effects,
                &format!("{DEPLOYMENTS}/{id}{query}"),
                "DELETE",
                None,
                "remove",
            );
        }
        "start" | "stop" if !busy && !record(&state["deployments"], "id", value).is_null() => {
            let id = encode_path_segment(field(value));
            mutate(
                state,
                effects,
                &format!("{DEPLOYMENTS}/{id}/{kind}"),
                "POST",
                None,
                kind,
            );
        }
        "mutated" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                match field(&event["kind"]) {
                    "submit" => state["draft"] = Value::Null,
                    "remove" => state["removing"] = Value::Null,
                    _ => {}
                }
                state["reading"] = json!(false);
                reload(state, effects, false);
            } else {
                diag(event, effects);
                state["error"] = problem(event, true);
            }
        }
        _ => {}
    }
}

fn label_text(labels: &Value, key: &str) -> String {
    escape_markup(translate(labels, key))
}
fn node_for<'a>(nodes: &'a Value, kind: &str, id: &Value) -> &'a Value {
    record(
        if kind == "ssh" {
            &nodes["items"]
        } else {
            &nodes["cluster_nodes"]
        },
        "id",
        id,
    )
}
fn kind_label<'a>(labels: &'a Value, kind: &str) -> &'a str {
    translate(
        labels,
        if kind == "ssh" {
            "SSH 节点"
        } else {
            "VOS 集群成员"
        },
    )
}
fn target_label(state: &Value, labels: &Value, kind: &str, id: &Value, profile: &Value) -> String {
    let identity = node_identity::identity(node_for(&state["nodes"], kind, id));
    let name = identity["name"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or(field(id));
    [
        kind_label(labels, kind),
        name,
        field(&identity["address"]),
        field(profile),
    ]
    .into_iter()
    .filter(|value| !value.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}
fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}
fn button(html: &mut String, title: &str, action: &str, value: &str, class: &str, busy: bool) {
    let id = escape_markup(value);
    write!(html,r#"<button type="button" class="{class}" data-action="{action}" data-value="{id}" data-focus="{action}:{id}"{}>{}</button>"#,
        disabled(busy),escape_markup(title)).unwrap();
}
fn option(html: &mut String, id: &str, text: &str, current: &Value) {
    let selected = if current == id { " selected" } else { "" };
    write!(
        html,
        r#"<option value="{}"{selected}>{}</option>"#,
        escape_markup(id),
        escape_markup(text)
    )
    .unwrap();
}
fn plain(value: &Value) -> String {
    if value.is_number() {
        value.to_string()
    } else {
        escape_markup(field(value))
    }
}
fn error(html: &mut String, state: &Value, labels: &Value) {
    let error = &state["error"];
    let text = error["label"]
        .as_str()
        .map(|key| translate(labels, key))
        .unwrap_or(field(&error["message"]));
    if !text.is_empty() {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            escape_markup(text)
        )
        .unwrap();
    }
}
fn targets(html: &mut String, state: &Value, labels: &Value) {
    let nodes = &state["nodes"];
    let ssh = rows(&nodes["items"])
        .iter()
        .filter(|node| node["access_mode"] != "local" && node["id"] != nodes["primary_node_id"])
        .collect::<Vec<_>>();
    let cluster = rows(&nodes["cluster_nodes"]);
    let profiles = rows(&state["profiles"]);
    if ssh.is_empty() && cluster.is_empty() {
        if state["ready"] == true {
            write!(
                html,
                r#"<p class="empty">{}</p>"#,
                label_text(labels, "暂无已登记的部署节点。")
            )
            .unwrap();
        }
        return;
    }
    html.push_str(r#"<div class="backend-targets">"#);
    for (kind, node) in ssh
        .iter()
        .map(|node| ("ssh", *node))
        .chain(cluster.iter().map(|node| ("cluster", node)))
    {
        let identity = node_identity::identity(node);
        let name = identity["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(field(&node["id"]));
        let summary = [field(&identity["address"]), kind_label(labels, kind)]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        write!(
            html,
            "<article><strong>{}</strong><small>{}</small>",
            escape_markup(name),
            escape_markup(&summary)
        )
        .unwrap();
        if kind == "ssh" {
            write!(
                html,
                "<small>{}</small>",
                label_text(
                    labels,
                    if node["app_model_hub_nfs"] == false {
                        "模型权重：SSH 传输"
                    } else {
                        "模型权重：优先 NFS"
                    }
                )
            )
            .unwrap();
        }
        html.push_str(r#"<div class="profile-tags">"#);
        if let Some(compatible) = node["compatible_profiles"].as_array().or_else(|| {
            ssh.iter()
                .find(|peer| peer["id"] == node["ssh_node_id"])
                .and_then(|peer| peer["compatible_profiles"].as_array())
        }) {
            for profile in compatible {
                write!(html, "<code>{}</code>", plain(profile)).unwrap();
            }
        } else if kind == "cluster" {
            for profile in profiles {
                write!(html, "<code>{}</code>", plain(&profile["name"])).unwrap();
            }
        }
        if field(&node["profile"]).is_empty() && kind == "cluster" {
            write!(
                html,
                "<span>{}</span>",
                label_text(labels, "尚未识别硬件 Profile")
            )
            .unwrap();
        }
        html.push_str("</div></article>");
    }
    html.push_str("</div>");
}
fn draft_input(
    html: &mut String,
    state: &Value,
    title: &str,
    key: &str,
    attributes: &str,
    placeholder: &str,
) {
    write!(html,r#"<label>{}<input data-action="draft" data-event="input" data-operation="{key}" data-focus="{key}" value="{}" placeholder="{}" {attributes}></label>"#,
        escape_markup(title),plain(&state["draft"][key]),escape_markup(placeholder)).unwrap();
}
fn render_draft(html: &mut String, state: &Value, labels: &Value) {
    let draft = &state["draft"];
    if draft.is_null() {
        return;
    }
    let l = |key| label_text(labels, key);
    let busy = state["busy"] == true;
    let app = current_app(state);
    let image = selected_image(state);
    let target = current_target(state);
    write!(html,r#"<form class="backend-form" data-submit="submit"><label>{}<select required data-action="draft" data-operation="app_id" data-focus="app_id">"#,
        l("应用 ID")).unwrap();
    for app in available(state) {
        let id = field(&app["app_id"]);
        option(html, id, id, &draft["app_id"]);
    }
    write!(html,r#"</select></label><label>{}<select required data-action="draft" data-operation="target" data-focus="target">"#,l("目标节点与 Profile")).unwrap();
    for target in rows(&app["targets"]) {
        let title = target_label(
            state,
            labels,
            field(&target["kind"]),
            &target["id"],
            &target["profile"],
        );
        option(html, &target_key(target), &title, &draft["target"]);
    }
    html.push_str("</select></label>");
    if app["automatic"] == true {
        write!(
            html,
            r#"<label>{}<input value="{}" readonly></label>"#,
            l("镜像地址"),
            escape_markup(image)
        )
        .unwrap();
    } else {
        write!(html,r#"<label>{}<input required maxlength="512" data-action="draft" data-event="input" data-operation="image" data-focus="image" value="{}" placeholder="registry.example.com/team/backend:jetson-thor">"#,
            l("镜像地址"),plain(&draft["image"])).unwrap();
        if !app.is_null() {
            let repositories = rows(&app["repositories"])
                .iter()
                .map(field)
                .collect::<Vec<_>>()
                .join(" · ");
            write!(html, "<small>{}</small>", escape_markup(&repositories)).unwrap();
        }
        html.push_str("</label>");
    }
    draft_input(
        html,
        state,
        translate(labels, "容器端口"),
        "container_port",
        r#"type="number" min="1" max="65535" required"#,
        "",
    );
    html.push_str(r#"<div class="backend-limits">"#);
    for (key, title, placeholder, min, max) in [
        ("host_port", "宿主机端口", "自动分配", 42000, 42999),
        ("cpu_millicores", "CPU 限制（mCPU）", "不限", 100, 128000),
        ("memory_mib", "内存限制（MiB）", "不限", 16, 1048576),
    ] {
        draft_input(
            html,
            state,
            translate(labels, title),
            key,
            &format!(r#"type="number" min="{min}" max="{max}""#),
            translate(labels, placeholder),
        );
    }
    write!(html,r#"</div><label>{}<textarea aria-label="{}" data-action="draft" data-event="input" data-operation="config" data-focus="config" rows="3" spellcheck="false">{}</textarea><small>{}</small></label><div class="buttons">"#,
        l("后端 JSON 配置"),l("后端 JSON 配置"),plain(&draft["config"]),l("应用镜像可从 V_SCHEDULER_BACKEND_CONFIG_B64 读取配置。")).unwrap();
    button(
        html,
        translate(labels, "取消"),
        "cancel_draft",
        "",
        "quiet",
        false,
    );
    write!(
        html,
        r#"<button type="submit"{}>{}</button></div></form>"#,
        disabled(busy || target.is_null() || image.is_empty()),
        l("部署后端")
    )
    .unwrap();
}
fn render_records(html: &mut String, state: &Value, labels: &Value) {
    let entries = rows(&state["deployments"])
        .iter()
        .filter(|item| item["state"] != "removed")
        .collect::<Vec<_>>();
    let l = |key| label_text(labels, key);
    let busy = state["busy"] == true;
    if entries.is_empty() {
        if state["ready"] == true && state["draft"].is_null() {
            write!(html, r#"<p class="empty">{}</p>"#, l("暂无应用后端部署。")).unwrap();
        }
        return;
    }
    html.push_str(r#"<div class="backend-records">"#);
    for item in entries {
        let id = field(&item["id"]);
        let target = target_label(
            state,
            labels,
            field(&item["target_kind"]),
            &item["target_id"],
            &item["profile"],
        );
        let status = field(&item["state"]);
        write!(
            html,
            "<article><div><strong>{}</strong><small>{}</small><small><code>{}</code></small>",
            plain(&item["app_id"]),
            escape_markup(&target),
            plain(&item["image"])
        )
        .unwrap();
        let endpoint = field(&item["endpoint"]);
        if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
            let endpoint = escape_markup(endpoint);
            write!(
                html,
                r#"<a href="{endpoint}" target="_blank" rel="noopener">{endpoint}</a>"#
            )
            .unwrap();
        } else {
            write!(
                html,
                "<small>{}:{}</small>",
                plain(&item["host"]),
                plain(&item["host_port"])
            )
            .unwrap();
        }
        let running = if status == "running" {
            "deployment-running"
        } else {
            ""
        };
        write!(
            html,
            r#"<small class="{running}">{}</small>"#,
            label_text(labels, lookup(STATES, status))
        )
        .unwrap();
        if let Some(error) = item["last_error"].as_str().filter(|e| !e.is_empty()) {
            write!(
                html,
                "<small>{}</small>",
                label_text(labels, lookup(ERRORS, error))
            )
            .unwrap();
        }
        let limits = |key: &str, unit: &str| {
            item[key]
                .as_u64()
                .filter(|limit| *limit > 0)
                .map_or_else(|| l("不限"), |limit| format!("{limit} {unit}"))
        };
        write!(html,r#"<details class="backend-parameters" data-disclosure="deployment:{}"><summary>{}</summary><small>{} {} · {} {}</small><small>CPU {} · {} {}</small>"#,
            escape_markup(id),l("部署参数"),l("容器端口"),plain(&item["container_port"]),l("宿主机端口"),plain(&item["host_port"]),
            limits("cpu_millicores","mCPU"),l("内存"),limits("memory_mib","MiB")).unwrap();
        if item["config"]
            .as_object()
            .is_some_and(|config| !config.is_empty())
        {
            write!(
                html,
                "<pre>{}</pre>",
                escape_markup(&serde_json::to_string_pretty(&item["config"]).unwrap())
            )
            .unwrap();
        }
        html.push_str(r#"</details></div><div class="buttons">"#);
        if matches!(status, "failed" | "stopped") {
            button(
                html,
                translate(labels, "启动后端"),
                "start",
                id,
                "quiet",
                busy,
            );
        }
        if matches!(status, "running" | "pending") {
            button(html, translate(labels, "停止"), "stop", id, "quiet", busy);
        }
        if status != "deleting" {
            button(
                html,
                translate(labels, "删除"),
                "open_remove",
                id,
                "quiet",
                busy,
            );
        }
        html.push_str("</div></article>");
    }
    html.push_str("</div>");
}
fn render_removal(html: &mut String, state: &Value, labels: &Value) {
    let item = &state["removing"];
    if item.is_null() {
        return;
    }
    let l = |key| label_text(labels, key);
    let busy = state["busy"] == true;
    let target = target_label(
        state,
        labels,
        field(&item["target_kind"]),
        &item["target_id"],
        &item["profile"],
    );
    write!(html,r#"<div class="modal-backdrop" data-self data-action="close_remove"><section class="modal" role="dialog" aria-modal="true" aria-labelledby="backend-remove-title"><h2 id="backend-remove-title">{}</h2><p>{} · {}</p>"#,
        l("删除此部署并释放端口？"),plain(&item["app_id"]),escape_markup(&target)).unwrap();
    if item["can_delete_weights"] == true {
        let checked = if state["remove_weights"] == true {
            " checked"
        } else {
            ""
        };
        write!(html,r#"<label><input type="checkbox" data-action="remove_weights" data-focus="remove_weights"{checked}{}> {}</label><p>{}</p>"#,
            disabled(busy||!item["delete_weights"].is_null()),l("同时删除此部署在节点上的权重副本"),
            l("默认保留权重副本。选择删除时，仅清理此部署的传输目录，并保留 NFS 和其他应用数据。")).unwrap();
    }
    error(html, state, labels);
    html.push_str(r#"<div class="buttons">"#);
    button(
        html,
        translate(labels, "取消"),
        "close_remove",
        "",
        "quiet",
        busy,
    );
    button(html, translate(labels, "确认删除"), "remove", "", "", busy);
    html.push_str("</div></section></div>");
}
fn render(state: &Value, labels: &Value) -> String {
    let l = |key| label_text(labels, key);
    let busy = state["busy"] == true;
    let mut html = String::from(r#"<div class="application-backends">"#);
    if state["removing"].is_null() {
        error(&mut html, state, labels);
    }
    write!(
        html,
        r#"<section class="section panel"><div class="section-head"><h2>{}</h2>"#,
        l("可用节点与 Profile")
    )
    .unwrap();
    button(
        &mut html,
        translate(labels, "API 文档"),
        "api",
        "",
        "quiet",
        false,
    );
    html.push_str("</div>");
    targets(&mut html, state, labels);
    write!(
        html,
        r#"</section><section class="section panel"><div class="section-head"><h2>{}</h2>"#,
        l("后端部署")
    )
    .unwrap();
    button(
        &mut html,
        translate(labels, "刷新"),
        "refresh",
        "",
        "quiet",
        busy,
    );
    button(
        &mut html,
        translate(labels, "部署后端"),
        "new",
        "",
        "",
        busy || available(state).next().is_none(),
    );
    html.push_str("</div>");
    render_draft(&mut html, state, labels);
    render_records(&mut html, state, labels);
    html.push_str("</section>");
    render_removal(&mut html, state, labels);
    html.push_str("</div>");
    html
}
