use crate::{encode_path_segment, escape_markup, field, node_identity};
use serde_json::{Value, json};
use std::fmt::Write;

const PROFILES: &[&str] = &[
    "jetson-thor",
    "dgx-spark",
    "jetson-orin",
    "arm-cpu",
    "amd-cpu",
    "amd-cuda",
    "arm-cuda",
    "sophon-bm1688",
];
const BASE: &str = "managed-nodes";
const FORM: &str = "managed-node-connection";

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn default_text<'a>(value: &'a Value, default: &'a str) -> &'a str {
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or(default)
}

fn fields(node: &Value) -> Value {
    let mode = if node["app_model_hub_local"] == true {
        "local"
    } else if node["app_model_hub_nfs"] == false {
        "copy"
    } else {
        "nfs"
    };
    json!({
        "name":field(&node["name"]),
        "host":field(&node["host"]),
        "ssh_port":node["ssh_port"].as_u64().unwrap_or(22),
        "ssh_user":field(&node["ssh_user"]),
        "auth_method":default_text(&node["auth_method"],"key"),
        "profile":default_text(&node["profile_override"],"auto"),
        "weight_mode":mode,
        "ssh_password":"",
        "ssh_key":"",
        "sudo_password":"",
    })
}

fn payload(form: &Value, include_mode: bool) -> Value {
    let mut body = json!({
        "name":field(&form["name"]).trim(),
        "host":field(&form["host"]).trim(),
        "ssh_port":form["ssh_port"],
        "ssh_user":field(&form["ssh_user"]).trim(),
        "auth_method":form["auth_method"],
        "profile":form["profile"],
    });
    let ssh = if form["auth_method"] == "password" {
        "ssh_password"
    } else {
        "ssh_key"
    };
    for key in [ssh, "sudo_password"] {
        if !field(&form[key]).is_empty() {
            body[key] = form[key].clone();
        }
    }
    if include_mode {
        body["app_model_hub_nfs"] = json!(form["weight_mode"] == "nfs");
        body["app_model_hub_local"] = json!(form["weight_mode"] == "local");
    }
    body
}

fn connection_changed(state: &Value) -> bool {
    let mut saved = payload(&fields(&state["edit"]), false);
    let mut draft = payload(&state["form"], false);
    saved["name"] = Value::Null;
    draft["name"] = Value::Null;
    saved != draft
}

fn endpoint(existing: &Value) -> String {
    existing["id"].as_str().map_or_else(
        || BASE.into(),
        |id| format!("{BASE}/{}", encode_path_segment(id)),
    )
}

fn request(effects: &mut Vec<Value>, path: &str, method: &str, body: Option<Value>, event: Value) {
    let mut request = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        request["body"] = body;
    }
    effects.push(request);
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>, now: u64) {
    if state["refreshing"] != true {
        state["last_read"] = json!(now);
        state["refreshing"] = json!(true);
        let revision = state["inventory_revision"].as_u64().unwrap_or_default() + 1;
        state["inventory_revision"] = json!(revision);
        request(
            effects,
            BASE,
            "GET",
            None,
            json!({"type":"inventory","revision":revision}),
        );
    }
}

fn probe(state: &mut Value, effects: &mut Vec<Value>, visible: bool) {
    let rev = state["probe"].as_u64().unwrap_or_default() + 1;
    state["probe"] = json!(rev);
    state["hub"] = json!("idle");
    state["hub_error"] = Value::Null;
    state["prompt"] = json!(false);
    if visible && state["form"]["weight_mode"] == "local" {
        effects.push(json!({"kind":"delay","milliseconds":250,"form":FORM,
            "event":{"type":"probe_ready","rev":rev}}));
    }
}

fn start_mutation(state: &mut Value) {
    state["busy"] = json!(true);
    state["error"] = Value::Null;
    state["feedback"] = Value::Null;
}

fn deploy(effects: &mut Vec<Value>, node: &Value) {
    effects.push(
        json!({"kind":"notify","name":"deploy","value":{"id":node["id"],"name":node["name"]}}),
    );
}

fn node<'a>(state: &'a Value, id: &Value) -> &'a Value {
    items(&state["nodes"])
        .iter()
        .find(|node| node["id"] == *id)
        .unwrap_or(&Value::Null)
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let action = field(&event["type"]);
    if action == "labels" {
        return json!([]);
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"profiles":PROFILES,"nodes":[],"cluster":[]});
    }
    let context = &input["context"];
    let visible = context["visible"] != false;
    let zh = field(&context["locale"]).starts_with("zh");
    let now = context["now"].as_u64().unwrap_or_default();
    state["locale_zh"] = json!(zh);
    let mut effects = Vec::new();
    if state["visible"] != visible {
        state["visible"] = json!(visible);
        probe(&mut state, &mut effects, visible);
    }
    handle(action, event, &mut state, &mut effects, visible, now);
    let private = json!({
        "ssh_password":state["form"]["ssh_password"],
        "ssh_key":state["form"]["ssh_key"],
        "sudo_password":state["form"]["sudo_password"],
    });
    json!({"html":render(&state, zh),"state":state,"effects":effects,"privateFields":private})
}

