use crate::{encode_path_segment, escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const PROFILES: &[&str] = &[
    "amd-cpu",
    "amd-cuda",
    "arm-cpu",
    "arm-cuda",
    "jetson-orin",
    "jetson-thor",
    "dgx-spark",
];
const ROLES: &[(&str, &str)] = &[("qa", "对话"), ("embedding", "向量"), ("rerank", "重排序")];
const PHASES: &[(&str, &str)] = &[
    ("pending", "准备中"),
    ("ready", "就绪"),
    ("failed", "失败"),
    ("removing", "撤销中"),
    ("remove_failed", "撤销失败"),
    ("queued", "排队中"),
    ("running", "运行中"),
    ("succeeded", "已完成"),
    ("PENDING", "排队中"),
    ("DOWNLOADING", "下载中"),
    ("VERIFYING", "校验中"),
    ("READY", "已完成"),
    ("FAILED", "失败"),
];
const DEPLOY: &[(&str, &str)] = &[
    ("queued", "等待部署"),
    ("checking", "检查目标节点"),
    ("waiting_image", "等待镜像准备"),
    ("scheduler_image", "正在准备后端镜像"),
    ("ollama_image", "正在准备后端镜像"),
    ("starting", "启动分节点容器"),
    ("verifying", "核验容器状态"),
];
const STEPS: &[(&str, &str)] = &[
    ("pulling", "目标节点拉取镜像"),
    ("staging", "主节点准备镜像包"),
    ("sending", "经 SSH 发送镜像包"),
    ("importing", "等待目标节点导入镜像"),
];
const METHODS: &[(&str, &str)] = &[
    ("download", "目标节点下载"),
    ("ssh", "SSH 传输"),
    ("nfs", "NFS 权重校验"),
];
const ERRORS: &[(&str, &str)] = &[
    (
        "OLLAMA_NODE_TARGET_IS_LOCAL",
        "目标是当前主节点，请选择其他节点部署。",
    ),
    (
        "OLLAMA_NODE_PROFILE_MISMATCH",
        "所选 Profile 与实际硬件不匹配，请检查 SSH 节点设置。",
    ),
    (
        "OLLAMA_NODE_IDENTITY_CHECK_FAILED",
        "无法确认目标节点身份，请检查 SSH 连接后重试。",
    ),
    (
        "OLLAMA_NODE_START_FAILED",
        "后端容器启动失败，请检查目标运行环境和硬件 Profile。",
    ),
    (
        "OLLAMA_NODE_MODE_CONFLICT",
        "请先撤销当前部署，再切换部署方式。",
    ),
    (
        "OLLAMA_NODE_MODEL_OPERATION_FAILED",
        "节点未能完成模型操作，请查看该节点的权重或运行状态后重试。",
    ),
];
const WEIGHT_DETAIL: &str = "节点权重暂时无法读取。";
const DETAILS: &[(&str, &str, &str)] = &[
    ("weights", "models?status=all", WEIGHT_DETAIL),
    ("downloads", "downloads", "节点下载任务暂时无法读取。"),
    ("transfers", "transfers", "权重传输任务暂时无法读取。"),
    ("runtime", "runtime", "节点推理运行状态暂时无法读取。"),
];
const BUSY_SWITCH: &str = "节点仍有任务，请在任务结束后应用权重方式。";
const NFS_UNAVAILABLE: &str = "主节点 NFS 暂不可用。";
const OLLAMA_UNAVAILABLE: &str = "OLLAMA_NODE_UNAVAILABLE";
const NOT_CONFIRMED: &str = "节点暂未确认模型状态，请检查运行状态后重试。";
const LABELS: &[&str] = &[
    "分节点后端",
    "刷新",
    "接入 API",
    "返回节点设置",
    "目标节点",
    "部署分节点后端",
    "在目标节点运行独立后端，使用专用端口和权重卷。已部署的同一后端可直接继续使用。",
    "此 Profile 暂不支持部署。",
    "正在应用权重方式…",
    "旧版接入 · 目标主服务",
    "由本机部署",
    "权重方式待应用。",
    "主节点 NFS（只读）",
    NFS_UNAVAILABLE,
    "权重和下载任务来自该节点已有的 Model Hub。",
    "重试部署",
    "应用权重方式",
    "撤销接入",
    "撤销部署",
    "镜像已就绪",
    "不可用",
    "准备模型权重",
    "方式",
    "目标节点直接下载",
    "主节点经 SSH 复制",
    "来源",
    "模型 ID",
    "准备权重",
    "正在读取节点后端信息…",
    "权重准备任务",
    "状态",
    "进度",
    "操作",
    "续传权重",
    "共享权重",
    "节点权重",
    "启动目标",
    "启动模型",
    "更新权重",
    "删除权重",
    "该节点尚无模型权重。",
    "运行中的模型",
    "查看模型与上游及访问 Key",
    "节点固定端口",
    "主网关暂不可达。若持续出现，请检查该角色端口的 SSH 转发。",
    "停止模型",
    "尚无分节点后端部署。",
    "撤销主节点的管理接入，保留节点上已有的 V-Scheduler。",
    "停止并移除本次部署的服务容器。",
    "同时删除此部署在节点上的权重副本",
    "取消",
    "部署已提交",
    "权重方式已应用",
    "撤销已提交",
    "权重准备已提交",
    "权重更新已提交",
    "删除该节点的模型权重",
    "权重已删除",
    "模型已启动",
    "模型已停止",
    BUSY_SWITCH,
    OLLAMA_UNAVAILABLE,
    NOT_CONFIRMED,
];

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn string<'a>(menu: &[(&str, &'a str)], key: &'a str) -> &'a str {
    menu.iter()
        .find(|(id, _)| *id == key)
        .map_or(key, |(_, value)| *value)
}
fn tr<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}
fn safe(v: &Value) -> String {
    escape_markup(field(v))
}
fn record<'a>(rows_value: &'a Value, key: &str, id: &Value) -> &'a Value {
    rows(rows_value)
        .iter()
        .find(|row| row[key] == *id)
        .unwrap_or(&Value::Null)
}
fn group(state: &Value) -> &Value {
    record(&state["groups"], "node_id", &state["chosen"])
}
fn ready(value: &Value) -> bool {
    value["state"] == "ready" && field(&value["last_error"]).is_empty()
}
fn can_deploy(value: &Value) -> bool {
    let error = field(&value["last_error"]);
    value.is_null()
        || (value["state"] == "failed" || (value["state"] == "ready" && !error.is_empty()))
            && !matches!(
                error,
                "OLLAMA_NODE_TARGET_IS_LOCAL" | "OLLAMA_NODE_PROFILE_MISMATCH"
            )
}
fn saved_nfs(state: &Value) -> bool {
    record(&state["targets"], "id", &state["chosen"])["app_model_hub_nfs"] == true
}
fn nfs_view(state: &Value) -> bool {
    saved_nfs(state) || group(state)["nfs_available"] == true
}
fn request(effects: &mut Vec<Value>, path: &str, method: &str, body: Option<Value>, event: Value) {
    let mut value = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        value["body"] = body;
    }
    effects.push(value);
}
fn base(id: &Value) -> String {
    format!("ollama-nodes/{}", encode_path_segment(field(id)))
}
fn active(job: &Value) -> bool {
    !matches!(
        phase(job),
        "succeeded" | "failed" | "READY" | "FAILED" | "CANCELLED"
    )
}
fn phase(job: &Value) -> &str {
    job["phase"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(field(&job["state"]))
}
fn clear_detail(state: &mut Value, id: Value) {
    state["chosen"] = id;
    state["source"] = json!("ollama");
    state["transport"] = json!("download");
    state["model_id"] = json!("");
    state["role"] = json!("qa");
    state["details"] = json!({});
    state["detail_errors"] = json!({});
    state["details_loaded"] = json!(false);
}
fn error(event: &Value) -> Value {
    if event["session_error"] == true {
        return Value::Null;
    }
    let code = field(&event["code"]);
    let mapped = string(ERRORS, code);
    if mapped != code {
        json!({"label":mapped})
    } else {
        json!({"text":event["message"]})
    }
}
fn fail(state: &mut Value, value: Value) {
    state["busy"] = json!(false);
    state["failure"] = value;
    state["switch"] = Value::Null;
}
fn refresh(state: &mut Value, effects: &mut Vec<Value>, explicit: bool) {
    let revision = state["revision"].as_u64().unwrap_or_default() + 1;
    state["revision"] = json!(revision);
    state["reading"] = json!(true);
    let (path, kind) = if state["loaded"] == true {
        ("ollama-nodes", "groups")
    } else {
        ("managed-nodes", "inventory")
    };
    request(
        effects,
        path,
        "GET",
        None,
        json!({"type":kind,"revision":revision,"explicit":explicit}),
    );
}
fn read_details(state: &mut Value, effects: &mut Vec<Value>, revision: &Value) {
    if !ready(group(state)) {
        state["reading"] = json!(false);
        return;
    }
    let path = base(&state["chosen"]);
    let nfs = nfs_view(state);
    let include_weights = !nfs || group(state)["nfs_available"] == true;
    let selected = state["chosen"].clone();
    state["detail_count"] = json!(if nfs {
        1 + usize::from(include_weights)
    } else {
        4
    });
    for (name, suffix, _) in DETAILS {
        if (*name == "weights" && !include_weights)
            || (nfs && matches!(*name, "transfers" | "downloads"))
        {
            state["details"][*name] = json!([]);
            state["detail_errors"][*name] = json!(false);
        } else {
            request(
                effects,
                &format!("{path}/{suffix}"),
                "GET",
                None,
                json!({"type":"details","revision":revision,"name":name,"scope":selected}),
            );
        }
    }
}
fn change(
    state: &mut Value,
    effects: &mut Vec<Value>,
    path: &str,
    method: &str,
    body: Option<Value>,
    extra: Value,
) {
    state["busy"] = json!(true);
    state["failure"] = Value::Null;
    state["notice"] = Value::Null;
    let mut event = extra;
    event["type"] = json!("changed");
    request(effects, path, method, body, event);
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
                .chain(
                    ROLES
                        .iter()
                        .chain(PHASES)
                        .chain(DEPLOY)
                        .chain(STEPS)
                        .chain(METHODS)
                        .chain(ERRORS)
                        .map(|(_, label)| *label)
                )
                .chain(DETAILS.iter().map(|(_, _, label)| *label))
                .collect::<Vec<_>>()
        );
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"details":{},"detail_errors":{},"target":input["context"]["original"]["id"],"chosen":"",
            "source":"ollama","transport":"download","role":"qa"});
    }
    let labels = &input["labels"];
    let mut effects = Vec::new();
    handle(&mut state, &mut effects, event, labels);
    let html = render(&state, labels, &input["context"]["original"]);
    json!({"state":state,"effects":effects,"html":html})
}

