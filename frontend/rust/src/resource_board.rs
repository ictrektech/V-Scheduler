use crate::{
    encode_path_segment, escape_markup, field, icons::icon, node_identity, node_telemetry,
    task_experience,
};
use serde_json::{Value, json};
use std::fmt::Write;

#[path = "resource_board_summary.rs"]
mod summary;

const ACTIVE: &[&str] = &["assigned", "running", "cancelling", "recovering"];
pub(super) const WAITING: &[&str] = &["queued", "retry_wait"];
pub(super) const STOPPED: &[&str] = &["failed", "succeeded", "cancelled"];
pub(super) const CANCELLABLE: &[&str] =
    &["queued", "retry_wait", "assigned", "running", "recovering"];
pub(super) const STATUS: &[(&str, &str)] = &[
    ("queued", "排队中"),
    ("assigned", "已预约"),
    ("running", "运行中"),
    ("cancelling", "取消中"),
    ("recovering", "核验中"),
    ("cancelled", "已取消"),
    ("succeeded", "已完成"),
    ("failed", "失败"),
    ("retry_wait", "等待重试"),
];
const HEALTH: &[(&str, &str)] = &[
    ("ready", "可调度"),
    ("degraded", "降级"),
    ("unavailable", "不可用"),
    ("draining", "排空中"),
    ("observing", "仅观察"),
    ("revoked", "已撤销"),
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
pub(super) const LABELS: &[&str] = &[
    "连接 VOS",
    "使用当前 VOS 管理员身份连接，首次使用自动准备 PGV 数据库。",
    "重试连接",
    "演示模式",
    "样例数据；操作只影响当前演示，不会执行计算或修改真实任务。",
    "连接真实调度器",
    "排队任务",
    "执行与核验",
    "纳管节点",
    "未释放预约",
    "任务排布",
    "按目标节点查看执行与等待顺序；确认停止后才释放资源。",
    "队列顺序：优先级与等待老化，同级先到先执行",
    "等待",
    "正在执行",
    "当前空闲",
    "等待队列",
    "没有等待任务",
    "最近结束",
    "尚无已配置节点。",
    "执行资源",
    "管理节点",
    "每 2.5 秒刷新",
    "名称",
    "状态",
    "CPU 预算",
    "内存预算",
    "GPU 槽位",
    "恢复接收",
    "排空节点",
    "已有运行中的部署",
    "未报告运行中的部署",
    "主节点（本机）",
    "未命名设备",
    "待分配",
    "应用自行执行的任务请到「状态与统计」查看上报进度。",
    "任务管理",
    "状态与统计",
    "节点与资源",
    "任务统计",
    "按应用统计",
    "按执行节点统计",
    "任务队列",
    "筛选任务状态",
    "全部状态",
    "筛选应用",
    "全部应用",
    "筛选节点",
    "全部节点",
    "搜索业务任务、任务 ID、应用或执行器",
    "刷新",
    "任务 / 应用",
    "执行节点",
    "进度",
    "创建时间",
    "操作",
    "此状态下没有任务。",
    "当前筛选任务数",
    "已加载任务",
    "筛选作用于已加载任务",
    "清除筛选",
    "加载更早任务",
    "预约台账",
    "在线许可",
    "确认该执行已停止",
    "尚无资源预约。",
    "取消",
    "重试",
    "删除",
    "任务详情",
    "确认停止后可删除",
    "正在让出资源，确认停止后重排",
    "高优先级",
    "交互",
    "后台",
    "可停止后重排",
    "禁止抢占",
    "管理员强制尝试",
    "删除任务记录？",
    "任务将从列表移除。输出文件不会被删除，审计记录会保留。",
    "仅在核验执行端确实停止后提交。",
    "停止证据",
    "保留任务",
    "确认删除",
    "提交停止确认",
    "概览",
    "状态时间线",
    "执行历史",
    "请求与结果",
    "关闭",
    "每 2.5 秒更新详情",
    "详情暂不可用；保留上次数据。",
    "为什么还在等待",
    "等待调度条件满足；可检查节点状态和未释放预约。",
    "等待时间不等于预计开始时间。",
    "业务任务 ID",
    "任务 ID",
    "应用",
    "执行器",
    "提交至今",
    "首次排队等待",
    "执行代次",
    "阶段",
    "状态说明",
    "任务执行失败",
    "可重试；新执行会保留在同一任务的执行历史中。",
    "此任务当前不可重试；请查看执行历史中的结果和停止状态。",
    "按最新事件在前展示已保存的状态与进度快照。",
    "状态版本",
    "正在加载任务详情",
    "尚无状态事件。",
    "较早记录加载失败，请重试。",
    "加载更早事件",
    "分配时间",
    "停止时间",
    "尚未确认停止",
    "任务执行占用",
    "没有执行记录。",
];

pub(super) fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub(super) fn l(labels: &Value, key: &str) -> String {
    escape_markup(labels[key].as_str().unwrap_or(key))
}
fn name_for<'a>(pairs: &[(&str, &'a str)], key: &'a str) -> &'a str {
    pairs
        .iter()
        .find(|(id, _)| *id == key)
        .map_or(key, |(_, name)| *name)
}
pub(super) fn w_reason(code: &str) -> (&str, &str) {
    task_experience::WAIT_REASONS
        .iter()
        .find(|(id, _, _)| *id == code)
        .map_or(
            (code, "等待调度条件满足；可检查节点状态和未释放预约。"),
            |(_, title, detail)| (*title, *detail),
        )
}
fn health(node: &Value, demo: bool) -> &str {
    node["health_state"]
        .as_str()
        .filter(|label| !label.is_empty())
        .unwrap_or(if node["managed"] == false {
            "observing"
        } else if node["draining"] == true {
            "draining"
        } else if demo {
            "ready"
        } else {
            "unavailable"
        })
}
fn record<'a>(list: &'a Value, key: &str, id: &Value) -> &'a Value {
    rows(list)
        .iter()
        .find(|item| item[key] == *id)
        .unwrap_or(&Value::Null)
}
pub(super) fn name(context: &Value, labels: &Value, id: &str) -> String {
    let node = record(&context["nodes"], "id", &json!(id));
    let identity = node_identity::identity(node);
    let user_name = field(&identity["name"]);
    if node["primary"] == true {
        [escape_markup(user_name), l(labels, "主节点（本机）")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    } else if !user_name.is_empty() {
        escape_markup(user_name)
    } else if context["demo"] == true {
        escape_markup(id)
    } else {
        l(labels, "未命名设备")
    }
}
pub(super) fn plain(value: &Value) -> String {
    escape_markup(field(value))
}
fn short(id: &str) -> String {
    escape_markup(&id.chars().take(8).collect::<String>())
}
pub(super) fn task_name(task: &Value) -> String {
    task["app_task_id"]
        .as_str()
        .filter(|name| !name.is_empty())
        .map_or_else(|| short(field(&task["task_id"])), escape_markup)
}
pub(super) fn date(value: &Value) -> String {
    let value = plain(value);
    if value.is_empty() {
        "—".into()
    } else {
        format!(r#"<time datetime="{value}" data-local-date>{value}</time>"#)
    }
}
pub(super) fn status(labels: &Value, value: &Value, dot: bool) -> String {
    let key = field(value);
    let dot = if dot { "<i></i>" } else { "" };
    format!(
        r#"<span class="status {}">{dot}{}</span>"#,
        escape_markup(key),
        l(labels, name_for(STATUS, key))
    )
}
fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}
pub(super) fn button(
    html: &mut String,
    title: &str,
    action: &str,
    id: &str,
    css: &str,
    icon_name: &str,
    busy: bool,
) {
    let image = if icon_name.is_empty() {
        String::new()
    } else {
        icon(icon_name)
    };
    write!(html,r#"<button type="button" class="{css}" data-action="{action}" data-value="{}" data-focus="{action}:{}"{}>{image}{title}</button>"#,
        escape_markup(id),escape_markup(id),disabled(busy)).unwrap();
}
fn notify(effects: &mut Vec<Value>, kind: &str, value: Value) {
    effects.push(json!({"kind":"notify","name":kind,"value":value}));
}
fn request(
    effects: &mut Vec<Value>,
    path: &str,
    method: &str,
    body: Option<Value>,
    headers: Option<Value>,
    event: Value,
) {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    if let Some(headers) = headers {
        effect["headers"] = headers;
    }
    effects.push(effect);
}
fn filters() -> Value {
    json!({"status":"all","app":"","node":"","query":""})
}
fn project(context: &Value, filters: &Value) -> Value {
    let times = &context["timestamps"];
    let tasks = rows(&context["tasks"])
        .iter()
        .map(|task| json!({"task":task,"created_ms":times[field(&task["created_at"])]}))
        .collect::<Vec<_>>();
    let mut input = filters.clone();
    input["now"] = context["now"].clone();
    input["tasks"] = json!(tasks);
    // Only the placement view may show a predicted lane before assignment.
    if context["region"] != "queue" {
        input["nodes"] = context["nodes"].clone();
    }
    task_experience::tasks(&input)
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
                    STATUS
                        .iter()
                        .chain(HEALTH)
                        .chain(TELEMETRY)
                        .map(|(_, label)| *label)
                )
                .chain(
                    task_experience::WAIT_REASONS
                        .iter()
                        .flat_map(|(_, title, detail)| [*title, *detail])
                )
                .collect::<Vec<_>>()
        );
    }
    let context = &input["context"];
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"filters":filters(),"history":{},"expanded":{},"pending":{}});
    }
    if context["demo"] != state["demo"] {
        state["demo"] = context["demo"].clone();
        state["filters"] = filters();
    }
    let part = field(&context["region"]);
    let mut effects = Vec::new();
    if part == "pool" {
        state["pending"] = context["pending"].clone();
        sample_history(&mut state, context);
    }
    handle(&mut state, &mut effects, event, context);
    let labels = &input["labels"];
    let html = if part == "pool" {
        render_pool(&state, labels, context)
    } else {
        render_queue(&state, labels, context)
    };
    json!({"html":html,"state":state,"effects":effects})
}