fn update_inventory(event: &Value, state: &mut Value, effects: &mut Vec<Value>) {
    state["refreshing"] = json!(false);
    let result = &event["value"];
    if event["ok"] == true && result["items"].is_array() {
        let primary = &result["primary_node_id"];
        state["primary"] = items(&result["items"])
            .iter()
            .find(|row| {
                row["access_mode"] == "local" || (!primary.is_null() && row["id"] == *primary)
            })
            .cloned()
            .unwrap_or_default();
        if let Some(pending) = state["power"].as_object_mut() {
            pending.retain(|id, op| {
                items(&result["items"]).iter().any(|row| {
                    row["id"] == id.as_str()
                        && row["status"] == "online"
                        && row["last_checked_at"] == op["checked"]
                })
            });
        }
        if result["can_manage"] == true {
            request(
                effects,
                "inference/runtime/health",
                "GET",
                None,
                json!({"type":"power_health","revision":event["revision"]}),
            );
        }
        state["nodes"] = json!(
            items(&result["items"])
                .iter()
                .filter(|node| node["access_mode"] != "local" && node["id"] != *primary)
                .collect::<Vec<_>>()
        );
        if result["cluster_nodes"].is_array() {
            state["cluster"] = result["cluster_nodes"].clone();
        }
        state["manage"] = json!(result["can_manage"] == true);
        state["loaded"] = json!(true);
        state["recovering"] = json!(false);
        state["failures"] = json!(0);
        if state["manage"] != true {
            state["form"] = Value::Null;
            probe(state, effects, false);
        }
    } else if event["session_error"] == true || event["temporary"] == true {
        state["recovering"] = json!(true);
        if event["session_error"] == true {
            effects.push(json!({"kind":"notify","name":"session"}));
        }
    } else {
        state["recovering"] = json!(false);
        state["failures"] = json!(state["failures"].as_u64().unwrap_or_default() + 1);
        state["inventory_error"] = json!(field(&event["code"]));
    }
    if state["awaiting_inventory"] == true {
        state["busy"] = json!(false);
        state["awaiting_inventory"] = json!(false);
    }
}

fn update_probe(event: &Value, state: &mut Value) {
    match (&event["ok"], &event["value"]["target_model_hub_available"]) {
        (Value::Bool(true), Value::Bool(true)) => {
            state["hub"] = json!("ready");
            state["prompt"] = json!(false);
        }
        (Value::Bool(true), Value::Bool(false)) => {
            state["hub"] = json!("missing");
            state["prompt"] = json!(true);
        }
        _ => {
            state["hub"] = json!("error");
            if event["ok"] != true {
                state["hub_error"] = json!(field(&event["code"]));
            }
        }
    }
}

