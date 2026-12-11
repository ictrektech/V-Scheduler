use crate::{encode_path_segment, escape_markup, field, node_identity, node_telemetry};
use serde_json::{Value, json};
use std::fmt::Write;

const RESOURCE_FIELDS: &[(&str, &str)] = &[
    ("cpu_millicores", "CPU（毫核）"),
    ("memory_mib", "内存（MiB）"),
    ("gpu_slots", "GPU 槽位"),
    ("gpu_memory_mib", "GPU 内存（MiB）"),
];
const GROUPS: &[(&str, &str)] = &[
    ("capacities", "批准容量"),
    ("resident_baseline", "常驻占用"),
    ("safety_reserve", "系统保留"),
];
const TABS: &[(&str, &str)] = &[
    ("nodes", "节点"),
    ("executors", "执行器"),
    ("identities", "服务凭据"),
    ("events", "操作记录"),
];
const STATES: &[(&str, &str)] = &[
    ("configured", "已配置"),
    ("approved", "已批准"),
    ("pending", "待审批"),
    ("revoked", "已撤销"),
    ("enabled", "已启用"),
    ("disabled", "已停用"),
    ("ready", "可调度"),
    ("degraded", "降级"),
    ("unavailable", "不可用"),
    ("draining", "排空中"),
    ("observing", "仅观察"),
];
const FAILURE: &[(&str, &str)] = &[
    (
        "NODE_HAS_UNSTOPPED_EXECUTION",
        "节点仍有未确认停止的任务或许可；请先排空并核验停止。",
    ),
    (
        "EXECUTOR_HAS_UNFINISHED_WORK",
        "执行器仍有排队任务或未停止的执行，请先处理这些任务。",
    ),
    (
        "IDENTITY_HAS_UNFINISHED_WORK",
        "该应用仍有未结束的任务或许可，请处理后再撤销凭据。",
    ),
    (
        "MANAGEMENT_VERSION_CONFLICT",
        "配置已被其他操作更新，请刷新后重新编辑。",
    ),
    (
        "NODE_ID_ALREADY_EXISTS",
        "节点标识已存在，请使用新标识或先撤销旧节点。",
    ),
    ("NODE_NOT_APPROVED", "节点尚未批准或已撤销。"),
    (
        "EXECUTOR_EXCEEDS_NODE_BUDGET",
        "执行器预算超出节点批准容量。",
    ),
    (
        "BUDGET_BELOW_APPROVED_EXECUTOR",
        "新预算无法覆盖已批准的执行器，请先调整执行器。",
    ),
    (
        "EXECUTOR_IDENTITY_IS_IMMUTABLE",
        "执行器身份已批准，请为新的节点、应用或契约登记新执行器。",
    ),
    (
        "DISCOVERY_NODE_ALREADY_BOUND",
        "该来源节点已关联到另一个节点，请使用已有登记。",
    ),
    (
        "DISCOVERY_SOURCE_NOT_FRESH",
        "发现清单已过期，请刷新后重试。",
    ),
    (
        "EXECUTOR_NODE_IS_IMMUTABLE",
        "执行器不能直接改绑节点，请为新节点登记新的执行器。",
    ),
    (
        "CONFIGURED_NODE_CREDENTIAL_IS_PROTECTED",
        "配置文件管理的节点凭据受保护，请使用排空暂停调度。",
    ),
    ("INVALID_REQUEST", "请检查必填字段、整数预算和服务地址。"),
    ("FORBIDDEN", "权限不足"),
    ("ENROLLMENT_ALREADY_USED", "接入凭据已使用，不能再次撤销。"),
];
const EVENTS: &[(&str, &str)] = &[
    ("enrollment.revoked", "撤销接入凭据"),
    ("node.draining", "排空节点"),
    ("node.resumed", "恢复接收"),
    ("enrollment.created", "创建接入凭据"),
    ("worker.pending", "节点申请接入"),
    ("node.approved", "批准节点"),
    ("node.budget.updated", "更新节点预算"),
    ("node.revoked", "撤销节点"),
    ("executor.pending", "执行器申请接入"),
    ("executor.enabled", "批准执行器"),
    ("executor.disabled", "停用执行器"),
    ("identity.created", "创建服务凭据"),
    ("identity.revoked", "撤销服务凭据"),
    ("source.plan.updated", "更新节点预算规划"),
];
const LABELS: &[&str] = &[
    "节点管理",
    "管理 SSH 算力节点、VOS 集群成员和推理部署。",
    "推理部署",
    "迁移 ModelInfer 部署",
    "刷新",
    "无法读取 VOS 集群成员；当前列表可能只有本机。请检查平台集群服务，或在所属 VOS 应用中检查节点。",
    "VOS 尚未初始化集群；已安装应用发现的节点仍会单独显示。",
    "已发现节点",
    "已登记节点",
    "同一台机器的容量由一个控制器管理；撤销不会删除任务记录或业务文件。",
    "名称 / 标识",
    "接入状态",
    "批准预算",
    "操作",
    "主节点（本机）",
    "GPU 内存预算",
    "审批接入",
    "编辑预算",
    "排空节点",
    "恢复接收",
    "撤销",
    "尚无已登记节点。",
    "VOS 应用发现的节点",
    "复用所属应用的监控，无需另装 Agent。预算规划不会授予执行权限；调度控制接口待验证。",
    "已有运行中的部署",
    "未报告运行中的部署",
    "预算规划",
    "节点上报的是申请；执行位置、服务身份和资源模板须经管理员批准。",
    "添加执行器",
    "执行器 / 应用",
    "执行节点",
    "状态",
    "预约资源",
    "编辑",
    "由应用自动绑定",
    "尚无已登记执行器。",
    "服务身份按应用隔离；令牌仅在创建时显示，撤销后立即失效。",
    "创建服务凭据",
    "应用",
    "创建时间",
    "有效",
    "尚未创建服务凭据。",
    "最近 100 条",
    "对象",
    "时间",
    "尚无操作记录。",
    "确认操作",
    "节点预算",
    "执行器配置",
    "保存接入配置",
    "关闭",
    "撤销将阻止新请求。仍有未停止的执行时，系统会拒绝撤销并保留资源账本。",
    "返回",
    "确认撤销",
    "备份旧部署数据，将模型卡目录复制到 V-Scheduler 应用存储的 inference/plaza，再在 VOS 停用原 ModelInfer 应用。",
    "正在处理",
    "导入已完成，等待推理运行时就绪。",
    "源部署状态",
    "导入旧部署",
    "未找到旧 ModelInfer 部署数据。",
    "审批节点接入",
    "仅保存预算规划，不启动远端进程，也不把节点标为可调度。",
    "显示名称",
    "规划容量",
    "VOS 成员标识（可选）",
    "预算须按真实设备和模型峰值校准；统一内存按同一个资源池核算。",
    "保存规划",
    "保存预算",
    "执行器标识",
    "应用标识",
    "契约版本",
    "任务类型",
    "单次执行预算",
    "其他执行节点（联合推理）",
    "主执行节点使用上方预算。为其余每个计算节点单独设置增量预算；所有节点同时获准后才开始推理。",
    "选择节点",
    "移除该节点",
    "增加联合执行节点",
    "允许的模型服务地址（每行一个）",
    "重试方式",
    "不自动重试",
    "执行端支持幂等重试",
    "最大尝试次数",
    "在线推理使用 model.infer；异步任务仍需目标节点提供受控业务适配器。",
    "保存执行器",
    "该身份可提交和管理本应用的任务与许可；不会获得节点管理权限。",
    "允许核验许可的执行器（可选）",
    "允许移交任务的执行器（可选）",
    "创建凭据",
    "凭据仅显示这一次。请保存到权限为 0600 的私有文件，勿提交到代码仓库。",
    "已复制",
    "复制配置",
    "下载配置",
    "已保存，关闭",
    "操作未完成，请刷新后重试。",
    "复制失败，请下载配置文件。",
];
const TELEMETRY: &[(&str, &str)] = &[
    ("unavailable", "节点实际资源采样暂不可用"),
    ("cpu", "CPU 使用率"),
    ("logical", "逻辑处理器"),
    ("memory", "内存已用 / 总量"),
    ("available", "可用"),
    ("gpu", "GPU 使用率"),
    ("vram", "显存使用率"),
    ("unified", "与系统共享内存"),
    ("dedicated", "独立显存"),
    ("unknown_memory", "内存类型未知"),
    ("core_aria", "逐逻辑处理器占用"),
    ("core_description", "来自宿主机的逐逻辑处理器采样"),
    ("core_empty", "逐核心采样暂不可用"),
    ("history", "最近一分钟负载"),
    ("interval", "每 2.5 秒采样"),
    ("chart_aria", "CPU 与 GPU 使用率变化"),
    (
        "shared_note",
        "GPU 与 CPU 共用系统内存；只按一份内存计算占用。",
    ),
    ("resources", "资源采样"),
    ("baseline", "常驻基线"),
    ("heartbeat", "采集心跳"),
    ("v_os", "VOS 采样"),
    ("fresh", "新鲜"),
    ("stale", "已过期"),
    ("apps", "本机已安装应用"),
    ("executors", "已绑定执行器"),
    ("probe_ok", "探测正常"),
    ("probe_failed", "探测异常"),
];

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn choice<'a>(menu: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    menu.iter()
        .find(|(id, _)| *id == key)
        .map(|(_, label)| *label)
}
fn tr<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}
fn safe(value: &Value) -> String {
    escape_markup(field(value))
}
fn record<'a>(rows_value: &'a Value, id: &Value) -> &'a Value {
    rows(rows_value)
        .iter()
        .find(|row| row["id"] == *id)
        .unwrap_or(&Value::Null)
}
fn approved(node: &Value) -> bool {
    matches!(field(&node["state"]), "approved" | "configured")
}
fn resources(value: &Value) -> Value {
    let mut result = json!({});
    for (key, _) in RESOURCE_FIELDS {
        result[*key] = value[*key].as_i64().unwrap_or_default().into();
    }
    result
}
fn name(node: &Value, live: &Value) -> String {
    let display = node_identity::identity(node);
    let fallback = node_identity::identity(record(live, &node["id"]));
    [
        field(&display["name"]),
        field(&fallback["name"]),
        field(&node["id"]),
    ]
    .into_iter()
    .find(|name| !name.is_empty())
    .unwrap_or_default()
    .to_owned()
}
fn request(effects: &mut Vec<Value>, path: &str, body: Option<Value>, event: Value) {
    let mut effect = json!({"kind":"request","path":path,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effects.push(effect);
}
fn refresh(state: &mut Value, effects: &mut Vec<Value>) {
    if state["reading"] == true || state["busy"] == true {
        return;
    }
    state["reading"] = json!(true);
    let revision = state["read_revision"].as_u64().unwrap_or_default() + 1;
    state["read_revision"] = json!(revision);
    request(
        effects,
        "management",
        None,
        json!({"type":"management","revision":revision}),
    );
    request(
        effects,
        "inference/runtime/health",
        None,
        json!({"type":"health","revision":revision}),
    );
}
fn source_error(event: &Value) -> Value {
    if event["session_error"] == true || event["temporary"] == true {
        Value::Null
    } else {
        json!({"code":event["code"],"message":event["message"]})
    }
}
fn close(state: &mut Value) {
    let epoch = state["epoch"].as_u64().unwrap_or_default() + 1;
    state["epoch"] = json!(epoch);
    for key in ["dialog", "draft", "secret", "confirm", "copied"] {
        state[key] = Value::Null;
    }
}
fn mutate(state: &mut Value, effects: &mut Vec<Value>, path: &str, body: Value, operation: &str) {
    state["busy"] = json!(true);
    state["error"] = Value::Null;
    request(
        effects,
        path,
        Some(body),
        json!({"type":"mutated","operation":operation,"epoch":state["epoch"]}),
    );
}
fn edit_node(node: &Value, live: &Value, source: bool) -> Value {
    let settings = if source {
        &node["source_settings"]
    } else {
        node
    };
    let id = if source {
        node["discovery_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(field(&node["modelinfer_source"]["node"]["id"]))
    } else {
        field(&node["id"])
    };
    let default = name(node, live);
    let display = settings["display_name"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or(&default);
    let definition = &settings["definition"];
    json!({"id":id,"source":source,"approve":!source&&settings["state"]=="pending",
        "version":settings["version"].as_u64().unwrap_or_default(),"display_name":display,
        "capacities":resources(&definition["capacities"]),"resident_baseline":resources(&definition["resident_baseline"]),
        "safety_reserve":resources(&definition["safety_reserve"]),"vos_member_id":field(&definition["vos_member_id"])})
}
fn edit_executor(entry: &Value, managed: &Value) -> Value {
    let first = rows(&managed["nodes"])
        .iter()
        .find(|node| approved(node))
        .unwrap_or(&Value::Null);
    let mut definition = if entry.is_null() {
        json!({"id":"","node_id":field(&first["id"]),"app_id":"",
        "contract_version":"1","task_type":"model.infer","resources":resources(&Value::Null),"placements":[],
        "upstream_urls":[],"retry_mode":"none","max_attempts":1})
    } else {
        entry["definition"].clone()
    };
    if definition["placements"].is_null() {
        definition["placements"] = json!([]);
    }
    let urls = rows(&definition["upstream_urls"])
        .iter()
        .map(field)
        .collect::<Vec<_>>()
        .join("\n");
    json!({"version":entry["version"].as_u64().unwrap_or_default(),"enabled":entry["state"]!="disabled",
        "existing":!entry.is_null(),"locked":!entry.is_null()&&entry["state"]!="pending","definition":definition,"urls":urls})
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
                    TABS.iter()
                        .chain(STATES)
                        .chain(FAILURE)
                        .chain(EVENTS)
                        .chain(GROUPS)
                        .chain(RESOURCE_FIELDS)
                        .chain(TELEMETRY)
                        .map(|(_, label)| *label)
                )
                .collect::<Vec<_>>()
        );
    }
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"tab":"nodes","epoch":0,"management":{}});
    }
    let context = &input["context"];
    let labels = &input["labels"];
    let mut effects = Vec::new();
    handle(&mut state, &mut effects, event, context);
    let html = render(&state, labels, context);
    json!({"html":html,"state":state,"effects":effects})
}