fn handle(state: &mut Value, effects: &mut Vec<Value>, event: &Value, context: &Value) {
    let kind = field(&event["type"]);
    let id = &event["value"];
    let mode = field(&context["region"]);
    let demo = context["demo"] == true;
    match kind {
        "connect" | "logout" | "nodes" | "refresh" | "more" => notify(effects, kind, Value::Null),
        "filter" => {
            let key = field(&event["action"]);
            if state["filters"].get(key).is_some() {
                state["filters"][key] = id.clone();
            }
        }
        "task-tab" if matches!(field(id), "queue" | "activity" | "pool") => {
            state["tab"] = id.clone()
        }
        "reset" => state["filters"] = filters(),
        "cancel" | "retry" | "delete" if mode == "pool" => {
            notify(effects, "task_action", json!({"type":kind,"value":id}))
        }
        "detail" | "cancel" | "retry" | "delete" => {
            let task = record(&context["tasks"], "task_id", id);
            if task.is_null() {
                return;
            }
            match kind {
                "detail" => notify(effects, "detail", task.clone()),
                "cancel" | "retry" if demo => notify(effects, kind, task.clone()),
                "cancel" | "retry" if state["pending"][field(id)] != true => {
                    let key = field(id);
                    state["pending"][key] = json!(true);
                    let path = format!("tasks/{}/{}", encode_path_segment(key), kind);
                    let headers = (kind == "retry")
                        .then(|| json!({"Idempotency-Key":context["request_key"]}));
                    request(
                        effects,
                        &path,
                        "POST",
                        Some(json!({})),
                        headers,
                        json!({"type":"mutated","kind":kind,"id":id}),
                    );
                }
                "delete" if STOPPED.contains(&field(&task["status"])) && mode == "queue" => {
                    state["confirm"] = json!({"kind":"task","id":id});
                }
                _ => {}
            }
        }
        "drain" => {
            let node = record(&context["nodes"], "id", id);
            if !node.is_null() {
                if demo {
                    notify(effects, "drain", node.clone());
                } else {
                    request(
                        effects,
                        &format!("nodes/{}/drain", encode_path_segment(field(id))),
                        "POST",
                        Some(json!({"draining":node["draining"]!=true})),
                        None,
                        json!({"type":"mutated","kind":"drain"}),
                    );
                }
            }
        }
        "toggle_cores" => {
            state["expanded"][field(id)] = json!(state["expanded"][field(id)] != true)
        }
        "permit" => {
            if rows(&context["reservations"]).iter().any(|item| {
                item["attempt_id"] == *id
                    && item["state"] == "suspect"
                    && field(&item["task_id"]).starts_with("permit:")
            }) {
                state["confirm"] = json!({"kind":"permit","id":id,"evidence":""});
            }
        }
        "context" if mode == "queue" => {
            let selection = &context["delete_task"];
            if !selection.is_null() {
                state["confirm"] = json!({"kind":"task","id":selection});
            }
        }
        "evidence" => state["confirm"]["evidence"] = id.clone(),
        "close_confirm" if state["confirm_busy"] != true => {
            state["confirm"] = Value::Null;
            notify(effects, "close_confirm", Value::Null);
        }
        "commit_confirm" if state["confirm_busy"] != true => {
            let confirm = &state["confirm"];
            let id = confirm["id"].clone();
            let path = encode_path_segment(field(&id));
            if confirm["kind"] == "task" {
                if demo {
                    notify(effects, "remove_task", id.clone());
                    state["confirm"] = Value::Null;
                } else {
                    state["confirm_busy"] = json!(true);
                    request(
                        effects,
                        &format!("tasks/{path}"),
                        "DELETE",
                        None,
                        None,
                        json!({"type":"mutated","kind":"delete","id":id}),
                    );
                }
            } else if confirm["kind"] == "permit" && !field(&confirm["evidence"]).trim().is_empty()
            {
                let body = json!({"stopped":true,"evidence":confirm["evidence"]});
                state["confirm_busy"] = json!(true);
                request(
                    effects,
                    &format!("permits/{path}/confirm-stopped"),
                    "POST",
                    Some(body),
                    None,
                    json!({"type":"mutated","kind":"permit"}),
                );
            }
        }
        "mutated" => {
            let operation = field(&event["kind"]);
            if matches!(operation, "cancel" | "retry") {
                state["pending"][field(&event["id"])] = json!(false);
            }
            state["confirm_busy"] = json!(false);
            if event["ok"] == true {
                match operation {
                    "cancel" | "retry" => notify(effects, "task_updated", id.clone()),
                    "delete" => {
                        state["confirm"] = Value::Null;
                        notify(effects, "remove_task", event["id"].clone());
                    }
                    "permit" => state["confirm"] = Value::Null,
                    _ => {}
                }
                notify(effects, "refresh", Value::Null);
            } else {
                notify(effects, "error", event.clone());
            }
        }
        _ => {}
    }
}