fn handle(
    action: &str,
    event: &Value,
    state: &mut Value,
    effects: &mut Vec<Value>,
    visible: bool,
    now: u64,
) {
    let busy = state["busy"] == true;
    let manage = state["manage"] == true;
    match action {
        "load" | "refresh" => refresh(state, effects, now),
        "poll"
            if visible
                && !busy
                && (state["recovering"] == true
                    || now.saturating_sub(state["last_read"].as_u64().unwrap_or_default())
                        >= 10_000) =>
        {
            refresh(state, effects, now);
        }
        "inventory" if event["revision"] == state["inventory_revision"] => {
            update_inventory(event, state, effects)
        }
        "power_health" if event["revision"] == state["inventory_revision"] => {
            state["power_ready"] = json!(event["ok"] == true && event["value"]["ready"] == true);
        }
        "shutdown" | "reboot" | "power_confirmed"
            if manage && !busy && state["power_ready"] == true =>
        {
            let confirmed = action == "power_confirmed";
            let key = if confirmed {
                &event["node_id"]
            } else {
                &event["value"]
            };
            let id = field(key);
            let op = if confirmed {
                field(&event["operation"])
            } else {
                action
            };
            let target = if state["primary"]["id"] == id {
                &state["primary"]
            } else {
                node(state, key)
            };
            if id.is_empty()
                || !matches!(op, "shutdown" | "reboot")
                || target["status"] != "online"
                || !state["power"][id].is_null()
            {
                return;
            }
            if !confirmed {
                let zh = state["locale_zh"] == true;
                let verb = if op == "shutdown" {
                    localized(zh, "关机", "Shut down")
                } else {
                    localized(zh, "重启", "Restart")
                };
                let name = field(&target["name"]);
                let host = field(&target["host"]);
                let warning = if target["access_mode"] == "local" {
                    localized(
                        zh,
                        "主节点操作会中断调度服务。",
                        "This will interrupt the scheduler on the primary node.",
                    )
                } else {
                    ""
                };
                effects.push(json!({"kind":"confirm","text":format!("{verb} {name} ({host})? {warning}"),"event":{"type":"power_confirmed","operation":op,"node_id":id}}));
            } else if event["ok"] == true {
                let pending = json!({"op":op,"checked":target["last_checked_at"]});
                state["power"][id] = pending;
                start_mutation(state);
                request(
                    effects,
                    &format!("inference/runtime/nodes/{}/power", encode_path_segment(id)),
                    "POST",
                    Some(json!({"action":op,"force":false})),
                    json!({"type":"mutation","operation":"power","node_id":id}),
                );
            }
        }
        "add" | "edit" if manage && !busy => {
            state["edit"] = if action == "add" {
                Value::Null
            } else {
                node(state, &event["value"]).clone()
            };
            state["form"] = fields(&state["edit"]);
            request(
                effects,
                "compute-profiles",
                "GET",
                None,
                json!({"type":"profiles"}),
            );
            probe(state, effects, visible);
        }
        "profiles" if event["ok"] == true && event["value"]["items"].is_array() => {
            state["profiles"] = json!(
                items(&event["value"]["items"])
                    .iter()
                    .filter_map(|profile| profile["name"].as_str())
                    .collect::<Vec<_>>()
            );
        }
        "form_edit" if !state["form"].is_null() => {
            let key = field(&event["action"]);
            if state["form"].get(key).is_some() && state["form"][key] != event["value"] {
                state["form"][key] = event["value"].clone();
                probe(state, effects, visible);
            }
        }
        "cancel_form" if !busy => {
            state["form"] = Value::Null;
            probe(state, effects, visible);
        }
        "probe_again" => probe(state, effects, visible),
        "probe_ready" if event["rev"] == state["probe"] && event["ok"] == true => {
            state["hub"] = json!("checking");
            request(
                effects,
                &format!("{}/model-hub-check", endpoint(&state["edit"])),
                "POST",
                Some(payload(&state["form"], false)),
                json!({"type":"probe_result","rev":event["rev"]}),
            );
        }
        "probe_result" if event["rev"] == state["probe"] => update_probe(event, state),
        "open_prompt" if state["hub"] == "missing" => state["prompt"] = json!(true),
        "close_prompt" => state["prompt"] = json!(false),
        "save" | "deploy_ready" if manage && !busy && !state["form"].is_null() => {
            let for_deploy = action == "deploy_ready";
            if for_deploy {
                state["prompt"] = json!(false);
                if state["hub"] != "missing" {
                    return;
                }
                if !state["edit"].is_null() && !connection_changed(state) {
                    deploy(effects, &state["edit"]);
                    return;
                }
            } else if state["form"]["weight_mode"] == "local" && state["hub"] != "ready" {
                return;
            }
            start_mutation(state);
            let method = if state["edit"].is_null() {
                "POST"
            } else {
                "PUT"
            };
            request(
                effects,
                &endpoint(&state["edit"]),
                method,
                Some(payload(&state["form"], !for_deploy)),
                json!({"type":"mutation","operation":if for_deploy {"deploy"}else{"save"}}),
            );
        }
        "rescan" | "runtime" | "remove" | "remove_confirmed" if manage && !busy => {
            let id = if action == "remove_confirmed" {
                &event["node_id"]
            } else {
                &event["value"]
            };
            let target = node(state, id);
            if target.is_null() {
                return;
            }
            let path = endpoint(target);

            if action == "remove" {
                let name = field(&target["name"]);
                let question = if state["locale_zh"] == true {
                    format!("移除节点「{name}」的连接配置？")
                } else {
                    format!("Remove the saved connection for {name}?")
                };
                effects.push(json!({"kind":"confirm","text":question,
                    "event":{"type":"remove_confirmed","node_id":target["id"]}}));
            } else if action != "remove_confirmed" || event["ok"] == true {
                start_mutation(state);
                if action == "rescan" {
                    state["checking"] = id.clone();
                }
                if action == "remove_confirmed" {
                    request(
                        effects,
                        &path,
                        "DELETE",
                        None,
                        json!({"type":"mutation","operation":"remove"}),
                    );
                } else {
                    request(
                        effects,
                        &format!("{path}/{action}"),
                        "POST",
                        Some(json!({})),
                        json!({"type":"mutation","operation":action}),
                    );
                }
            }
        }
        "mutation" => {
            state["checking"] = Value::Null;
            if event["operation"] == "power" && event["ok"] != true {
                state["power"][field(&event["node_id"])] = Value::Null;
            }
            if event["ok"] == true {
                match field(&event["operation"]) {
                    "save" => {
                        state["form"] = Value::Null;
                        probe(state, effects, false);
                    }
                    "deploy" => {
                        state["edit"] = event["value"].clone();
                        state["form"] = fields(&state["edit"]);
                        state["form"]["weight_mode"] = json!("local");
                        probe(state, effects, visible);
                        deploy(effects, &state["edit"]);
                    }
                    "runtime" => state["feedback"] = json!(field(&event["value"]["image"])),
                    _ => {}
                }
            } else if event["operation"] == "save" && event["code"] == "NODE_MODEL_HUB_REQUIRED" {
                state["hub"] = json!("missing");
                state["prompt"] = json!(true);
            } else {
                state["error"] = json!(field(&event["code"]));
            }
            state["awaiting_inventory"] = json!(true);
            state["refreshing"] = json!(false);
            refresh(state, effects, now);
        }
        _ => {}
    }
}