fn set_draft(state: &mut Value, path: &str, value: &Value) {
    let draft = &mut state["draft"];
    if draft.is_null() {
        return;
    }
    let tokens: Vec<_> = path.split('/').collect();
    let field = match tokens.as_slice() {
        [field] => draft.get_mut(*field),
        [group, field] => draft
            .get_mut(*group)
            .and_then(|group| group.get_mut(*field)),
        ["definition", "resources", field] => draft["definition"]["resources"].get_mut(*field),
        ["placement", index, "node_id"] => index
            .parse::<usize>()
            .ok()
            .and_then(|index| draft["definition"]["placements"].get_mut(index))
            .and_then(|part| part.get_mut("node_id")),
        ["placement", index, resource] => index
            .parse::<usize>()
            .ok()
            .and_then(|index| draft["definition"]["placements"].get_mut(index))
            .and_then(|part| part["resources"].get_mut(*resource)),
        _ => None,
    };
    if let Some(field) = field {
        *field = value.clone();
    }
}

fn handle(state: &mut Value, effects: &mut Vec<Value>, event: &Value, context: &Value) {
    let operation = field(&event["type"]);
    let value = &event["value"];
    let id = encode_path_segment(field(value));
    let live = &context["nodes"];
    let busy = state["busy"] == true;
    match operation {
        "load" | "poll" | "refresh" => refresh(state, effects),
        "management" if event["revision"] == state["read_revision"] => {
            state["reading"] = json!(false);
            if event["ok"] == true {
                state["management"] = value.clone();
            } else if state["error"].is_null() {
                state["error"] = source_error(event);
            }
        }
        "health" if event["revision"] == state["read_revision"] => {
            if event["ok"] == true {
                state["ready"] = json!(value["ready"] == true);
            } else if !source_error(event).is_null() {
                state["ready"] = json!(false);
            }
        }
        "tab" => state["tab"] = value.clone(),
        "select_inference" => effects.push(json!({"kind":"notify","name":"inference"})),
        "close" => close(state),
        "edit_node" | "edit_source" if !busy => {
            let source = operation == "edit_source";
            let target = record(
                if source {
                    live
                } else {
                    &state["management"]["nodes"]
                },
                value,
            );
            if !target.is_null() {
                let draft = edit_node(target, live, source);
                close(state);
                state["dialog"] = json!("node");
                state["draft"] = draft;
            }
        }
        "edit_executor" if !busy => {
            let entry = record(&state["management"]["executors"], value);
            let draft = edit_executor(entry, &state["management"]);
            close(state);
            state["dialog"] = json!("executor");
            state["draft"] = draft;
        }
        "draft" => set_draft(state, field(&event["action"]), value),
        "add_placement" => {
            if let Some(placements) = state["draft"]["definition"]["placements"].as_array_mut() {
                if placements.len() < 31 {
                    placements.push(json!({"node_id":"","resources":resources(&Value::Null)}));
                }
            }
        }
        "remove_placement" => {
            if let (Ok(index), Some(placements)) = (
                field(value).parse::<usize>(),
                state["draft"]["definition"]["placements"].as_array_mut(),
            ) {
                if index < placements.len() {
                    placements.remove(index);
                }
            }
        }
        "save_node" if !busy && state["dialog"] == "node" => {
            let draft = &state["draft"];
            let id = encode_path_segment(field(&draft["id"]));
            let path = if draft["source"] == true {
                format!("node-sources/modelinfer/{id}")
            } else {
                let action = if draft["approve"] == true {
                    "/approve"
                } else {
                    ""
                };
                format!("nodes/{id}{action}")
            };
            let mut body = draft.clone();
            let fields = body.as_object_mut().unwrap();
            for key in ["id", "approve", "source"] {
                fields.remove(key);
            }
            mutate(state, effects, &path, body, operation);
        }
        "save_executor" if !busy && state["dialog"] == "executor" => {
            let draft = &state["draft"];
            let mut definition = draft["definition"].clone();
            definition["upstream_urls"] = json!(
                field(&draft["urls"])
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
            );
            let path = format!(
                "executors/{}",
                encode_path_segment(field(&definition["id"]))
            );
            let body = json!({"version":draft["version"],"enabled":draft["enabled"]=="true"||draft["enabled"]==true,"definition":definition});
            mutate(state, effects, &path, body, operation);
        }
        "drain" if !busy => mutate(
            state,
            effects,
            &format!("nodes/{id}/drain"),
            json!({"draining":record(live,value)["draining"]!=true}),
            operation,
        ),
        "revoke_node" | "revoke_identity" if !busy => {
            let (group, path) = if operation == "revoke_node" {
                ("nodes", "nodes")
            } else {
                ("service_identities", "service-identities")
            };
            let target = record(&state["management"][group], value);
            if !target.is_null() {
                let (key, detail) = if operation == "revoke_node" {
                    ("撤销节点", name(target, live))
                } else {
                    ("撤销服务凭据", field(&target["app_id"]).into())
                };
                state["confirm"] =
                    json!({"label":key,"detail":detail,"path":format!("{path}/{id}/revoke")});
            }
        }
        "confirm" if !busy && !state["confirm"].is_null() => {
            let path = field(&state["confirm"]["path"]).to_owned();
            mutate(state, effects, &path, json!({}), operation);
        }
        "new_identity" if !busy => {
            close(state);
            state["dialog"] = json!("identity");
            state["draft"] = json!({"app_id":"","permit_executors":[],"delegated_executors":[]});
        }
        "save_identity" if !busy && state["dialog"] == "identity" => {
            let mut body = state["draft"].clone();
            body["app_id"] = json!(field(&body["app_id"]).trim());
            mutate(state, effects, "service-identities", body, operation);
        }
        "mutated" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                if event["epoch"] == state["epoch"] {
                    match field(&event["operation"]) {
                        "save_identity" => {
                            close(state);
                            state["secret"] = value.clone();
                            state["dialog"] = json!("secret");
                        }
                        "drain" => {}
                        _ => close(state),
                    }
                }
                effects.push(json!({"kind":"notify","name":"refresh"}));
            } else {
                state["error"] = source_error(event);
            }
            state["reading"] = json!(false);
            refresh(state, effects);
        }
        "copy_secret" | "download_secret" if state["dialog"] == "secret" => {
            let body = serde_json::to_string_pretty(&state["secret"]).unwrap();
            effects.push(if operation=="copy_secret"{json!({"kind":"copy","text":body,"event":{"type":"copied","epoch":state["epoch"]}})}
                else{json!({"kind":"download","text":format!("{body}\n"),"filename":"v-scheduler-service-identity.json","mime":"application/json"})});
        }
        "copied" if event["epoch"] == state["epoch"] => {
            if event["ok"] == true {
                state["copied"] = json!(true);
            } else {
                state["error"] = json!({"label":"复制失败，请下载配置文件。"});
            }
        }
        "preview_migration" if state["migration"]["pending"] != true => {
            close(state);
            state["dialog"] = json!("migration");
            state["migration"] = json!({"pending":true});
            request(
                effects,
                "inference/migration/preview",
                None,
                json!({"type":"migration","stage":"preview","epoch":state["epoch"]}),
            );
        }
        "import_migration"
            if state["dialog"] == "migration"
                && state["migration"]["pending"] != true
                && state["migration"]["preview"]["source_present"] == true
                && state["migration"]["receipt"].is_null() =>
        {
            state["migration"]["pending"] = json!(true);
            state["migration"]["error"] = Value::Null;
            request(
                effects,
                "inference/migration/import",
                Some(json!({})),
                json!({"type":"migration","stage":"receipt","epoch":state["epoch"]}),
            );
        }
        "migration" => {
            state["migration"]["pending"] = json!(false);
            if state["dialog"] == "migration" && state["epoch"] == event["epoch"] {
                if event["ok"] == true {
                    state["migration"][field(&event["stage"])] = value.clone();
                } else {
                    state["migration"]["error"] = source_error(event);
                }
            }
            if event["stage"] == "receipt" {
                refresh(state, effects);
            }
        }
        _ => {}
    }
}

fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}
fn status(labels: &Value, value: &str) -> String {
    escape_markup(tr(labels, choice(STATES, value).unwrap_or(value)))
}
fn button(html: &mut String, title: &str, kind: &str, value: &str, class: &str, busy: bool) {
    let id = escape_markup(value);
    write!(html,r#"<button type="button" class="{class}" data-action="{kind}" data-focus="{kind}:{id}" data-value="{id}"{}>{}</button>"#,
        disabled(busy),escape_markup(title)).unwrap();
}
fn submit(html: &mut String, title: &str, locked: bool) {
    write!(
        html,
        r#"<div class="dialog-actions"><button type="submit"{}>{}</button></div>"#,
        disabled(locked),
        escape_markup(title)
    )
    .unwrap();
}
fn heading(html: &mut String, title: &str, note: &str) {
    write!(
        html,
        "<div><h2>{}</h2><p>{}</p></div>",
        escape_markup(title),
        escape_markup(note)
    )
    .unwrap();
}
fn table(html: &mut String, labels: &Value, keys: &[&str]) {
    html.push_str(r#"<div class="table-wrap"><table><thead><tr>"#);
    for key in keys {
        write!(html, "<th>{}</th>", escape_markup(tr(labels, key))).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
}
fn end_table(html: &mut String, empty: bool, message: &str) {
    html.push_str("</tbody></table>");
    if empty {
        write!(html, r#"<p class="empty">{}</p>"#, escape_markup(message)).unwrap();
    }
    html.push_str("</div>");
}
fn display_number(value: &Value) -> String {
    value.as_i64().map_or("—".into(), |n| n.to_string())
}
fn ratio(value: &Value, denominator: f64, precision: Option<usize>) -> String {
    value.as_f64().map_or("—".into(), |n| match precision {
        Some(precision) => format!("{:.*}", precision, n / denominator),
        None => (n / denominator).to_string(),
    })
}
fn error(html: &mut String, labels: &Value, error: &Value) {
    if error.is_null() {
        return;
    }
    let key = error["label"].as_str().unwrap_or_else(|| {
        choice(FAILURE, field(&error["code"])).unwrap_or("操作未完成，请刷新后重试。")
    });
    let suffix = error["code"]
        .as_str()
        .filter(|code| !code.is_empty())
        .or_else(|| {
            error["message"]
                .as_str()
                .filter(|message| !message.is_empty())
        })
        .map_or(String::new(), |data| format!(" ({})", escape_markup(data)));
    write!(
        html,
        r#"<p class="error" role="alert">{}{suffix}</p>"#,
        escape_markup(tr(labels, key))
    )
    .unwrap();
}
fn live_stamp(value: &Value) -> String {
    let timestamp = safe(value);
    format!(r#"<time datetime="{timestamp}" data-local-date>{timestamp}</time>"#)
}

fn render_nodes(html: &mut String, state: &Value, labels: &Value, context: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let live = &context["nodes"];
    let busy = state["busy"] == true;
    let nodes = rows(&state["management"]["nodes"]);
    html.push_str(r#"<div class="section-head">"#);
    heading(
        html,
        tr(labels, "已登记节点"),
        tr(
            labels,
            "同一台机器的容量由一个控制器管理；撤销不会删除任务记录或业务文件。",
        ),
    );
    html.push_str("</div>");
    table(
        html,
        labels,
        &["名称 / 标识", "接入状态", "批准预算", "操作"],
    );
    for node in nodes {
        let id = field(&node["id"]);
        let runtime = record(live, &node["id"]);
        let name = name(node, live);
        write!(html, "<tr><td><strong>{}</strong>", escape_markup(&name)).unwrap();
        if runtime["primary"] == true {
            write!(html, "<small>{}</small>", l("主节点（本机）")).unwrap();
        }
        let class = match field(&node["state"]) {
            "pending" => "queued",
            "revoked" => "failed",
            _ => "succeeded",
        };
        write!(
            html,
            r#"<small>{}</small></td><td><span class="status {class}">{}</span>"#,
            escape_markup(id),
            status(labels, field(&node["state"]))
        )
        .unwrap();
        if approved(node) {
            write!(
                html,
                "<small>{}</small>",
                status(
                    labels,
                    runtime["health_state"].as_str().unwrap_or("unavailable")
                )
            )
            .unwrap();
        }
        html.push_str("</td><td>");
        if node["definition"].is_null() {
            html.push_str("<span>—</span>");
        } else {
            let budget = &node["definition"]["capacities"];
            write!(
                html,
                "<strong>{} vCPU · {} GiB</strong><small>{} GPU · {} GiB {}</small>",
                ratio(&budget["cpu_millicores"], 1000.0, None),
                ratio(&budget["memory_mib"], 1024.0, Some(1)),
                display_number(&budget["gpu_slots"]),
                ratio(&budget["gpu_memory_mib"], 1024.0, Some(1)),
                l("GPU 内存预算")
            )
            .unwrap();
        }
        html.push_str(r#"</td><td class="management-actions">"#);
        if node["state"] == "pending" {
            button(html, tr(labels, "审批接入"), "edit_node", id, "quiet", busy);
        }
        if approved(node) {
            button(html, tr(labels, "编辑预算"), "edit_node", id, "quiet", busy);
            button(
                html,
                tr(
                    labels,
                    if runtime["draining"] == true {
                        "恢复接收"
                    } else {
                        "排空节点"
                    },
                ),
                "drain",
                id,
                "quiet",
                busy,
            );
        }
        if node["can_revoke"] == true && node["state"] != "revoked" {
            button(
                html,
                tr(labels, "撤销"),
                "revoke_node",
                id,
                "text-button",
                busy,
            );
        }
        html.push_str("</td></tr>");
    }
    end_table(html, nodes.is_empty(), tr(labels, "尚无已登记节点。"));
    let discovered: Vec<_> = rows(live)
        .iter()
        .filter(|node| !node["modelinfer_source"].is_null())
        .collect();
    if discovered.is_empty() {
        return;
    }
    write!(
        html,
        r#"<div class="discovered-nodes"><h3>{}</h3><p>{}</p>"#,
        l("VOS 应用发现的节点"),
        l("复用所属应用的监控，无需另装 Agent。预算规划不会授予执行权限；调度控制接口待验证。")
    )
    .unwrap();
    let telemetry: serde_json::Map<String, Value> = TELEMETRY
        .iter()
        .map(|(key, label)| (key.to_string(), json!(tr(labels, label))))
        .collect();
    for node in discovered {
        let identity = node_identity::identity(node);
        let address = [field(&identity["address"]), field(&identity["profile"])]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        write!(html,r#"<article class="discovered-node"><div class="discovered-node-heading"><div><strong>{}</strong><small>{}</small></div><p>{}</p>"#,
            escape_markup(&name(node,live)),escape_markup(&address),l(if node["modelinfer_source"]["node"]["busy"]==true{
                "已有运行中的部署"}else{"未报告运行中的部署"})).unwrap();
        button(
            html,
            tr(labels, "预算规划"),
            "edit_source",
            field(&node["id"]),
            "quiet",
            busy,
        );
        let stamps = &context["timestamps"];
        let sample = json!({
            "node":node,"compact":true,"demo":false,"now":context["now"],"heartbeat":stamps[field(&node["heartbeat"])],
            "hostTime":stamps[field(&node["modelinfer_source"]["node"]["host_resources"]["observed_at"])],
            "times":context["times"],"labels":telemetry,
        });
        let content = node_telemetry::render(sample.to_string().as_bytes());
        write!(
            html,
            r#"</div><div class="resource-observability">{}</div></article>"#,
            field(&content)
        )
        .unwrap();
    }
    html.push_str("</div>");
}

fn render_executors(html: &mut String, state: &Value, labels: &Value, context: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let live = &context["nodes"];
    let business = &state["management"];
    let entries = rows(&business["executors"]);
    let busy = state["busy"] == true;
    html.push_str(r#"<div class="section-head">"#);
    heading(
        html,
        tr(labels, "执行器"),
        tr(
            labels,
            "节点上报的是申请；执行位置、服务身份和资源模板须经管理员批准。",
        ),
    );
    button(
        html,
        tr(labels, "添加执行器"),
        "edit_executor",
        "",
        "",
        busy || !rows(&business["nodes"]).iter().any(approved),
    );
    html.push_str("</div>");
    table(
        html,
        labels,
        &["执行器 / 应用", "执行节点", "状态", "预约资源", "操作"],
    );
    for entry in entries {
        let definition = &entry["definition"];
        let owner = &definition["node_id"];
        let render_name = |node: &Value| escape_markup(&name(&json!({"id":node}), live));
        write!(
            html,
            "<tr><td><strong>{}</strong><small>{} · {}</small></td><td>{}",
            safe(&entry["id"]),
            safe(&definition["app_id"]),
            safe(&definition["task_type"]),
            render_name(owner)
        )
        .unwrap();
        if record(live, owner)["primary"] == true {
            write!(html, "<small>{}</small>", l("主节点（本机）")).unwrap();
        }
        for part in rows(&definition["placements"]) {
            write!(html, "<small>+ {}</small>", render_name(&part["node_id"])).unwrap();
        }
        let phase = field(&entry["state"]);
        let class = match phase {
            "pending" => "queued",
            "enabled" => "succeeded",
            _ => "cancelled",
        };
        let budget = &definition["resources"];
        write!(html,r#"</td><td><span class="status {class}">{}</span></td><td>{} vCPU · {} MiB<small>{} GPU · {} MiB</small></td><td>"#,
            status(labels,phase),ratio(&budget["cpu_millicores"],1000.0,None),display_number(&budget["memory_mib"]),
            display_number(&budget["gpu_slots"]),display_number(&budget["gpu_memory_mib"])).unwrap();
        if entry["editable"] == true {
            button(
                html,
                tr(
                    labels,
                    if phase == "pending" {
                        "审批接入"
                    } else {
                        "编辑"
                    },
                ),
                "edit_executor",
                field(&entry["id"]),
                "quiet",
                busy,
            );
        } else {
            write!(html, "<small>{}</small>", l("由应用自动绑定")).unwrap();
        }
        html.push_str("</td></tr>");
    }
    end_table(html, entries.is_empty(), tr(labels, "尚无已登记执行器。"));
}

fn render_identities(html: &mut String, state: &Value, labels: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let busy = state["busy"] == true;
    let entries = rows(&state["management"]["service_identities"]);
    html.push_str(r#"<div class="section-head">"#);
    heading(
        html,
        tr(labels, "服务凭据"),
        tr(
            labels,
            "服务身份按应用隔离；令牌仅在创建时显示，撤销后立即失效。",
        ),
    );
    button(
        html,
        tr(labels, "创建服务凭据"),
        "new_identity",
        "",
        "",
        busy,
    );
    html.push_str("</div>");
    table(html, labels, &["应用", "状态", "创建时间", "操作"]);
    for entry in entries {
        let revoked = !entry["revoked_at"].is_null();
        write!(
            html,
            "<tr><td><strong>{}</strong><small>{}</small></td><td>{}</td><td>{}</td><td>",
            safe(&entry["app_id"]),
            safe(&entry["id"]),
            l(if revoked { "已撤销" } else { "有效" }),
            live_stamp(&entry["created_at"])
        )
        .unwrap();
        if !revoked {
            button(
                html,
                tr(labels, "撤销"),
                "revoke_identity",
                field(&entry["id"]),
                "text-button",
                busy,
            );
        }
        html.push_str("</td></tr>");
    }
    end_table(html, entries.is_empty(), tr(labels, "尚未创建服务凭据。"));
}

fn render_events(html: &mut String, state: &Value, labels: &Value) {
    let entries = rows(&state["management"]["events"]);
    write!(
        html,
        r#"<div class="section-head"><h2>{}</h2><span>{}</span></div>"#,
        escape_markup(tr(labels, "操作记录")),
        escape_markup(tr(labels, "最近 100 条"))
    )
    .unwrap();
    table(html, labels, &["操作", "对象", "时间"]);
    for event in entries {
        let action = field(&event["action"]);
        write!(
            html,
            "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_markup(tr(labels, choice(EVENTS, action).unwrap_or(action))),
            safe(&event["resource"]),
            live_stamp(&event["created_at"])
        )
        .unwrap();
    }
    end_table(html, entries.is_empty(), tr(labels, "尚无操作记录。"));
}

fn input(html: &mut String, label: &str, key: &str, value: &Value, attributes: &str) {
    let value = if value.is_number() {
        value.to_string()
    } else {
        safe(value)
    };
    write!(html,r#"<label>{}<input data-action="draft" data-event="input" data-operation="{key}" data-focus="{key}" value="{value}" {attributes}></label>"#,
        escape_markup(label)).unwrap();
}
fn option(html: &mut String, value: &str, title: &str, selected: bool) {
    write!(
        html,
        r#"<option value="{}"{}>{}</option>"#,
        escape_markup(value),
        if selected { " selected" } else { "" },
        escape_markup(title)
    )
    .unwrap();
}
fn render_budget(html: &mut String, labels: &Value, path: &str, value: &Value) {
    html.push_str(r#"<div class="budget-grid">"#);
    for (field, key) in RESOURCE_FIELDS {
        input(
            html,
            tr(labels, key),
            &format!("{path}/{field}"),
            &value[*field],
            r#"type="number" step="1" min="0" required"#,
        );
    }
    html.push_str("</div>");
}
fn render_node_form(html: &mut String, state: &Value, labels: &Value) {
    let item = &state["draft"];
    let l = |key| escape_markup(tr(labels, key));
    let source = item["source"] == true;
    let approve = item["approve"] == true;
    let title = if source {
        "预算规划"
    } else if approve {
        "审批节点接入"
    } else {
        "节点预算"
    };
    write!(
        html,
        r#"<form data-submit="save_node"><h2>{}</h2><p>{}</p>"#,
        l(title),
        safe(&item["id"])
    )
    .unwrap();
    if source {
        write!(
            html,
            r#"<p class="form-note">{}</p>"#,
            l("仅保存预算规划，不启动远端进程，也不把节点标为可调度。")
        )
        .unwrap();
    }
    input(
        html,
        tr(labels, "显示名称"),
        "display_name",
        &item["display_name"],
        r#"maxlength="128" required"#,
    );
    for (path, key) in GROUPS {
        write!(
            html,
            r#"<div class="budget-group"><h3>{}</h3>"#,
            l(if source && *path == "capacities" {
                "规划容量"
            } else {
                key
            })
        )
        .unwrap();
        render_budget(html, labels, path, &item[*path]);
        html.push_str("</div>");
    }
    if !source {
        input(
            html,
            tr(labels, "VOS 成员标识（可选）"),
            "vos_member_id",
            &item["vos_member_id"],
            r#"maxlength="96""#,
        );
    }
    write!(
        html,
        r#"<p class="form-note">{}</p>"#,
        l("预算须按真实设备和模型峰值校准；统一内存按同一个资源池核算。")
    )
    .unwrap();
    submit(
        html,
        tr(
            labels,
            if source {
                "保存规划"
            } else if approve {
                "批准接入"
            } else {
                "保存预算"
            },
        ),
        state["busy"] == true,
    );
    html.push_str("</form>");
}

fn node_select(
    html: &mut String,
    title: &str,
    path: &str,
    context: &Value,
    management: &Value,
    value: &Value,
    exclude: &Value,
    placeholder: Option<&str>,
    locked: bool,
) {
    write!(html,r#"<label>{}<select data-action="draft" data-operation="{path}" data-focus="{path}" required{}>"#,
        escape_markup(title),disabled(locked)).unwrap();
    if let Some(placeholder) = placeholder {
        let selected = if field(value).is_empty() {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<option value="" disabled{selected}>{}</option>"#,
            escape_markup(placeholder)
        )
        .unwrap();
    }
    for node in rows(&management["nodes"])
        .iter()
        .filter(|node| approved(node) && node["id"] != *exclude)
    {
        option(
            html,
            field(&node["id"]),
            &name(node, &context["nodes"]),
            node["id"] == *value,
        );
    }
    html.push_str("</select></label>");
}

fn render_executor_form(html: &mut String, state: &Value, labels: &Value, context: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let entry = &state["draft"];
    let definition = &entry["definition"];
    let locked = if entry["locked"] == true {
        " readonly"
    } else {
        ""
    };
    let existing = entry["existing"] == true;
    let pattern = r#"required pattern="[A-Za-z0-9_.\-]+" maxlength="96""#;
    write!(
        html,
        r#"<form data-submit="save_executor"><h2>{}</h2><div class="budget-grid">"#,
        l("执行器配置")
    )
    .unwrap();
    input(
        html,
        tr(labels, "执行器标识"),
        "definition/id",
        &definition["id"],
        &format!("{pattern}{}", if existing { " readonly" } else { "" }),
    );
    input(
        html,
        tr(labels, "应用标识"),
        "definition/app_id",
        &definition["app_id"],
        &format!("{pattern}{locked}"),
    );
    node_select(
        html,
        tr(labels, "执行节点"),
        "definition/node_id",
        context,
        &state["management"],
        &definition["node_id"],
        &Value::Null,
        None,
        existing,
    );
    input(
        html,
        tr(labels, "契约版本"),
        "definition/contract_version",
        &definition["contract_version"],
        &format!(r#"required maxlength="96"{locked}"#),
    );
    input(
        html,
        tr(labels, "任务类型"),
        "definition/task_type",
        &definition["task_type"],
        &format!(r#"required placeholder="model.infer"{locked}"#),
    );
    write!(
        html,
        r#"<label>{}<select data-action="draft" data-operation="enabled" data-focus="enabled">"#,
        l("状态")
    )
    .unwrap();
    let enabled = entry["enabled"] == true || entry["enabled"] == "true";
    option(html, "true", tr(labels, "已启用"), enabled);
    option(html, "false", tr(labels, "已停用"), !enabled);
    write!(
        html,
        "</select></label></div><h3>{}</h3>",
        l("单次执行预算")
    )
    .unwrap();
    render_budget(
        html,
        labels,
        "definition/resources",
        &definition["resources"],
    );
    if definition["task_type"] == "model.infer" {
        write!(html,r#"<section class="placement-editor"><h3>{}</h3><p class="form-note">{}</p>"#,l("其他执行节点（联合推理）"),
            l("主执行节点使用上方预算。为其余每个计算节点单独设置增量预算；所有节点同时获准后才开始推理。")).unwrap();
        let placements = rows(&definition["placements"]);
        for (index, part) in placements.iter().enumerate() {
            html.push_str(r#"<div class="placement-entry">"#);
            node_select(
                html,
                tr(labels, "执行节点"),
                &format!("placement/{index}/node_id"),
                context,
                &state["management"],
                &part["node_id"],
                &definition["node_id"],
                Some(tr(labels, "选择节点")),
                false,
            );
            render_budget(
                html,
                labels,
                &format!("placement/{index}"),
                &part["resources"],
            );
            button(
                html,
                tr(labels, "移除该节点"),
                "remove_placement",
                &index.to_string(),
                "text-button",
                false,
            );
            html.push_str("</div>");
        }
        button(
            html,
            tr(labels, "增加联合执行节点"),
            "add_placement",
            "",
            "quiet",
            placements.len() >= 31,
        );
        html.push_str("</section>");
    }
    write!(html,r#"<label>{}<textarea aria-label="{}" data-event="input" data-action="draft" data-operation="urls" data-focus="urls" rows="3" placeholder="http://spark-01:8000/v1">{}</textarea></label><div class="budget-grid"><label>{}<select data-action="draft" data-operation="definition/retry_mode" data-focus="retry_mode">"#,
        l("允许的模型服务地址（每行一个）"),l("允许的模型服务地址（每行一个）"),safe(&entry["urls"]),l("重试方式")).unwrap();
    option(
        html,
        "none",
        tr(labels, "不自动重试"),
        definition["retry_mode"] == "none",
    );
    option(
        html,
        "idempotent",
        tr(labels, "执行端支持幂等重试"),
        definition["retry_mode"] == "idempotent",
    );
    html.push_str("</select></label>");
    input(
        html,
        tr(labels, "最大尝试次数"),
        "definition/max_attempts",
        &definition["max_attempts"],
        r#"type="number" min="1" max="10" step="1" required"#,
    );
    write!(
        html,
        r#"</div><p class="form-note">{}</p>"#,
        l("在线推理使用 model.infer；异步任务仍需目标节点提供受控业务适配器。")
    )
    .unwrap();
    submit(html, tr(labels, "保存执行器"), state["busy"] == true);
    html.push_str("</form>");
}

fn render_identity_form(html: &mut String, state: &Value, labels: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let draft = &state["draft"];
    write!(
        html,
        r#"<form data-submit="save_identity"><h2>{}</h2>"#,
        l("创建服务凭据")
    )
    .unwrap();
    input(
        html,
        tr(labels, "应用标识"),
        "app_id",
        &draft["app_id"],
        r#"required maxlength="96" pattern="[A-Za-z0-9_.\-]+""#,
    );
    write!(
        html,
        "<p>{}</p>",
        l("该身份可提交和管理本应用的任务与许可；不会获得节点管理权限。")
    )
    .unwrap();
    for (key, title) in [
        ("permit_executors", "允许核验许可的执行器（可选）"),
        ("delegated_executors", "允许移交任务的执行器（可选）"),
    ] {
        write!(html,r#"<label>{}<select data-action="draft" data-operation="{key}" data-focus="{key}" multiple>"#,l(title)).unwrap();
        for entry in rows(&state["management"]["executors"])
            .iter()
            .filter(|entry| entry["state"] == "enabled")
        {
            let id = field(&entry["id"]);
            option(
                html,
                id,
                id,
                rows(&draft[key]).iter().any(|value| value == id),
            );
        }
        html.push_str("</select></label>");
    }
    submit(html, tr(labels, "创建凭据"), state["busy"] == true);
    html.push_str("</form>");
}

fn render_migration(html: &mut String, state: &Value, labels: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let migration = &state["migration"];
    write!(html,"<h2>{}</h2><p>{}</p>",l("迁移 ModelInfer 部署"),
        l("备份旧部署数据，将模型卡目录复制到 V-Scheduler 应用存储的 inference/plaza，再在 VOS 停用原 ModelInfer 应用。")).unwrap();
    error(html, labels, &migration["error"]);
    if migration["pending"] == true {
        write!(html, r#"<p role="status">{}</p>"#, l("正在处理")).unwrap();
    }
    if !migration["receipt"].is_null() {
        write!(
            html,
            r#"<p role="status">{}</p><pre>{}</pre>"#,
            l("导入已完成，等待推理运行时就绪。"),
            escape_markup(&serde_json::to_string_pretty(&migration["receipt"]["tables"]).unwrap())
        )
        .unwrap();
    } else if migration["preview"]["source_present"] == true {
        write!(
            html,
            r#"<h3>{}</h3><pre>{}</pre><div class="dialog-actions">"#,
            l("源部署状态"),
            escape_markup(
                &serde_json::to_string_pretty(&migration["preview"]["deployments_by_state"])
                    .unwrap()
            )
        )
        .unwrap();
        button(
            html,
            tr(labels, "导入旧部署"),
            "import_migration",
            "",
            "",
            migration["pending"] == true,
        );
        html.push_str("</div>");
    } else if !migration["preview"].is_null() {
        write!(html, "<p>{}</p>", l("未找到旧 ModelInfer 部署数据。")).unwrap();
    } else if !migration["error"].is_null() {
        button(
            html,
            tr(labels, "刷新"),
            "preview_migration",
            "",
            "quiet",
            migration["pending"] == true,
        );
    }
}

fn render_dialog(html: &mut String, state: &Value, labels: &Value, context: &Value) {
    let l = |key| escape_markup(tr(labels, key));
    let confirm = &state["confirm"];
    let dialog = field(&state["dialog"]);
    let busy = state["busy"] == true;
    let title = if !confirm.is_null() {
        "确认操作"
    } else {
        match dialog {
            "migration" => "迁移 ModelInfer 部署",
            "node" => "节点预算",
            "executor" => "执行器配置",
            "identity" => "创建服务凭据",
            "secret" => "保存接入配置",
            _ => return,
        }
    };
    write!(html,r#"<div class="management-backdrop" data-action="close" data-self><section class="management-dialog" role="dialog" aria-modal="true" aria-label="{}" data-scroll="management-dialog"><button type="button" class="dialog-close quiet" data-action="close" aria-label="{}">×</button>"#,
        l(title),l("关闭")).unwrap();
    if !confirm.is_null() {
        write!(
            html,
            r#"<h2>{} {}</h2><p>{}</p><div class="dialog-actions">"#,
            l(field(&confirm["label"])),
            safe(&confirm["detail"]),
            l("撤销将阻止新请求。仍有未停止的执行时，系统会拒绝撤销并保留资源账本。")
        )
        .unwrap();
        button(html, tr(labels, "返回"), "close", "", "quiet", busy);
        button(html, tr(labels, "确认撤销"), "confirm", "", "", busy);
        html.push_str("</div>");
    } else {
        match dialog {
            "migration" => render_migration(html, state, labels),
            "node" => render_node_form(html, state, labels),
            "executor" => render_executor_form(html, state, labels, context),
            "identity" => render_identity_form(html, state, labels),
            "secret" => {
                write!(html,r#"<h2>{}</h2><p class="secret-warning">{}</p><pre data-scroll="identity-secret">{}</pre><div class="dialog-actions">"#,
                    l(title),l("凭据仅显示这一次。请保存到权限为 0600 的私有文件，勿提交到代码仓库。"),
                    escape_markup(&serde_json::to_string_pretty(&state["secret"]).unwrap())).unwrap();
                button(
                    html,
                    tr(
                        labels,
                        if state["copied"] == true {
                            "已复制"
                        } else {
                            "复制配置"
                        },
                    ),
                    "copy_secret",
                    "",
                    "quiet",
                    false,
                );
                button(
                    html,
                    tr(labels, "下载配置"),
                    "download_secret",
                    "",
                    "",
                    false,
                );
                button(
                    html,
                    tr(labels, "已保存，关闭"),
                    "close",
                    "",
                    "quiet",
                    false,
                );
                html.push_str("</div>");
            }
            _ => {}
        }
    }
    html.push_str("</section></div>");
}

fn render(state: &Value, labels: &Value, context: &Value) -> String {
    let l = |key| escape_markup(tr(labels, key));
    let mut html =
        String::from(r#"<section class="node-management"><div class="management-intro panel">"#);
    heading(
        &mut html,
        tr(labels, "节点管理"),
        tr(labels, "管理 SSH 算力节点、VOS 集群成员和推理部署。"),
    );
    html.push_str(r#"<div class="dialog-actions">"#);
    if state["ready"] == true {
        button(
            &mut html,
            tr(labels, "推理部署"),
            "select_inference",
            "",
            "quiet",
            false,
        );
    } else {
        button(
            &mut html,
            tr(labels, "迁移 ModelInfer 部署"),
            "preview_migration",
            "",
            "quiet",
            state["migration"]["pending"] == true,
        );
    }
    html.push_str("</div></div>");
    error(&mut html, labels, &state["error"]);
    write!(
        html,
        r#"<div class="management-tabs" role="tablist" aria-label="{}">"#,
        l("节点管理")
    )
    .unwrap();
    let managed = &state["management"];
    let pending = rows(&managed["nodes"])
        .iter()
        .chain(rows(&managed["executors"]))
        .filter(|row| row["state"] == "pending")
        .count();
    for (kind, title) in TABS {
        let current = state["tab"] == *kind;
        let class = if current { "current" } else { "" };
        write!(html,r#"<button role="tab" aria-selected="{current}" class="{class}" data-action="tab" data-value="{kind}" data-focus="{kind}">{}"#,l(title)).unwrap();
        if *kind == "nodes" && pending > 0 {
            write!(html, r#"<span class="pending-count">{pending}</span>"#).unwrap();
        }
        html.push_str("</button>");
    }
    button(
        &mut html,
        tr(labels, "刷新"),
        "refresh",
        "",
        "quiet",
        state["busy"] == true,
    );
    html.push_str("</div>");
    let discovery = &managed["modelinfer_discovery"];
    let cluster = &managed["cluster_discovery"]["state"];
    let unavailable = if cluster == "unavailable" && discovery["state"] != "ready" {
        "无法读取 VOS 集群成员；当前列表可能只有本机。请检查平台集群服务，或在所属 VOS 应用中检查节点。"
    } else if cluster == "not_initialized" {
        "VOS 尚未初始化集群；已安装应用发现的节点仍会单独显示。"
    } else {
        ""
    };
    if !unavailable.is_empty() {
        write!(
            html,
            r#"<div class="discovery-notice" role="status">{}</div>"#,
            l(unavailable)
        )
        .unwrap();
    }
    if discovery["state"] == "ready" {
        write!(
            html,
            r#"<div class="discovery-notice source-ready" role="status">{} · {} {}</div>"#,
            l(if state["ready"] == true {
                "推理部署"
            } else {
                "ModelInfer"
            }),
            l("已发现节点"),
            display_number(&discovery["node_count"])
        )
        .unwrap();
    }
    html.push_str(r#"<section class="section panel">"#);
    match field(&state["tab"]) {
        "executors" => render_executors(&mut html, state, labels, context),
        "identities" => render_identities(&mut html, state, labels),
        "events" => render_events(&mut html, state, labels),
        _ => render_nodes(&mut html, state, labels, context),
    }
    html.push_str("</section>");
    render_dialog(&mut html, state, labels, context);
    html.push_str("</section>");
    html
}