fn sample(state: &Value, context: &Value, node: &Value, labels: &Value) -> Value {
    let times = &context["timestamps"];
    let id = field(&node["id"]);
    json!({"node":node,"demo":context["demo"],"now":context["now"],
        "heartbeat":times[field(&node["heartbeat"])],
        "hostTime":times[field(&node["modelinfer_source"]["node"]["host_resources"]["observed_at"])],
        "expanded":state["expanded"][id],"history":state["history"][id]["items"],
        "labels":labels,"times":context["times"]})
}
fn sample_history(state: &mut Value, context: &Value) {
    state["history"]
        .as_object_mut()
        .unwrap()
        .retain(|id, _| !record(&context["nodes"], "id", &json!(id)).is_null());
    for node in rows(&context["nodes"]) {
        let id = field(&node["id"]);
        let revision = json!([
            node["report"]["observed_at"],
            node["vos_metrics"]["observed_at"],
            node["modelinfer_source"]["node"]["host_resources"]["observed_at"],
            node["heartbeat"]
        ]);
        if state["history"][id]["revision"] == revision {
            continue;
        }
        let mut input = sample(state, context, node, &Value::Null);
        input["operation"] = json!("sample");
        let point = node_telemetry::render(input.to_string().as_bytes());
        state["history"][id]["revision"] = revision;
        if point["available"] == true {
            if !state["history"][id]["items"].is_array() {
                state["history"][id]["items"] = json!([]);
            }
            let items = state["history"][id]["items"].as_array_mut().unwrap();
            if items.len() >= 24 {
                items.remove(0);
            }
            items.push(point);
        }
    }
}