fn describe(code: &str, zh: bool) -> &'static str {
    let (cn, en) = match code {
        "NODE_HAS_SCHEDULER_WORK" => (
            "节点有调度任务，请先停止任务再操作。",
            "Stop active scheduler work before using power controls.",
        ),
        "NODE_MODEL_HUB_PROFILE_MISMATCH" => (
            "所选 Profile 与实际节点或 Model Hub 不匹配。请核对 Profile。",
            "The selected Profile does not match the node or its Model Hub. Check the Profile.",
        ),
        "NODE_MODEL_HUB_UNAVAILABLE" => (
            "目标已有 Model Hub，请检查服务是否运行、权重目录是否就绪。",
            "The target has a Model Hub. Check that the service is running and its weights are accessible.",
        ),
        "NODE_MODEL_HUB_CHECK_FAILED" => (
            "无法检查目标 Model Hub，请检查 SSH 和 Docker 后重试。",
            "Could not check the target Model Hub. Check SSH and Docker, then retry.",
        ),
        "NODE_SSH_FAILED" => (
            "SSH 连接或命令执行失败。请检查连接配置，或稍后重试。",
            "SSH connection or command failed. Check the connection settings or try again shortly.",
        ),
        "NODE_IMAGE_PULL_FAILED" => (
            "镜像拉取失败，请检查节点到镜像仓库的连接。",
            "Could not pull the image. Check registry access from the node.",
        ),
        "NODE_CONTAINER_START_FAILED" => (
            "测试容器未成功启动。",
            "The test container did not start successfully.",
        ),
        "UNAUTHENTICATED" => (
            "VOS 会话暂不可用，正在尝试恢复。",
            "The VOS session is temporarily unavailable. Retrying.",
        ),
        "FORBIDDEN" => (
            "当前身份没有读取节点列表的权限。",
            "This identity is not authorized to read the node inventory.",
        ),
        "NODE_MANAGER_DISABLED" => (
            "SSH 节点管理服务未启用。",
            "The SSH node manager is disabled.",
        ),
        "NODE_SSH_AUTH_REJECTED" => (
            "SSH 鉴权未通过，请检查连接账户和凭据。",
            "SSH authentication failed. Check the account and saved credentials.",
        ),
        "NODE_SSH_SUDO_FAILED" => (
            "SSH 已连通，但无法通过已保存的方式取得 sudo 权限。",
            "SSH connected, but the saved sudo configuration did not authorize the check.",
        ),
        "NODE_SSH_CHECK_TIMEOUT" => ("SSH 连接验证超时。", "SSH verification timed out."),
        "NODE_SSH_UNREACHABLE" => ("无法连接节点的 SSH 端口。", "Could not reach the SSH port."),
        "NODE_MANAGER_UNAVAILABLE" => (
            "节点服务暂不可用。",
            "The node manager is temporarily unavailable.",
        ),
        _ => ("节点操作失败。", "Node operation failed."),
    };
    localized(zh, cn, en)
}

fn localized<'a>(zh: bool, cn: &'a str, en: &'a str) -> &'a str {
    if zh { cn } else { en }
}