fn details(state: &mut Value, event: &Value) {
    let name = field(&event["name"]);
    if event["ok"] == true {
        let value = &event["value"];
        state["details"][name] = match name {
            "runtime" => value["runtimes"].clone(),
            "transfers" => value["items"].clone(),
            _ => value.clone(),
        };
    }
    state["detail_errors"][name] = json!(event["ok"] != true && event["session_error"] != true);
    let left = state["detail_count"]
        .as_u64()
        .unwrap_or_default()
        .saturating_sub(1);
    state["detail_count"] = json!(left);
    if left == 0 {
        state["details_loaded"] = json!(true);
        state["reading"] = json!(false);
    }
}
fn handle(state: &mut Value, effects: &mut Vec<Value>, event: &Value, labels: &Value) {
    let kind = field(&event["type"]);
    let value = &event["value"];
    let busy = state["busy"] == true;
    let path = base(&state["chosen"]);
    match kind {
        "load" | "refresh" => {
            state["loaded"] = json!(false);
            refresh(state, effects, true);
        }
        "poll" if !busy && state["reading"] != true => refresh(state, effects, false),
        "target" | "role" | "source" | "transport" | "model_id" | "remove_weights" => {
            state[kind] = value.clone()
        }
        "inventory" | "groups" if event["revision"] == state["revision"] => {
            if event["ok"] != true {
                state["reading"] = json!(false);
                if event["explicit"] == true {
                    state["failure"] = error(event);
                }
            } else if kind == "inventory" {
                state["targets"] = json!(
                    rows(&value["items"])
                        .iter()
                        .filter(|node| node["access_mode"] != "local"
                            && PROFILES.contains(&field(&node["profile"])))
                        .collect::<Vec<_>>()
                );
                let mut reply = event.clone();
                reply["type"] = json!("groups");
                request(effects, "ollama-nodes", "GET", None, reply);
            } else {
                state["groups"] = value["items"].clone();
                if group(state).is_null() && state["switch"].is_null() {
                    clear_detail(state, json!(""));
                }
                if field(&state["target"]).is_empty() {
                    state["target"] = state["targets"][0]["id"].clone();
                }
                state["loaded"] = json!(true);
                read_details(state, effects, &event["revision"]);
            }
        }
        "details"
            if event["revision"] == state["revision"] && event["scope"] == state["chosen"] =>
        {
            details(state, event)
        }
        "toggle" if !busy => {
            clear_detail(
                state,
                if *value == state["chosen"] {
                    json!("")
                } else {
                    value.clone()
                },
            );
            refresh(state, effects, true);
        }
        "models" | "api" | "return" => effects.push(json!({"kind":"notify","name":kind})),
        "deploy" | "retry_deploy" if !busy => {
            let id = if kind == "deploy" {
                state["target"].clone()
            } else {
                state["chosen"].clone()
            };
            let target = record(&state["targets"], "id", &id);
            let current = record(&state["groups"], "node_id", &id);
            if !field(&id).is_empty()
                && (kind == "retry_deploy" || !target.is_null())
                && can_deploy(current)
                && current["placement"] != "existing"
            {
                change(
                    state,
                    effects,
                    &format!("{}?mode=managed", base(&id)),
                    "PUT",
                    Some(json!({})),
                    json!({"notice":"部署已提交","choose":id}),
                );
            }
        }
        "open_remove" if !busy => {
            state["remove_open"] = json!(true);
            state["remove_weights"] = json!(false);
        }
        "close_remove" => state["remove_open"] = json!(false),
        "remove" if !busy && state["remove_open"] == true => {
            state["remove_open"] = json!(false);
            let remove =
                state["remove_weights"] == true && group(state)["can_delete_weights"] == true;
            change(
                state,
                effects,
                &format!("{path}?delete_weights={remove}"),
                "DELETE",
                None,
                json!({"notice":"撤销已提交"}),
            );
        }
        "apply_mode"
            if !busy
                && ready(group(state))
                && saved_nfs(state) != (group(state)["nfs_available"] == true) =>
        {
            start_switch(state, effects, &path);
        }
        "switch_preflight" | "switch_request" | "switch_wait" | "switch_delay" => {
            switch(state, effects, event)
        }
        "prepare" if !busy => {
            let model = field(&state["model_id"]).trim();
            if !model.is_empty() {
                let body =
                    json!({"source":state["source"],"model_id":model,"method":state["transport"]});
                change(
                    state,
                    effects,
                    &format!("{path}/transfers"),
                    "POST",
                    Some(body),
                    json!({"notice":"权重准备已提交"}),
                );
            }
        }
        "retry_weight" if !busy => {
            let managed = record(&state["details"]["transfers"], "id", value);
            let (endpoint, body) = if !managed.is_null() {
                (
                    format!(
                        "{path}/transfers/{}/retry",
                        encode_path_segment(field(value))
                    ),
                    json!({}),
                )
            } else {
                let model = field(&event["action"]);
                let source = model.split("://").next().unwrap_or_default();
                (
                    format!("{path}/transfers"),
                    json!({"source":source,"model_id":model,"method":"download"}),
                )
            };
            change(
                state,
                effects,
                &endpoint,
                "POST",
                Some(body),
                json!({"notice":"权重准备已提交"}),
            );
        }
        "update_weight" if !busy => {
            let model = record(&state["details"]["weights"], "model_id", value);
            let (endpoint, body) = if let Some(method) = model["weight_transport"].as_str() {
                (
                    format!("{path}/transfers"),
                    json!({"source":model["source"],"model_id":value,"method":method}),
                )
            } else {
                (
                    format!(
                        "{path}/models/update?model_id={}",
                        encode_path_segment(field(value))
                    ),
                    json!({}),
                )
            };
            change(
                state,
                effects,
                &endpoint,
                "POST",
                Some(body),
                json!({"notice":"权重更新已提交"}),
            );
        }
        "delete_weight" if !busy => effects.push(json!({"kind":"confirm",
            "text":format!("{} {}?",tr(labels,"删除该节点的模型权重"),field(value)),
            "event":{"type":"delete_confirmed","model_id":value,"scope":state["chosen"]}})),
        "delete_confirmed" if !busy && event["ok"] == true && event["scope"] == state["chosen"] => {
            change(
                state,
                effects,
                &format!(
                    "{path}/models?model_id={}",
                    encode_path_segment(field(&event["model_id"]))
                ),
                "DELETE",
                None,
                json!({"notice":"权重已删除"}),
            );
        }
        "start" | "stop" if !busy => {
            let role = field(&event["action"]);
            let model = field(value).trim_start_matches("ollama://");
            if ROLES.iter().any(|(id, _)| *id == role) && !model.is_empty() {
                let mut body = json!({"model":model});
                if kind == "start" {
                    body["keep_alive"] = json!("-1m");
                }
                change(
                    state,
                    effects,
                    &format!("{path}/runtime/{role}/{kind}"),
                    "POST",
                    Some(body),
                    json!({
                        "confirm_state":true,"notice":if kind=="start"{"模型已启动"}else{"模型已停止"}
                    }),
                );
            }
        }
        "changed" => {
            state["busy"] = json!(false);
            if event["ok"] != true {
                state["failure"] = error(event);
            } else if event["confirm_state"] == true && value["confirmed"] != true {
                state["failure"] = json!({"label":NOT_CONFIRMED});
            } else {
                if !event["choose"].is_null() {
                    clear_detail(state, event["choose"].clone());
                }
                state["notice"] = event["notice"].clone();
                refresh(state, effects, true);
            }
        }
        _ => {}
    }
}