fn percentage(task: &Value) -> Option<f64> {
    task["progress"]["percent"]
        .as_f64()
        .map(|value| value * 100.0)
}
fn progress_meter(html: &mut String, task: &Value, mini: bool) {
    if let Some(value) = percentage(task) {
        let class = if mini { "meter mini" } else { "meter" };
        write!(
            html,
            r#"<div class="{class}"><div style="width:{value}%"></div></div>"#
        )
        .unwrap();
    }
}
fn stage(html: &mut String, task: &Value) {
    let parts = [
        field(&task["progress"]["stage"]),
        field(&task["progress"]["message"]),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    if !parts.is_empty() {
        write!(
            html,
            r#"<small class="task-stage">{}</small>"#,
            escape_markup(&parts)
        )
        .unwrap();
    }
}
fn task_actions(html: &mut String, state: &Value, labels: &Value, task: &Value, card: bool) {
    let id = field(&task["task_id"]);
    let phase = field(&task["status"]);
    let busy = state["pending"][id] == true;
    if CANCELLABLE.contains(&phase) {
        button(
            html,
            &l(labels, "取消"),
            "cancel",
            id,
            "text-button",
            if card { "close" } else { "" },
            busy,
        );
    }
    if task["can_retry"] == true {
        button(
            html,
            &l(labels, "重试"),
            "retry",
            id,
            "text-button",
            if card { "refresh" } else { "" },
            busy,
        );
    }
    if card {
        let blocked = !STOPPED.contains(&phase);
        write!(html,r#"<button type="button" class="text-button subdued" data-action="delete" data-value="{}" title="{}"{}>{}{}</button>"#,
            escape_markup(id),l(labels,if blocked{"确认停止后可删除"}else{"删除"}),disabled(blocked||busy),
            icon("trash"),l(labels,"删除")).unwrap();
        write!(html,r#"<button type="button" class="text-button" data-action="detail" data-value="{}">{}{}</button>"#,
            escape_markup(id),l(labels,"任务详情"),icon("arrow")).unwrap();
    } else {
        if STOPPED.contains(&phase) {
            button(
                html,
                &l(labels, "删除"),
                "delete",
                id,
                "text-button subdued",
                "",
                busy,
            );
        }
        write!(html,r#"<button type="button" class="icon-button" aria-label="{}" data-action="detail" data-value="{}">{}</button>"#,
            l(labels,"任务详情"),escape_markup(id),icon("arrow")).unwrap();
    }
}
fn card(html: &mut String, state: &Value, labels: &Value, task: &Value, position: Option<usize>) {
    let phase = field(&task["status"]);
    let id = field(&task["task_id"]);
    write!(
        html,
        r#"<div class="schedule-card {}"><div class="card-heading">"#,
        escape_markup(phase)
    )
    .unwrap();
    if let Some(position) = position {
        write!(html, r#"<span class="queue-position">{position}</span>"#).unwrap();
    }
    button(html, &task_name(task), "detail", id, "task-link", "", false);
    write!(
        html,
        "{}</div><small>{}</small>",
        status(labels, &task["status"], false),
        plain(&task["app_id"])
    )
    .unwrap();
    if !task["preemption"].is_null() && task["preemption"] != false && phase == "cancelling" {
        write!(
            html,
            r#"<small class="task-stage">{}</small>"#,
            l(labels, "正在让出资源，确认停止后重排")
        )
        .unwrap();
    }
    let policy = &task["scheduling"];
    if !policy.is_null() {
        let priority = match field(&policy["priority"]) {
            "high" => "高优先级",
            "interactive" => "交互",
            _ => "后台",
        };
        let preemptible = if policy["preemptible"] == true {
            "可停止后重排"
        } else {
            "禁止抢占"
        };
        write!(
            html,
            r#"<small class="task-stage">{} · {}"#,
            l(labels, priority),
            l(labels, preemptible)
        )
        .unwrap();
        if policy["force_admission"] == true {
            write!(html, " · {}", l(labels, "管理员强制尝试")).unwrap();
        }
        html.push_str("</small>");
    }
    if WAITING.contains(&phase) {
        if let Some(reason) = rows(&task["wait_reasons"]).first().and_then(Value::as_str) {
            write!(
                html,
                r#"<small class="task-stage">{}</small>"#,
                l(labels, w_reason(reason).0)
            )
            .unwrap();
        }
    }
    stage(html, task);
    if phase == "running" {
        if let Some(progress) = percentage(task) {
            html.push_str(r#"<div class="card-progress">"#);
            progress_meter(html, task, false);
            write!(html, "<span>{:.0}%</span></div>", progress.round()).unwrap();
        }
    }
    html.push_str(r#"<div class="card-actions">"#);
    task_actions(html, state, labels, task, true);
    html.push_str("</div></div>");
}
fn node_lanes<'a>(context: &'a Value, board: &Value) -> Vec<(&'a str, bool)> {
    let mut nodes = rows(&context["nodes"])
        .iter()
        .filter(|node| node["managed"] != false)
        .map(|node| (field(&node["id"]), node["draining"] == true))
        .collect::<Vec<_>>();
    if board["nodes"]
        .as_object()
        .is_some_and(|nodes| nodes.values().any(|node| node == "unassigned"))
    {
        nodes.push(("unassigned", false));
    }
    nodes
}
fn lanes(html: &mut String, state: &Value, labels: &Value, context: &Value, board: &Value) {
    let lanes = node_lanes(context, board);
    let tasks = rows(&context["tasks"]);
    write!(html,r#"<section class="section panel schedule-panel"><div class="section-head"><div><h2>{}</h2><p>{}</p></div><span>{}</span></div><div class="schedule-lanes">"#,
        l(labels,"任务排布"),l(labels,"按目标节点查看执行与等待顺序；确认停止后才释放资源。"),l(labels,"队列顺序：优先级与等待老化，同级先到先执行")).unwrap();
    for (id, draining) in &lanes {
        let id = *id;
        let lane = &board["lanes"][id];
        let title = if id == "unassigned" {
            l(labels, "待分配")
        } else if record(&context["nodes"], "id", &json!(id)).is_null() {
            escape_markup(id)
        } else {
            name(context, labels, id)
        };
        write!(html,r#"<article class="schedule-lane"><header>{}<strong>{title}</strong><span>{} {}</span>"#,icon("server"),
            rows(&lane["waiting"]).len(),l(labels,"等待")).unwrap();
        if *draining {
            write!(
                html,
                r#"<span class="status">{}</span>"#,
                l(labels, "排空中")
            )
            .unwrap();
        }
        html.push_str("</header>");
        for (part, class, title, empty) in [
            ("current", "lane-current", "正在执行", "当前空闲"),
            ("waiting", "lane-queue", "等待队列", "没有等待任务"),
            ("recent", "lane-recent", "最近结束", ""),
        ] {
            let indexes = rows(&lane[part]);
            if indexes.is_empty() && empty.is_empty() {
                continue;
            }
            write!(
                html,
                r#"<div class="{class}"><label>{}</label>"#,
                l(labels, title)
            )
            .unwrap();
            for (position, index) in indexes.iter().enumerate() {
                if let Some(task) = index.as_u64().and_then(|index| tasks.get(index as usize)) {
                    card(
                        html,
                        state,
                        labels,
                        task,
                        (part == "waiting").then_some(position + 1),
                    );
                }
            }
            if indexes.is_empty() {
                write!(html, r#"<p class="lane-empty">{}</p>"#, l(labels, empty)).unwrap();
            }
            html.push_str("</div>");
        }
        html.push_str("</article>");
    }
    html.push_str("</div>");
    if lanes.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(labels, "尚无已配置节点。")
        )
        .unwrap();
    }
    html.push_str("</section>");
}
fn hardware(html: &mut String, state: &Value, labels: &Value, context: &Value) {
    let nodes = rows(&context["nodes"]);
    let telemetry_labels: serde_json::Map<String, Value> = TELEMETRY
        .iter()
        .map(|(key, label)| {
            (
                key.to_string(),
                json!(labels[label].as_str().unwrap_or(label)),
            )
        })
        .collect();
    write!(
        html,
        r#"<section class="section panel"><div class="section-head"><h2>{}</h2>"#,
        l(labels, "执行资源")
    )
    .unwrap();
    button(
        html,
        &l(labels, "管理节点"),
        "nodes",
        "",
        "quiet",
        "",
        false,
    );
    write!(
        html,
        r#"<span>{}</span></div><div class="node-list">"#,
        l(labels, "每 2.5 秒刷新")
    )
    .unwrap();
    for node in nodes {
        let id = field(&node["id"]);
        let identity = node_identity::identity(node);
        let health = health(node, context["demo"] == true);
        let class = match health {
            "ready" => "online",
            "degraded" => "degraded",
            _ => "",
        };
        write!(
            html,
            r#"<article><div><label>{}</label><h3>{}{}</h3>"#,
            l(labels, "名称"),
            icon("server"),
            name(context, labels, id)
        )
        .unwrap();
        let address = [field(&identity["address"]), field(&identity["profile"])]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if !address.is_empty() {
            write!(html, "<small>{}</small>", escape_markup(&address)).unwrap();
        }
        write!(html,r#"</div><div><label>{}</label><span class="node-state"><i class="{class}"></i>{}</span></div>"#,
            l(labels,"状态"),l(labels,name_for(HEALTH,health))).unwrap();
        if node["managed"] != false {
            let cap = &node["capacities"];
            let count = cap["gpu_slots"].as_u64().unwrap_or_default();
            let reserved = rows(&context["reservations"])
                .iter()
                .filter(|item| item["node_id"] == id)
                .filter_map(|item| item["resources"]["gpu_slots"].as_u64())
                .sum::<u64>();
            let usage = if count > 0 {
                (reserved as f64 / count as f64 * 100.0).min(100.0)
            } else {
                0.0
            };
            let cpu = cap["cpu_millicores"].as_f64().unwrap_or_default() / 1000.0;
            let memory = (cap["memory_mib"].as_f64().unwrap_or_default() / 1024.0).round();
            write!(html,r#"<div><label>{}</label><strong>{cpu} vCPU</strong></div><div><label>{}</label><strong>{memory:.0} GiB</strong></div><div class="node-meter"><label>{}</label><strong>{reserved} / {count}</strong><div class="meter"><div style="width:{usage}%"></div></div></div>"#,
                l(labels,"CPU 预算"),l(labels,"内存预算"),l(labels,"GPU 槽位")).unwrap();
            if node["management_enabled"] != false {
                button(
                    html,
                    &l(
                        labels,
                        if node["draining"] == true {
                            "恢复接收"
                        } else {
                            "排空节点"
                        },
                    ),
                    "drain",
                    id,
                    "quiet",
                    "",
                    false,
                );
            }
        } else if !node["modelinfer_source"].is_null() {
            write!(
                html,
                r#"<div class="source-observation-note"><span>{}</span></div>"#,
                l(
                    labels,
                    if node["modelinfer_source"]["node"]["busy"] == true {
                        "已有运行中的部署"
                    } else {
                        "未报告运行中的部署"
                    }
                )
            )
            .unwrap();
        }
        let sample = sample(state, context, node, &json!(telemetry_labels));
        let telemetry = node_telemetry::render(sample.to_string().as_bytes());
        let marker = format!(
            r#"data-core-toggle data-action="toggle_cores" data-value="{}" data-focus="telemetry:{}""#,
            escape_markup(id),
            escape_markup(id)
        );
        write!(
            html,
            r#"<div class="resource-observability">{}</div></article>"#,
            field(&telemetry).replace("data-core-toggle", &marker)
        )
        .unwrap();
    }
    if nodes.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(labels, "尚无已配置节点。")
        )
        .unwrap();
    }
    html.push_str("</div></section>");
}
fn render_pool(state: &Value, labels: &Value, context: &Value) -> String {
    let demo = context["demo"] == true;
    let connected = context["connected"] == true;
    let mut html = String::new();
    if !connected && !demo && context["setup_error"] != true {
        write!(
            html,
            r#"<section class="login"><div class="login-mark">{}</div><h2>{}</h2><p>{}</p>"#,
            icon("shield"),
            l(labels, "连接 VOS"),
            l(
                labels,
                "使用当前 VOS 管理员身份连接，首次使用自动准备 PGV 数据库。"
            )
        )
        .unwrap();
        button(
            &mut html,
            &l(labels, "重试连接"),
            "connect",
            "",
            "",
            "",
            context["busy"] == true,
        );
        html.push_str("</section>");
    }
    if demo {
        write!(
            html,
            r#"<div class="demo-banner"><div><strong>{}</strong><span>{}</span></div>"#,
            l(labels, "演示模式"),
            l(
                labels,
                "样例数据；操作只影响当前演示，不会执行计算或修改真实任务。"
            )
        )
        .unwrap();
        button(
            &mut html,
            &l(labels, "连接真实调度器"),
            "logout",
            "",
            "quiet",
            "",
            false,
        );
        html.push_str("</div>");
    }
    if !connected && !demo {
        return html;
    }
    let tasks = rows(&context["tasks"]);
    let count = |phases: &[&str]| {
        tasks
            .iter()
            .filter(|task| phases.contains(&field(&task["status"])))
            .count()
    };
    let managed = rows(&context["nodes"])
        .iter()
        .filter(|node| node["managed"] != false)
        .count();
    html.push_str(r#"<section class="summary">"#);
    for (title, count, icon_name) in [
        ("排队任务", count(WAITING), "queue"),
        ("执行与核验", count(ACTIVE), "play"),
        ("纳管节点", managed, "server"),
        ("未释放预约", rows(&context["reservations"]).len(), "clock"),
    ] {
        write!(
            html,
            "<div><span>{}</span><div><strong>{count}</strong>{}</div><i></i></div>",
            l(labels, title),
            icon(icon_name)
        )
        .unwrap();
    }
    html.push_str("</section>");
    let fallback = filters();
    let filters = context
        .get("filters")
        .filter(|filters| filters.is_object())
        .unwrap_or(&fallback);
    lanes(
        &mut html,
        state,
        labels,
        context,
        &project(context, filters),
    );
    hardware(&mut html, state, labels, context);
    html
}

fn option(html: &mut String, id: &str, text: &str, current: &Value) {
    let selected = if current == id { " selected" } else { "" };
    write!(
        html,
        r#"<option value="{}"{selected}>{text}</option>"#,
        escape_markup(id)
    )
    .unwrap();
}
fn filter_field(
    html: &mut String,
    labels: &Value,
    key: &str,
    title: &str,
    default: (&str, &str),
    current: &Value,
) {
    write!(html,r#"<select data-action="filter" data-operation="{key}" data-focus="{key}" aria-label="{}">"#,l(labels,title)).unwrap();
    option(html, default.0, &l(labels, default.1), current);
}
fn render_queue(state: &Value, labels: &Value, context: &Value) -> String {
    if context["connected"] != true && context["demo"] != true {
        return String::new();
    }
    let mut html = String::new();
    summary::navigation(&mut html, state, labels, context["demo"] == true);
    if matches!(field(&state["tab"]), "activity" | "pool") {
        confirm_dialog(&mut html, state, labels);
        return html;
    }
    let filters = &state["filters"];
    let tasks = rows(&context["tasks"]);
    let board = project(context, filters);
    summary::summary(&mut html, context, labels, filters, &board);
    let query = plain(&filters["query"]);
    let title = l(labels, "搜索业务任务、任务 ID、应用或执行器");
    let busy = context["busy"] == true;
    write!(html,r#"<section class="section panel"><div class="section-head"><h2>{}</h2></div><div class="table-toolbar">"#,
        l(labels,"任务队列")).unwrap();
    filter_field(
        &mut html,
        labels,
        "status",
        "筛选任务状态",
        ("all", "全部状态"),
        &filters["status"],
    );
    for (id, title) in STATUS {
        option(&mut html, id, &l(labels, title), &filters["status"]);
    }
    html.push_str("</select>");
    filter_field(
        &mut html,
        labels,
        "app",
        "筛选应用",
        ("", "全部应用"),
        &filters["app"],
    );
    let apps = tasks
        .iter()
        .map(|task| field(&task["app_id"]))
        .collect::<std::collections::BTreeSet<_>>();
    for app in apps {
        option(&mut html, app, &escape_markup(app), &filters["app"]);
    }
    html.push_str("</select>");
    filter_field(
        &mut html,
        labels,
        "node",
        "筛选节点",
        ("", "全部节点"),
        &filters["node"],
    );
    let mut ids = node_lanes(context, &board)
        .into_iter()
        .map(|(id, _)| id)
        .collect::<std::collections::BTreeSet<_>>();
    ids.extend(
        tasks
            .iter()
            .filter_map(|t| t["node_id"].as_str())
            .filter(|s| !s.is_empty()),
    );
    for id in ids {
        let title = if id == "unassigned" {
            l(labels, "待分配")
        } else if record(&context["nodes"], "id", &json!(id)).is_null() {
            escape_markup(id)
        } else {
            name(context, labels, id)
        };
        option(&mut html, id, &title, &filters["node"]);
    }
    write!(html,r#"</select><label class="search">{}<input data-action="filter" data-event="input" data-operation="query" data-focus="search" value="{query}" placeholder="{title}" aria-label="{title}"></label>"#,
        icon("search")).unwrap();
    button(
        &mut html,
        &l(labels, "刷新"),
        "refresh",
        "",
        "quiet refresh",
        "refresh",
        busy,
    );
    html.push_str(r#"</div><div class="table-wrap"><table><thead><tr>"#);
    for title in [
        "任务 / 应用",
        "状态",
        "执行节点",
        "进度",
        "创建时间",
        "操作",
    ] {
        write!(html, "<th>{}</th>", l(labels, title)).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    let shown = rows(&board["shown"]);
    for index in shown {
        let Some(task) = index.as_u64().and_then(|index| tasks.get(index as usize)) else {
            continue;
        };
        let task_id = field(&task["task_id"]);
        let selected = if context["selected"] == task_id {
            "selected"
        } else {
            ""
        };
        let phase = field(&task["status"]);
        write!(html, r#"<tr class="{selected}"><td>"#).unwrap();
        button(
            &mut html,
            &task_name(task),
            "detail",
            task_id,
            "task-link",
            "",
            false,
        );
        write!(
            html,
            "<small>{} · {}</small>",
            plain(&task["app_id"]),
            plain(&task["executor_id"])
        )
        .unwrap();
        stage(&mut html, task);
        write!(html, "</td><td>{}", status(labels, &task["status"], true)).unwrap();
        if WAITING.contains(&phase) {
            let reason = rows(&task["wait_reasons"])
                .first()
                .and_then(Value::as_str)
                .unwrap_or("WAIT_RESOURCE_OR_NODE");
            write!(html, "<small>{}</small>", l(labels, w_reason(reason).0)).unwrap();
        }
        let node = board["nodes"][task_id].as_str().unwrap_or("unassigned");
        let target = if node == "unassigned" {
            l(labels, "待分配")
        } else if record(&context["nodes"], "id", &json!(node)).is_null() {
            escape_markup(node)
        } else {
            name(context, labels, node)
        };
        let percent =
            percentage(task).map_or("—".into(), |value| format!("{:.0}%", value.round()));
        write!(html, "</td><td>{target}</td><td><span>{percent}</span>").unwrap();
        progress_meter(&mut html, task, true);
        write!(
            html,
            r#"</td><td class="date">{}</td><td class="actions">"#,
            date(&task["created_at"])
        )
        .unwrap();
        task_actions(&mut html, state, labels, task, false);
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table>");
    if shown.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(labels, "此状态下没有任务。")
        )
        .unwrap();
    }
    if tasks.is_empty() && context["demo"] != true {
        write!(
            html,
            r#"<button type="button" data-action="task-tab" data-value="activity">{}</button>"#,
            l(labels, "应用自行执行的任务请到「状态与统计」查看上报进度。")
        )
        .unwrap();
    }
    let more = !field(&context["cursor"]).is_empty();
    write!(
        html,
        r#"</div><div class="table-footer task-list-footer"><span>{}: {} · {} {}"#,
        l(labels, "当前筛选任务数"),
        shown.len(),
        l(labels, "已加载任务"),
        tasks.len()
    )
    .unwrap();
    if more {
        write!(html, " · {}", l(labels, "筛选作用于已加载任务")).unwrap();
    }
    html.push_str("</span>");
    if *filters != self::filters() {
        button(
            &mut html,
            &l(labels, "清除筛选"),
            "reset",
            "",
            "text-button",
            "",
            false,
        );
    }
    if more {
        button(
            &mut html,
            &l(labels, "加载更早任务"),
            "more",
            "",
            "quiet",
            "",
            busy,
        );
    }
    html.push_str("</div></section>");
    reservations(&mut html, labels, context);
    confirm_dialog(&mut html, state, labels);
    html
}
fn reservations(html: &mut String, labels: &Value, context: &Value) {
    write!(html,r#"<section class="section panel"><div class="section-head"><h2>{}</h2></div><div class="reservation-list">"#,l(labels,"预约台账")).unwrap();
    let entries = rows(&context["reservations"]);
    for item in entries {
        let task = field(&item["task_id"]);
        let online = task.starts_with("permit:");
        let name = if online {
            l(labels, "在线许可")
        } else {
            short(task)
        };
        let suspect = item["state"] == "suspect";
        let class = if suspect { "recovering" } else { "assigned" };
        let budget = &item["resources"];
        write!(html,r#"<div>{}<div><strong>{name}</strong><small>{} · {} MiB · {} GPU</small></div><span class="status {class}">{}</span>"#,
            icon("clock"),self::name(context,labels,field(&item["node_id"])),budget["memory_mib"],budget["gpu_slots"],plain(&item["state"])).unwrap();
        if online && suspect {
            button(
                html,
                &l(labels, "确认该执行已停止"),
                "permit",
                field(&item["attempt_id"]),
                "quiet",
                "",
                false,
            );
        }
        html.push_str("</div>");
    }
    if entries.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(labels, "尚无资源预约。")
        )
        .unwrap();
    }
    html.push_str("</div></section>");
}
fn confirm_dialog(html: &mut String, state: &Value, labels: &Value) {
    let confirm = &state["confirm"];
    if confirm.is_null() {
        return;
    }
    let task = confirm["kind"] == "task";
    let busy = state["confirm_busy"] == true;
    write!(html,r#"<div class="modal-backdrop" data-action="close_confirm" data-self><section class="modal" role="dialog" aria-modal="true" aria-labelledby="resource-dialog-title">{}<h2 id="resource-dialog-title">{}</h2><p>{}</p><code>{}</code>"#,
        icon(if task{"trash"}else{"shield"}),l(labels,if task{"删除任务记录？"}else{"确认该执行已停止"}),
        l(labels,if task{"任务将从列表移除。输出文件不会被删除，审计记录会保留。"}else{"仅在核验执行端确实停止后提交。"}),
        plain(&confirm["id"])).unwrap();
    if !task {
        write!(html,r#"<label>{}<textarea data-action="evidence" data-event="input" data-focus="evidence" rows="3">{}</textarea></label>"#,
            l(labels,"停止证据"),plain(&confirm["evidence"])).unwrap();
    }
    html.push_str("<div>");
    button(
        html,
        &l(labels, if task { "保留任务" } else { "取消" }),
        "close_confirm",
        "",
        "quiet",
        "",
        busy,
    );
    button(
        html,
        &l(
            labels,
            if task {
                "确认删除"
            } else {
                "提交停止确认"
            },
        ),
        "commit_confirm",
        "",
        "",
        "",
        busy || !task && field(&confirm["evidence"]).trim().is_empty(),
    );
    html.push_str("</div></section></div>");
}