fn disabled(condition: bool) -> &'static str {
    if condition { " disabled" } else { "" }
}

fn button(html: &mut String, label: &str, action: &str, value: &str, busy: bool) {
    let value = escape_markup(value);
    let disabled = disabled(busy);
    let style = if action == "add" || action == "deploy_ready" {
        ""
    } else {
        "quiet"
    };
    write!(html, r#"<button type="button" class="{style}" data-action="{action}" data-value="{value}" data-focus="{action}:{value}"{disabled}>{label}</button>"#).unwrap();
}

fn option(html: &mut String, value: &str, title: &str, current: &Value) {
    let selected = if current == value { " selected" } else { "" };
    write!(
        html,
        r#"<option value="{}"{selected}>{}</option>"#,
        escape_markup(value),
        escape_markup(title)
    )
    .unwrap();
}

fn input(html: &mut String, label: &str, name: &str, form: &Value, attributes: &str) {
    let value = if form[name].is_number() {
        form[name].to_string()
    } else {
        escape_markup(field(&form[name]))
    };
    write!(html, r#"<label>{label}<input data-event="input" data-action="form_edit" data-operation="{name}" data-focus="{name}" value="{value}" {attributes}></label>"#).unwrap();
}

fn render_form(html: &mut String, state: &Value, zh: bool) {
    let l = |cn, en| localized(zh, cn, en);
    let form = &state["form"];
    if state["manage"] != true || form.is_null() {
        return;
    }
    let busy = state["busy"] == true;
    write!(
        html,
        r#"<form class="node-form" id="{FORM}" data-submit="save">"#
    )
    .unwrap();
    input(
        html,
        l("节点名称", "Node name"),
        "name",
        form,
        r#"required maxlength="128""#,
    );
    input(
        html,
        l("主机地址", "Host"),
        "host",
        form,
        r#"required maxlength="255""#,
    );
    input(
        html,
        l("SSH 端口", "SSH port"),
        "ssh_port",
        form,
        r#"type="number" min="1" max="65535" required"#,
    );
    input(
        html,
        l("SSH 用户", "SSH user"),
        "ssh_user",
        form,
        r#"required maxlength="64""#,
    );

    write!(html, r#"<label>{}<select data-action="form_edit" data-operation="auth_method" data-focus="auth_method">"#, l("认证方式", "Authentication")).unwrap();
    option(html, "key", l("私钥", "Private key"), &form["auth_method"]);
    option(
        html,
        "password",
        l("密码", "Password"),
        &form["auth_method"],
    );
    html.push_str(r#"</select></label><label>Profile<select data-action="form_edit" data-operation="profile" data-focus="profile">"#);
    option(html, "auto", l("自动识别", "Auto-detect"), &form["profile"]);
    let profiles = items(&state["profiles"]);
    if form["profile"] != "auto" && !profiles.contains(&form["profile"]) {
        let current = field(&form["profile"]);
        option(html, current, current, &form["profile"]);
    }
    for profile in profiles.iter().filter_map(Value::as_str) {
        option(html, profile, profile, &form["profile"]);
    }
    write!(html, r#"</select></label><label>{}<select data-action="form_edit" data-operation="weight_mode" data-focus="weight_mode">"#, l("应用后端的 Model Hub 权重", "Model Hub weights for application backends")).unwrap();
    for (id, cn, en) in [
        (
            "local",
            "复用目标节点 Model Hub（无需 NFS）",
            "Reuse target Model Hub (no NFS)",
        ),
        (
            "nfs",
            "优先使用只读 NFS 共享",
            "Prefer read-only NFS sharing",
        ),
        (
            "copy",
            "关闭 NFS，直接复制权重",
            "Disable NFS and copy weights",
        ),
    ] {
        option(html, id, l(cn, en), &form["weight_mode"]);
    }
    html.push_str("</select>");
    if form["weight_mode"] == "local" {
        match field(&state["hub"]) {
            "checking" => write!(
                html,
                r#"<small role="status">{}</small>"#,
                l("正在检查后端…", "Checking backend…")
            )
            .unwrap(),
            "idle" => write!(
                html,
                "<small>{}</small>",
                l("请先填好连接信息。", "Enter the connection details first.")
            )
            .unwrap(),
            "error" => {
                html.push_str("<div>");
                if let Some(code) = state["hub_error"].as_str() {
                    write!(
                        html,
                        r#"<small role="status">{}</small>"#,
                        describe(code, zh)
                    )
                    .unwrap();
                }
                button(html, l("重新检查", "Check again"), "probe_again", "", false);
                html.push_str("</div>");
            }
            "missing" => button(
                html,
                l("去部署", "Go to deployment"),
                "open_prompt",
                "",
                false,
            ),
            _ => {}
        }
    }
    html.push_str("</label>");

    let required = if state["edit"]["auth_method"] == form["auth_method"] {
        ""
    } else {
        " required"
    };
    if form["auth_method"] == "password" {
        write!(html,r#"<label>{}<input type="password" autocomplete="new-password" data-event="input" data-action="form_edit" data-operation="ssh_password" data-private-field="ssh_password" data-focus="ssh_password"{required}></label>"#,l("SSH 密码", "SSH password")).unwrap();
    } else {
        write!(html,r#"<label>{}<textarea rows="4" spellcheck="false" data-event="input" data-action="form_edit" data-operation="ssh_key" data-private-field="ssh_key" data-focus="ssh_key"{required}></textarea></label>"#,l("SSH 私钥", "SSH private key")).unwrap();
    }
    write!(html,r#"<label>{}<input type="password" autocomplete="new-password" data-event="input" data-action="form_edit" data-operation="sudo_password" data-private-field="sudo_password" data-focus="sudo_password"></label>"#,l("sudo 密码（可选）", "sudo password (optional)")).unwrap();
    if !state["edit"].is_null() {
        write!(
            html,
            "<p>{}</p>",
            l(
                "凭据留空会保留已保存的值。",
                "Leave credentials blank to keep the saved values."
            )
        )
        .unwrap();
    }
    write!(
        html,
        r#"<div class="node-actions"><button type="submit"{}>{}</button>"#,
        disabled(busy || (form["weight_mode"] == "local" && state["hub"] != "ready")),
        l("连接并保存", "Connect and save")
    )
    .unwrap();
    button(html, l("取消", "Cancel"), "cancel_form", "", busy);
    html.push_str("</div></form>");

    if state["prompt"] == true {
        write!(html,r#"<dialog data-modal data-cancel="close_prompt" aria-labelledby="model-hub-deployment-title"><h3 id="model-hub-deployment-title">{}</h3><div class="node-actions">"#,l("请先部署 Model Hub 后端","Deploy the Model Hub backend first")).unwrap();
        button(html, l("取消", "Cancel"), "close_prompt", "", false);
        let label = if state["edit"].is_null() {
            l("添加节点并去部署", "Add node and go to deployment")
        } else if connection_changed(state) {
            l("保存连接并去部署", "Save connection and go to deployment")
        } else {
            l("去部署", "Go to deployment")
        };
        button(html, label, "deploy_ready", "", busy);
        html.push_str("</div></dialog>");
    }
}

fn render_node(html: &mut String, entry: &Value, state: &Value, zh: bool, cluster_only: bool) {
    let l = |cn, en| localized(zh, cn, en);
    let identity = node_identity::identity(entry);
    let summary = ["address", "profile"]
        .into_iter()
        .map(|key| field(&identity[key]))
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    write!(
        html,
        r#"<div class="compute-node"><div><strong>{}</strong><div>{}</div>"#,
        escape_markup(field(&identity["name"])),
        escape_markup(&summary)
    )
    .unwrap();
    if cluster_only {
        write!(
            html,
            "<small>{} · {}</small></div></div>",
            l("VOS 集群成员", "VOS cluster member"),
            escape_markup(field(&entry["role"]))
        )
        .unwrap();
        return;
    }
    let id = field(&entry["id"]);
    let primary = entry["id"] == state["primary"]["id"];
    let pending = state["power"][id]["op"].as_str();
    let badge = crate::inference_nodes::power_badge(
        entry,
        pending,
        state["checking"] == id,
        if zh {
            |cn, _| escape_markup(cn)
        } else {
            |_, en| escape_markup(en)
        },
    );
    if primary {
        html.push_str(l("主节点（本机）", "Primary node (local)"));
    }
    write!(html, " {badge}<small>").unwrap();
    if let Some(code) = entry["connection_error"]
        .as_str()
        .filter(|code| !code.is_empty())
    {
        write!(html, " · {}", describe(code, zh)).unwrap();
    }
    html.push_str("</small></div><div class=\"node-actions\">");
    if state["manage"] == true {
        let busy = state["busy"] == true;
        let blocked = busy
            || pending.is_some()
            || entry["status"] != "online"
            || state["power_ready"] != true;
        if !primary {
            button(html, l("重新扫描", "Rescan"), "rescan", id, busy);
        }
        button(html, l("关机", "Shut down"), "shutdown", id, blocked);
        button(html, l("重启", "Restart"), "reboot", id, blocked);
    }
    if !primary {
        write!(
            html,
            r#"<details data-disclosure="node-{}"><summary>{}</summary>"#,
            escape_markup(id),
            l("更多", "More")
        )
        .unwrap();
        let weights = if entry["app_model_hub_local"] == true {
            l(
                "模型权重：目标节点 Model Hub",
                "Model weights: target Model Hub",
            )
        } else if entry["app_model_hub_nfs"] == false {
            l("模型权重：直接复制", "Model weights: copy")
        } else {
            l("模型权重：优先 NFS", "Model weights: prefer NFS")
        };
        write!(html, "<small>{weights}</small>").unwrap();
        if items(&state["cluster"])
            .iter()
            .any(|member| member["ssh_node_id"] == entry["id"])
        {
            write!(
                html,
                "<small>{}</small>",
                l("VOS 集群成员", "VOS cluster member")
            )
            .unwrap();
        }

        if state["manage"] == true {
            for (action, cn, en) in [
                ("edit", "编辑", "Edit"),
                ("runtime", "验证容器运行", "Check container runtime"),
                ("remove", "移除", "Remove"),
            ] {
                button(html, l(cn, en), action, id, state["busy"] == true);
            }
        }
        html.push_str("</details>");
    }
    html.push_str("</div>");
    html.push_str("</div>");
}

fn render(state: &Value, zh: bool) -> String {
    let l = |cn, en| localized(zh, cn, en);
    let list_failed = state["failures"].as_u64().unwrap_or_default() >= 2;
    let mut html = format!(
        r#"<section class="section panel compute-nodes"><div class="section-head"><h2>{}</h2>"#,
        l("节点概览", "Node overview")
    );
    if state["manage"] == true {
        button(
            &mut html,
            l("添加节点", "Add node"),
            "add",
            "",
            state["busy"] == true,
        );
    }
    if list_failed {
        button(
            &mut html,
            l("重试读取", "Retry loading"),
            "refresh",
            "",
            state["busy"] == true || state["refreshing"] == true,
        );
    }
    html.push_str("</div>");
    if let Some(code) = state["error"].as_str() {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            describe(code, zh)
        )
        .unwrap();
    }
    let loaded = state["loaded"] == true;
    if state["recovering"] == true {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            l(
                "正在恢复连接，节点列表将自动刷新。",
                "Recovering the connection. The node list will refresh automatically."
            )
        )
        .unwrap();
    } else if list_failed {
        let message = if loaded {
            l(
                "节点列表暂时无法刷新，以下为上次读取的记录。",
                "Could not refresh nodes. Showing the last loaded list.",
            )
        } else {
            l("暂时无法读取节点列表。", "Could not load the node list.")
        };
        write!(
            html,
            r#"<p role="status">{message} {}</p>"#,
            describe(field(&state["inventory_error"]), zh)
        )
        .unwrap();
    } else if !loaded {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            l("正在读取节点列表…", "Loading nodes…")
        )
        .unwrap();
    }
    if let Some(image) = state["feedback"].as_str() {
        write!(
            html,
            r#"<p role="status">{} · {}</p>"#,
            l(
                "镜像拉取和容器启动成功",
                "Image pull and container start succeeded"
            ),
            escape_markup(image)
        )
        .unwrap();
    }
    render_form(&mut html, state, zh);
    let ssh = items(&state["nodes"]);
    let cluster = items(&state["cluster"])
        .iter()
        .filter(|node| {
            !node["ssh_node_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        })
        .collect::<Vec<_>>();
    if loaded && !list_failed {
        let online = ssh.iter().filter(|n| n["status"] == "online").count();
        crate::workspace::metrics(
            &mut html,
            &[
                (l("SSH 节点", "SSH nodes"), Some(ssh.len()), "total"),
                (l("在线", "Online"), Some(online), "success"),
                (l("离线", "Offline"), Some(ssh.len() - online), "warning"),
                (
                    l("未绑定 SSH 的集群成员", "Members without SSH binding"),
                    Some(cluster.len()),
                    "muted",
                ),
            ],
        );
    }
    if state["manage"] == true && state["power_ready"] == false {
        write!(
            html,
            "<p>{}</p>",
            l(
                "推理运行时未启用或未就绪，暂不可关机或重启。",
                "Shutdown and restart require an enabled, ready inference runtime."
            )
        )
        .unwrap();
    }
    if state["primary"].is_object() {
        render_node(&mut html, &state["primary"], state, zh, false);
    }
    if state["primary"].is_null() && loaded && !list_failed && ssh.is_empty() && cluster.is_empty()
    {
        write!(
            html,
            "<p>{}</p>",
            l("暂无已纳管节点。", "No managed nodes yet.")
        )
        .unwrap();
    }
    for node in ssh {
        render_node(&mut html, node, state, zh, false);
    }
    if !cluster.is_empty() {
        write!(
            html,
            r#"<details data-disclosure="unbound"><summary>{} ({})</summary>"#,
            l("未绑定 SSH 的集群成员", "Members without SSH binding"),
            cluster.len()
        )
        .unwrap();
        for node in cluster {
            render_node(&mut html, node, state, zh, true);
        }
        html.push_str("</details>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(state: Value, event: Value) -> Value {
        update(json!({"state":state,"event":event,"context":{"locale":"en","visible":true,"now":1000}})
            .to_string().as_bytes())
    }

    #[test]
    fn power_controls_require_live_managed_target() {
        let mut state = json!({"manage":true,"loaded":true,"visible":true,"power_ready":true,
          "nodes":[{"id":"worker","status":"offline"}],"primary":{"id":"p","name":"Head","access_mode":"local","status":"online"}});
        let offline = view(state.clone(), json!({"type":"shutdown","value":"worker"}));
        assert!(items(&offline["effects"]).is_empty());
        assert!(field(&offline["html"]).contains("shutdown:worker\" disabled"));
        let confirm = view(state.clone(), json!({"type":"reboot","value":"p"}));
        let mut event = confirm["effects"][0]["event"].clone();
        assert!(field(&confirm["effects"][0]["text"]).contains("interrupt"));
        event["ok"] = json!(true);
        let sent = view(state.clone(), event.clone());
        assert_eq!(
            sent["effects"][0]["path"],
            "inference/runtime/nodes/p/power"
        );
        assert_eq!(
            sent["effects"][0]["body"],
            json!({"action":"reboot","force":false})
        );
        assert!(field(&sent["html"]).contains("Restarting"));
        state["power_ready"] = json!(false);
        assert!(items(&view(state.clone(), event.clone())["effects"]).is_empty());
        state["manage"] = json!(false);
        state["power_ready"] = json!(true);
        let viewer = view(state, event);
        assert!(items(&viewer["effects"]).is_empty());
        assert!(!field(&viewer["html"]).contains("shutdown:worker"));
    }

    #[test]
    fn ignores_an_obsolete_probe_and_sends_only_the_selected_credential() {
        let mut state = json!({"manage":true,"visible":true,"probe":8,"hub":"checking","edit":null,
            "form":fields(&Value::Null)});
        state["form"]["name"] = json!("  chosen node  ");
        state["form"]["host"] = json!("fixture.local");
        state["form"]["ssh_user"] = json!("test");
        state["form"]["weight_mode"] = json!("local");
        state["form"]["ssh_password"] = json!("obsolete-placeholder");
        state["form"]["ssh_key"] = json!("synthetic-private-key");
        let stale = view(
            state,
            json!({"type":"probe_result","rev":7,"ok":true,
            "value":{"target_model_hub_available":false}}),
        );
        assert_eq!(stale["state"]["hub"], "checking");
        assert!(stale["state"]["prompt"].is_null());
        assert!(!field(&stale["html"]).contains("synthetic-private-key"));
        let current = view(
            stale["state"].clone(),
            json!({"type":"probe_result","rev":8,"ok":true,
            "value":{"target_model_hub_available":false}}),
        );
        assert_eq!(current["state"]["prompt"], true);
        let deployment = view(current["state"].clone(), json!({"type":"deploy_ready"}));
        assert_eq!(
            deployment["effects"][0]["body"],
            json!({
                "name":"chosen node","host":"fixture.local","ssh_user":"test","ssh_port":22,
                "auth_method":"key","profile":"auto","ssh_key":"synthetic-private-key",
            })
        );
        assert_eq!(deployment["effects"][0]["path"], BASE);
    }

    #[test]
    fn preserves_configured_node_name_and_encodes_target_on_remove() {
        let state = json!({"manage":true,"visible":true,"loaded":true,
            "nodes":[{"id":"node/one","name":"chosen node","hostname":"system-name","host":"fixture.local"}]});
        let confirmation = view(state, json!({"type":"remove","value":"node/one"}));
        assert!(field(&confirmation["html"]).contains("chosen node"));
        assert!(!field(&confirmation["html"]).contains("system-name"));
        let mut event = confirmation["effects"][0]["event"].clone();
        event["ok"] = json!(true);
        let deleted = view(confirmation["state"].clone(), event);
        assert_eq!(deleted["effects"][0]["path"], "managed-nodes/node%2Fone");
        assert_eq!(deleted["effects"][0]["method"], "DELETE");
    }
}