fn start_switch(state: &mut Value, effects: &mut Vec<Value>, path: &str) {
    state["failure"] = Value::Null;
    state["notice"] = Value::Null;
    state["busy"] = json!(true);
    state["switch"] = json!({"phase":"preflight","target":state["chosen"],"wanted":saved_nfs(state),
        "previous":group(state)["placement"],"remaining":3,"detached":false});
    for kind in ["runtime", "downloads", "transfers"] {
        request(
            effects,
            &format!("{path}/{kind}"),
            "GET",
            None,
            json!({"type":"switch_preflight","kind":kind}),
        );
    }
}
fn switch_read(effects: &mut Vec<Value>, phase: &str) {
    request(
        effects,
        "ollama-nodes",
        "GET",
        None,
        json!({"type":"switch_wait","phase":phase}),
    );
}
fn switch_action(state: &mut Value, effects: &mut Vec<Value>, phase: &str, kind: &str) {
    let path = base(&state["switch"]["target"]);
    state["switch"]["phase"] = json!(phase);
    let (target, method, body) = match kind {
        "detach" => (format!("{path}?delete_weights=false"), "DELETE", None),
        mode => (format!("{path}?mode={mode}"), "PUT", Some(json!({}))),
    };
    request(
        effects,
        &target,
        method,
        body,
        json!({"type":"switch_request","phase":phase}),
    );
}
fn switch_failure(state: &mut Value, effects: &mut Vec<Value>, failure: Value) {
    let context = &state["switch"];
    if context["detached"] == true
        && context["previous"] == "existing"
        && !field(&context["phase"]).starts_with("rollback")
    {
        state["switch"]["error"] = failure;
        state["switch"]["phase"] = json!("rollback_inspect");
        switch_read(effects, "rollback_inspect");
    } else {
        let original = state["switch"]["error"].clone();
        fail(
            state,
            if field(&failure["text"]).is_empty()
                && field(&failure["label"]).is_empty()
                && !original.is_null()
            {
                original
            } else {
                failure
            },
        );
    }
}
fn wait_again(state: &mut Value, effects: &mut Vec<Value>, phase: &str) {
    let attempt = state["switch"]["attempt"].as_u64().unwrap_or_default() + 1;
    if attempt >= if phase.ends_with("detach") { 90 } else { 800 } {
        switch_failure(state, effects, json!({"label":OLLAMA_UNAVAILABLE}));
    } else {
        state["switch"]["attempt"] = json!(attempt);
        effects.push(json!({"kind":"delay","milliseconds":5000,"event":{"type":"switch_delay","phase":phase}}));
    }
}
fn switch_success(state: &mut Value, effects: &mut Vec<Value>) {
    state["busy"] = json!(false);
    state["switch"] = Value::Null;
    state["notice"] = json!("权重方式已应用");
    refresh(state, effects, true);
}
fn switch_wait(state: &mut Value, effects: &mut Vec<Value>, phase: &str, value: &Value) {
    let target = &state["switch"]["target"];
    let current = record(&value["items"], "node_id", target);
    match phase {
        "wait_detach" | "rollback_detach" if current.is_null() => {
            if phase == "wait_detach" {
                state["switch"]["detached"] = json!(true);
                switch_action(state, effects, "deploy_managed", "managed");
            } else {
                switch_action(state, effects, "rollback_deploy", "existing");
            }
        }
        "rollback_inspect" => {
            if ready(current) && current["nfs_available"] == state["switch"]["wanted"] {
                switch_success(state, effects);
            } else if current["placement"] == "existing" && current["state"] == "ready" {
                let saved = state["switch"]["error"].clone();
                fail(state, saved);
            } else if matches!(field(&current["state"]), "ready" | "failed") {
                switch_action(state, effects, "rollback_remove", "detach");
            } else if current.is_null() {
                switch_action(state, effects, "rollback_deploy", "existing");
            } else {
                let saved = state["switch"]["error"].clone();
                fail(state, saved);
            }
        }
        "wait_managed" | "rollback_ready" if ready(current) => {
            if phase == "rollback_ready" {
                let saved = state["switch"]["error"].clone();
                fail(state, saved);
                refresh(state, effects, true);
            } else if current["nfs_available"] == state["switch"]["wanted"] {
                switch_success(state, effects);
            } else {
                switch_failure(state, effects, json!({"label":NFS_UNAVAILABLE}));
            }
        }
        _ if matches!(field(&current["state"]), "failed" | "remove_failed") => {
            let reason = current["last_error"]
                .as_str()
                .filter(|value| !value.is_empty())
                .unwrap_or(OLLAMA_UNAVAILABLE);
            switch_failure(state, effects, json!({"label":string(ERRORS,reason)}));
        }
        _ => wait_again(state, effects, phase),
    }
}
fn switch(state: &mut Value, effects: &mut Vec<Value>, event: &Value) {
    let kind = field(&event["type"]);
    let phase = field(&event["phase"]);
    let stage = field(&state["switch"]["phase"]);
    if stage.is_empty()
        || (kind == "switch_preflight" && stage != "preflight")
        || (kind != "switch_preflight" && stage != phase)
    {
        return;
    }
    if event["ok"] != true {
        switch_failure(state, effects, error(event));
        return;
    }
    let value = &event["value"];
    match kind {
        "switch_preflight" => {
            let occupied = match field(&event["kind"]) {
                "runtime" => rows(&value["runtimes"])
                    .iter()
                    .any(|row| row["active_slots"].as_u64().unwrap_or_default() > 0),
                "transfers" => rows(&value["items"]).iter().any(active),
                _ => rows(value).iter().any(active),
            };
            if occupied {
                fail(state, json!({"label":BUSY_SWITCH}));
                return;
            }
            let remaining = state["switch"]["remaining"]
                .as_u64()
                .unwrap_or_default()
                .saturating_sub(1);
            state["switch"]["remaining"] = json!(remaining);
            if remaining == 0 {
                switch_action(state, effects, "remove_managed", "detach");
            }
        }
        "switch_request" => {
            let next = match phase {
                "remove_managed" => "wait_detach",
                "deploy_managed" => "wait_managed",
                "rollback_remove" => "rollback_detach",
                "rollback_deploy" => "rollback_ready",
                _ => return,
            };
            state["switch"]["phase"] = json!(next);
            state["switch"]["attempt"] = json!(0);
            switch_read(effects, next);
        }
        "switch_wait" => switch_wait(state, effects, phase, value),
        "switch_delay" => switch_read(effects, phase),
        _ => {}
    }
}

fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}
fn button(html: &mut String, title: &str, action: &str, value: &str, operation: &str, busy: bool) {
    let value = escape_markup(value);
    write!(html,r#"<button class="quiet" type="button" data-action="{action}" data-operation="{}" data-value="{value}" data-focus="{action}:{value}"{}>{}</button>"#,
        escape_markup(operation),disabled(busy),escape_markup(title)).unwrap();
}
fn choice(html: &mut String, id: &str, title: &str, current: &Value) {
    write!(
        html,
        r#"<option value="{}"{}>{}</option>"#,
        escape_markup(id),
        if current == id { " selected" } else { "" },
        escape_markup(title)
    )
    .unwrap();
}
fn text_line(html: &mut String, text: &str, class: &str) {
    write!(
        html,
        r#"<p class="{class}" role="status">{}</p>"#,
        escape_markup(text)
    )
    .unwrap();
}
fn phase_label<'a>(labels: &'a Value, job: &'a Value) -> &'a str {
    tr(labels, string(PHASES, phase(job)))
}
fn deploying<'a>(labels: &'a Value, group: &'a Value) -> &'a str {
    let phase = field(&group["deployment_progress"]["phase"]);
    tr(
        labels,
        if phase.is_empty() {
            "等待部署"
        } else {
            DEPLOY
                .iter()
                .find(|(id, _)| *id == phase)
                .map_or("等待部署", |(_, label)| *label)
        },
    )
}
fn group_state<'a>(labels: &'a Value, group: &'a Value) -> &'a str {
    if group["state"] == "pending" {
        deploying(labels, group)
    } else if group["state"] == "ready" && !field(&group["last_error"]).is_empty() {
        tr(labels, "不可用")
    } else {
        phase_label(labels, group)
    }
}
fn mib(bytes: &Value) -> String {
    bytes.as_f64().map_or("—".into(), |bytes| {
        format!("{:.0} MiB", (bytes / 1048576.0).round())
    })
}
fn progress(job: &Value) -> Option<f64> {
    if let Some(total) = job["bytes_total"].as_f64().filter(|total| *total > 0.0) {
        Some(
            (job["bytes_received"].as_f64().unwrap_or_default() / total * 100.0)
                .round()
                .min(100.0),
        )
    } else {
        job["progress"]
            .as_f64()
            .map(|fraction| (fraction * 100.0).round())
    }
}
fn render_progress(html: &mut String, labels: &Value, group: &Value) {
    let deployment = &group["deployment_progress"];
    if group["state"] != "pending" {
        return;
    }
    let title = escape_markup(deploying(labels, group));
    write!(
        html,
        r#"<div class="remote-node-progress" role="status"><strong>{title}</strong>"#
    )
    .unwrap();
    if deployment["images_total"]
        .as_u64()
        .is_some_and(|count| count > 0)
    {
        write!(
            html,
            "<span>{} {} / {}</span>",
            escape_markup(tr(labels, "镜像已就绪")),
            deployment["images_ready"],
            deployment["images_total"]
        )
        .unwrap();
    }
    if let Some(step) = deployment["image_step"]
        .as_str()
        .filter(|step| !step.is_empty())
    {
        write!(
            html,
            "<span>{}</span>",
            escape_markup(tr(labels, string(STEPS, step)))
        )
        .unwrap();
    }
    if !deployment["bytes_processed"].is_null() {
        let total = if deployment["bytes_total"].as_u64().unwrap_or_default() > 0 {
            format!(" / {}", mib(&deployment["bytes_total"]))
        } else {
            String::new()
        };
        write!(
            html,
            "<span>{}{total}</span>",
            mib(&deployment["bytes_processed"])
        )
        .unwrap();
    }
    if !deployment.is_null() && !matches!(field(&deployment["phase"]), "queued" | "waiting_image") {
        let max = deployment["bytes_total"]
            .as_u64()
            .filter(|max| *max > 0)
            .unwrap_or(1);
        let measured = if max > 1 {
            deployment["bytes_processed"].as_u64()
        } else {
            None
        };
        let value = measured.map_or(String::new(), |bytes| format!(r#" value="{bytes}""#));
        write!(
            html,
            r#"<progress aria-label="{title}" max="{max}"{value}></progress>"#
        )
        .unwrap();
    }
    html.push_str("</div>");
}
fn prepare_form(html: &mut String, state: &Value, labels: &Value, existing: bool) {
    let l = |key| escape_markup(tr(labels, key));
    write!(html,r#"<h3>{}</h3><form class="controls" data-submit="prepare"><label>{}<select data-action="transport" data-focus="transport">"#,
        l("准备模型权重"),l("方式")).unwrap();
    choice(
        html,
        "download",
        tr(labels, "目标节点直接下载"),
        &state["transport"],
    );
    if !existing {
        choice(
            html,
            "ssh",
            tr(labels, "主节点经 SSH 复制"),
            &state["transport"],
        );
    }
    write!(
        html,
        r#"</select></label><label>{}<select data-action="source" data-focus="source">"#,
        l("来源")
    )
    .unwrap();
    for (id, title) in [
        ("ollama", "Ollama"),
        ("hf", "Hugging Face"),
        ("ms", "ModelScope"),
    ] {
        choice(html, id, title, &state["source"]);
    }
    let id = field(&state["model_id"]);
    let placeholder = if state["source"] == "ollama" {
        "name:tag"
    } else {
        "org/repo"
    };
    write!(html,r#"</select></label><label>{}<input required data-action="model_id" data-event="input" data-focus="model_id" value="{}" placeholder="{placeholder}"></label><button type="submit"{}>{}</button></form>"#,
        l("模型 ID"),escape_markup(id),disabled(state["busy"]==true||id.trim().is_empty()),l("准备权重")).unwrap();
}
fn download_key(model: &str) -> std::borrow::Cow<'_, str> {
    if model.starts_with("ollama://")
        && model
            .rsplit('/')
            .next()
            .is_some_and(|leaf| !leaf.contains(':'))
    {
        format!("{model}:latest").into()
    } else {
        model.into()
    }
}
fn table(html: &mut String, labels: &Value, headers: &[&str]) {
    html.push_str(r#"<table class="data"><thead><tr>"#);
    for title in headers {
        write!(html, "<th>{}</th>", escape_markup(tr(labels, title))).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
}
fn render_jobs(html: &mut String, state: &Value, labels: &Value) {
    let local = rows(&state["details"]["transfers"]);
    let managed = local
        .iter()
        .filter(|job| job["method"] == "download")
        .map(|job| download_key(field(&job["model_id"])))
        .collect::<std::collections::BTreeSet<_>>();
    let jobs = local
        .iter()
        .chain(
            rows(&state["details"]["downloads"])
                .iter()
                .filter(|job| !managed.contains(&download_key(field(&job["model_id"])))),
        )
        .collect::<Vec<_>>();
    if jobs.is_empty() {
        return;
    }
    let id = safe(&state["chosen"]);
    let opened = if jobs.iter().any(|job| active(job)) {
        " open"
    } else {
        ""
    };
    write!(html,r#"<details class="remote-node-section" data-disclosure="jobs:{id}"{opened}><summary>{} <small>{}</small></summary>"#,
        escape_markup(tr(labels,"权重准备任务")),jobs.len()).unwrap();
    table(html, labels, &["模型 ID", "状态", "进度", "操作"]);
    for job in jobs {
        let phase_title = escape_markup(phase_label(labels, job));
        write!(
            html,
            "<tr><td>{}</td><td>{phase_title}",
            safe(&job["model_id"])
        )
        .unwrap();
        let method = field(&job["method"]);
        if !method.is_empty() || !field(&job["phase"]).is_empty() {
            let text = string(
                METHODS,
                if method.is_empty() {
                    "download"
                } else {
                    method
                },
            );
            write!(html, "<small>{}</small>", escape_markup(tr(labels, text))).unwrap();
        }
        if let Some(error) = job["error"]
            .as_str()
            .filter(|text| !text.is_empty())
            .or(job["error_msg"].as_str().filter(|text| !text.is_empty()))
        {
            write!(html, "<small>{}</small>", escape_markup(tr(labels, error))).unwrap();
        }
        html.push_str("</td><td>");
        let percent = progress(job);
        if active(job) {
            let progress = percent.map_or(String::new(), |value| format!(r#" value="{value}""#));
            write!(
                html,
                r#"<progress aria-label="{phase_title}" max="100"{progress}></progress> "#
            )
            .unwrap();
        }
        html.push_str(&percent.map_or("—".into(), |n| format!("{n}%")));
        if !job["bytes_received"].is_null() {
            let total = if job["bytes_total"].as_u64().unwrap_or_default() > 0 {
                format!(" / {}", mib(&job["bytes_total"]))
            } else {
                String::new()
            };
            write!(
                html,
                "<small>{}{total}</small>",
                mib(&job["bytes_received"])
            )
            .unwrap();
        }
        html.push_str("</td><td>");
        if matches!(phase(job), "failed" | "FAILED") {
            button(
                html,
                tr(labels, "续传权重"),
                "retry_weight",
                field(&job["id"]),
                field(&job["model_id"]),
                state["busy"] == true,
            );
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></details>");
}
fn render_weights(html: &mut String, state: &Value, labels: &Value, group: &Value, nfs: bool) {
    let l = |key| escape_markup(tr(labels, key));
    let models = rows(&state["details"]["weights"])
        .iter()
        .filter(|model| !nfs || model["shared_read_only"] == true)
        .collect::<Vec<_>>();
    write!(html,r#"<details class="remote-node-section" data-disclosure="weights:{}"><summary>{} <small>{}</small></summary><label>{}<select data-action="role" data-focus="role">"#,
        safe(&state["chosen"]),l(if nfs{"共享权重"}else{"节点权重"}),models.len(),l("启动目标")).unwrap();
    for role in rows(&group["roles"]) {
        let id = field(&role["role"]);
        choice(html, id, tr(labels, string(ROLES, id)), &state["role"]);
    }
    html.push_str("</select></label>");
    if models.is_empty() {
        if state["detail_errors"]["weights"] != true {
            write!(
                html,
                r#"<p class="empty">{}</p>"#,
                l("该节点尚无模型权重。")
            )
            .unwrap();
        }
    } else {
        table(html, labels, &["模型 ID", "状态", "操作"]);
        for model in models {
            let id = field(&model["model_id"]);
            let shared = model["shared_read_only"] == true;
            let ready = model["status"] == "ready";
            let busy = state["busy"] == true;
            let status = field(&model["status"]).to_uppercase();
            write!(
                html,
                r#"<tr><td>{}</td><td>{}</td><td class="row-actions">"#,
                escape_markup(id),
                escape_markup(tr(
                    labels,
                    if shared {
                        "主节点 NFS（只读）"
                    } else {
                        string(PHASES, &status)
                    }
                ))
            )
            .unwrap();
            if model["source"] == "ollama" {
                button(
                    html,
                    tr(labels, "启动模型"),
                    "start",
                    id,
                    field(&state["role"]),
                    busy || !ready,
                );
            }
            if !shared {
                button(
                    html,
                    tr(labels, "更新权重"),
                    "update_weight",
                    id,
                    "",
                    busy || !ready,
                );
                button(
                    html,
                    tr(labels, "删除权重"),
                    "delete_weight",
                    id,
                    "",
                    busy || model["status"] == "pulling",
                );
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("</details>");
}
fn render_running(html: &mut String, state: &Value, labels: &Value, group: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let runtimes = &state["details"]["runtime"];
    let count = rows(runtimes)
        .iter()
        .map(|row| rows(&row["running_models"]).len())
        .sum::<usize>();
    write!(html,r#"<details class="remote-node-section" data-disclosure="runtime:{}"><summary>{} <small>{count}</small></summary><div class="toolbar">"#,
        safe(&state["chosen"]),l("运行中的模型")).unwrap();
    button(
        html,
        tr(labels, "查看模型与上游及访问 Key"),
        "models",
        "",
        "",
        false,
    );
    html.push_str("</div>");
    for item in rows(&group["roles"]) {
        let role = field(&item["role"]);
        let runtime = record(runtimes, "id", &item["role"]);
        write!(
            html,
            r#"<article class="runtime"><strong>Ollama · {}</strong>"#,
            l(string(ROLES, role))
        )
        .unwrap();
        if item["port"].as_u64().unwrap_or_default() > 0 {
            write!(
                html,
                "<small>{} {}</small>",
                l("节点固定端口"),
                item["port"]
            )
            .unwrap();
        }
        write!(html, "<code>{}</code>", safe(&item["endpoint"])).unwrap();
        if runtime["gateway_reachable"] == false {
            text_line(
                html,
                tr(
                    labels,
                    "主网关暂不可达。若持续出现，请检查该角色端口的 SSH 转发。",
                ),
                "notes",
            );
        }
        if let Some(error) = runtime["error"].as_str().filter(|error| !error.is_empty()) {
            write!(html, "<p>{}</p>", escape_markup(error)).unwrap();
        }
        html.push_str("<ul>");
        for model in rows(&runtime["running_models"]) {
            let name = model["model"]
                .as_str()
                .filter(|value| !value.is_empty())
                .unwrap_or(field(&model["name"]));
            write!(
                html,
                "<li><code>{}/{}</code>",
                safe(&item["model_prefix"]),
                escape_markup(name)
            )
            .unwrap();
            button(
                html,
                tr(labels, "停止模型"),
                "stop",
                name,
                role,
                state["busy"] == true,
            );
            html.push_str("</li>");
        }
        html.push_str("</ul></article>");
    }
    html.push_str("</details>");
}

fn render_group(html: &mut String, state: &Value, labels: &Value, group: &Value) {
    let busy = state["busy"] == true;
    let id = safe(&state["chosen"]);
    let nfs = nfs_view(state);
    let ready = ready(group);
    let switch = ready && saved_nfs(state) != (group["nfs_available"] == true);
    let existing = group["placement"] == "existing";
    write!(html,r#"<div id="node-backend-{id}" class="remote-node-details"><div class="toolbar remote-node-heading">"#).unwrap();
    let mode = if switch {
        "权重方式待应用。"
    } else if group["nfs_available"] == true {
        "主节点 NFS（只读）"
    } else if ready && saved_nfs(state) {
        NFS_UNAVAILABLE
    } else if ready && existing {
        "权重和下载任务来自该节点已有的 Model Hub。"
    } else {
        ""
    };
    if !mode.is_empty() {
        text_line(html, tr(labels, mode), "notes");
    }
    if !existing && can_deploy(group) {
        button(html, tr(labels, "重试部署"), "retry_deploy", "", "", busy);
    }
    if switch {
        button(html, tr(labels, "应用权重方式"), "apply_mode", "", "", busy);
    }
    button(
        html,
        tr(
            labels,
            if existing {
                "撤销接入"
            } else {
                "撤销部署"
            },
        ),
        "open_remove",
        "",
        "",
        busy || matches!(field(&group["state"]), "pending" | "removing"),
    );
    html.push_str("</div>");
    render_progress(html, labels, group);
    if let Some(error) = group["last_error"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        text_line(html, tr(labels, string(ERRORS, error)), "notes");
    }
    if ready {
        if !nfs {
            prepare_form(html, state, labels, existing);
        }
        if state["details_loaded"] != true && state["failure"].is_null() {
            text_line(html, tr(labels, "正在读取节点后端信息…"), "notes");
        }
        for (key, _, title) in DETAILS {
            if state["detail_errors"][*key] == true {
                text_line(html, tr(labels, title), "notes");
            }
        }
        if !nfs {
            render_jobs(html, state, labels);
        }
        if state["details_loaded"] == true {
            if !nfs || group["nfs_available"] == true {
                render_weights(html, state, labels, group, nfs);
            }
            render_running(html, state, labels, group);
        }
    }
    html.push_str("</div>");
}
fn render(state: &Value, labels: &Value, original: &Value) -> String {
    let l = |key| escape_markup(tr(labels, key));
    let busy = state["busy"] == true;
    let mut html = format!(
        r#"<section class="panel ollama-nodes"><div class="toolbar"><h2>{}</h2>"#,
        l("分节点后端")
    );
    button(&mut html, tr(labels, "刷新"), "refresh", "", "", false);
    button(&mut html, tr(labels, "接入 API"), "api", "", "", false);
    if ready(record(&state["groups"], "node_id", &original["id"])) {
        button(
            &mut html,
            tr(labels, "返回节点设置"),
            "return",
            "",
            "",
            false,
        );
    }
    let target = &state["target"];
    let selected = record(&state["targets"], "id", target);
    let current = record(&state["groups"], "node_id", target);
    let unavailable = state["loaded"] == true
        && !field(&original["id"]).is_empty()
        && original["id"] == *target
        && selected.is_null();
    write!(html,r#"</div><form class="controls" data-submit="deploy"><label>{}<select required data-action="target" data-focus="target">"#,l("目标节点")).unwrap();
    if unavailable {
        write!(
            html,
            r#"<option value="{}" disabled selected>{}</option>"#,
            safe(target),
            safe(&original["name"])
        )
        .unwrap();
    }
    for item in rows(&state["targets"]) {
        choice(
            &mut html,
            field(&item["id"]),
            &format!("{} · {}", field(&item["name"]), field(&item["profile"])),
            target,
        );
    }
    write!(
        html,
        r#"</select></label><button type="submit"{}>{}</button></form><p class="notes">{}</p>"#,
        disabled(
            selected.is_null()
                || busy
                || !can_deploy(current)
                || current["placement"] == "existing"
        ),
        l("部署分节点后端"),
        l("在目标节点运行独立后端，使用专用端口和权重卷。已部署的同一后端可直接继续使用。")
    )
    .unwrap();
    if unavailable {
        text_line(&mut html, tr(labels, "此 Profile 暂不支持部署。"), "notes");
    }
    if let Some(message) = state["notice"].as_str() {
        text_line(&mut html, tr(labels, message), "");
    }
    if !state["switch"].is_null() && state["switch"]["phase"] != "preflight" {
        text_line(&mut html, tr(labels, "正在应用权重方式…"), "");
    }
    let error = &state["failure"];
    let message = error["label"]
        .as_str()
        .or_else(|| error["text"].as_str())
        .unwrap_or_default();
    if !message.is_empty() {
        write!(
            html,
            r#"<p class="failure" role="alert">{}</p>"#,
            l(message)
        )
        .unwrap();
    }
    let groups = rows(&state["groups"]);
    let selected_group = group(state);
    if groups.is_empty() {
        if state["loaded"] == true {
            write!(
                html,
                r#"<p class="empty">{}</p>"#,
                l("尚无分节点后端部署。")
            )
            .unwrap();
        }
    } else {
        write!(
            html,
            r#"<div class="remote-node-list"><nav class="remote-node-tabs" aria-label="{}">"#,
            l("分节点后端")
        )
        .unwrap();
        for item in groups {
            let id = safe(&item["node_id"]);
            write!(html,r#"<button class="remote-node-toggle" type="button" aria-expanded="{}" aria-controls="node-backend-{id}" data-action="toggle" data-value="{id}" data-focus="node:{id}"{}><span class="remote-node-name"><strong>{}</strong><small>{}</small></span><span class="remote-node-status"><span>{}</span>"#,
                item["node_id"]==state["chosen"],disabled(busy),safe(&item["name"]),safe(&item["profile"]),
                escape_markup(group_state(labels,item))).unwrap();
            if let Some(mode) = item["placement"].as_str() {
                write!(
                    html,
                    "<small>{}</small>",
                    l(if mode == "existing" {
                        "旧版接入 · 目标主服务"
                    } else {
                        "由本机部署"
                    })
                )
                .unwrap();
            }
            html.push_str(
                r#"</span><span class="remote-node-chevron" aria-hidden="true">›</span></button>"#,
            );
        }
        html.push_str("</nav>");
        if !selected_group.is_null() {
            render_group(&mut html, state, labels, selected_group);
        }
        html.push_str("</div>");
    }
    if state["remove_open"] == true {
        write!(html,r#"<dialog data-modal data-cancel="close_remove" aria-labelledby="remote-remove-title"><h3 id="remote-remove-title">{}</h3><p>{}</p>"#,
            l("撤销部署"),l(if selected_group["placement"]=="existing"{"撤销主节点的管理接入，保留节点上已有的 V-Scheduler。"}
                else{"停止并移除本次部署的服务容器。"})).unwrap();
        if selected_group["can_delete_weights"] == true {
            let checked = if state["remove_weights"] == true {
                " checked"
            } else {
                ""
            };
            write!(html,r#"<label><input type="checkbox" data-action="remove_weights" data-focus="remove_weights"{checked}> {}</label>"#,
                l("同时删除此部署在节点上的权重副本")).unwrap();
        }
        html.push_str(r#"<div class="toolbar">"#);
        button(&mut html, tr(labels, "取消"), "close_remove", "", "", false);
        button(&mut html, tr(labels, "撤销部署"), "remove", "", "", busy);
        html.push_str("</div></dialog>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recover_existing_backend_without_deleting_weights() {
        let mut state = json!({"switch":{"phase":"wait_managed","target":"node/one","previous":"existing",
            "detached":true,"wanted":true},"busy":true});
        let mut effects = Vec::new();
        let failure = json!({"items":[{"node_id":"node/one","placement":"managed","state":"failed",
            "last_error":"OLLAMA_NODE_START_FAILED"}]});
        switch(
            &mut state,
            &mut effects,
            &json!({"type":"switch_wait","phase":"wait_managed","value":failure,"ok":true}),
        );
        assert_eq!(effects[0]["event"]["phase"], "rollback_inspect");
        effects.clear();
        switch(
            &mut state,
            &mut effects,
            &json!({"type":"switch_wait","phase":"rollback_inspect","value":failure,"ok":true}),
        );
        assert_eq!(
            effects[0]["path"],
            "ollama-nodes/node%2Fone?delete_weights=false"
        );
        effects.clear();
        switch(
            &mut state,
            &mut effects,
            &json!({"type":"switch_request","phase":"rollback_remove","ok":true}),
        );
        switch(
            &mut state,
            &mut effects,
            &json!({"type":"switch_wait","phase":"rollback_detach","value":{"items":[]},"ok":true}),
        );
        assert_eq!(effects[1]["path"], "ollama-nodes/node%2Fone?mode=existing");
        assert_eq!(state["busy"], true);
    }
}
