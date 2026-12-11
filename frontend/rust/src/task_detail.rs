use crate::{
    activity::duration,
    encode_path_segment, escape_markup, field,
    icons::icon,
    resource_board::{
        CANCELLABLE, LABELS, STATUS, STOPPED, WAITING, button, date, l, name, plain, rows, status,
        task_name, w_reason,
    },
    task_experience::{WAIT_REASONS, timeline},
};
use serde_json::{Value, json};
use std::fmt::Write;

const TABS: &[(&str, &str)] = &[
    ("overview", "概览"),
    ("timeline", "状态时间线"),
    ("attempts", "执行历史"),
    ("json", "请求与结果"),
];

fn request(effects: &mut Vec<Value>, path: &str, reply: Value) {
    effects.push(json!({"kind":"request","path":path,"event":reply}));
}
fn refresh(state: &mut Value, effects: &mut Vec<Value>, context: &Value) {
    if context["demo"] == true || state["loading"] == true {
        return;
    }
    state["loading"] = json!(true);
    let path = format!(
        "tasks/{}",
        encode_path_segment(field(&context["task"]["task_id"]))
    );
    effects.push(
        json!({"kind":"requests","requests":[{"path":path},{"path":format!("{path}/attempts")},
        {"path":format!("{path}/events?limit=50")}],"event":{"type":"details"}}),
    );
}
fn save_times(state: &mut Value, value: &Value) {
    if let (Some(current), Some(incoming)) = (state["times"].as_object_mut(), value.as_object()) {
        current.extend(incoming.clone());
    }
}
fn timeline_update(state: &mut Value, incoming: &Value, latest: bool) {
    let result =
        timeline(&json!({"previous":state["events"],"incoming":incoming["items"],"latest":latest}));
    state["events"] = result["items"].clone();
    let gap = result["gap"] == true;
    if gap {
        state["timeline_revision"] =
            json!(state["timeline_revision"].as_u64().unwrap_or_default() + 1);
        state["older_busy"] = json!(false);
    }
    if !latest || state["seen_timeline"] != true || gap {
        state["next"] = incoming["next_cursor"].clone();
        state["seen_timeline"] = json!(true);
    }
}
pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(
            LABELS
                .iter()
                .copied()
                .chain(STATUS.iter().map(|(_, label)| *label))
                .chain(
                    WAIT_REASONS
                        .iter()
                        .flat_map(|(_, title, details)| [*title, *details])
                )
                .collect::<Vec<_>>()
        );
    }
    let context = &input["context"];
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"tab":"overview","task":context["task"],"times":{},"timeline_revision":0});
    }
    let task = &context["task"];
    if context["demo"] == true || task["version"].as_u64() > state["task"]["version"].as_u64() {
        state["task"] = task.clone();
    }
    let mut effects = Vec::new();
    match kind {
        "load" | "poll" | "refresh" | "changed" => refresh(&mut state, &mut effects, context),
        "details" => {
            state["loading"] = json!(false);
            if event["ok"] == true {
                let records = &event["value"];
                let latest = &records[0]["value"];
                if latest["version"].as_u64() >= state["task"]["version"].as_u64() {
                    state["task"] = latest.clone();
                    state["attempts"] = records[1]["value"].clone();
                    for response in rows(records) {
                        save_times(&mut state, &response["times"]);
                    }
                    timeline_update(&mut state, &records[2]["value"], true);
                    state["failed"] = json!(false);
                }
            } else {
                state["failed"] = json!(true);
            }
        }
        "older" if state["older_busy"] != true => {
            let cursor = state["next"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| state["next"].as_u64().map(|value| value.to_string()));
            if let Some(cursor) = cursor.filter(|cursor| !cursor.is_empty()) {
                state["older_busy"] = json!(true);
                let id = encode_path_segment(field(&task["task_id"]));
                request(
                    &mut effects,
                    &format!(
                        "tasks/{id}/events?limit=50&cursor={}",
                        encode_path_segment(&cursor)
                    ),
                    json!({"type":"older_loaded","revision":state["timeline_revision"]}),
                );
            }
        }
        "older_loaded" if event["revision"] == state["timeline_revision"] => {
            state["older_busy"] = json!(false);
            state["older_failed"] = json!(event["ok"] != true);
            if event["ok"] == true {
                save_times(&mut state, &event["value"]["times"]);
                timeline_update(&mut state, &event["value"]["value"], false);
            }
        }
        "tab" => state["tab"] = event["value"].clone(),
        "close" | "cancel" | "retry" | "delete" => {
            effects.push(json!({"kind":"notify","name":kind,"value":state["task"]}))
        }
        _ => {}
    }
    json!({"state":state,"effects":effects,"html":render(&state,context,&input["labels"])})
}
fn elapsed(state: &Value, context: &Value, from: &Value, to: Option<&Value>) -> String {
    let stamp = |time: &Value| {
        state["times"][field(time)]
            .as_f64()
            .or_else(|| context["times"][field(time)].as_f64())
    };
    let end = if let Some(to) = to {
        stamp(to)
    } else {
        context["now"].as_f64()
    };
    duration(stamp(from).zip(end).map(|(start, end)| end - start))
}
fn json_pre(value: &Value) -> String {
    escape_markup(&serde_json::to_string_pretty(value).unwrap())
}
fn datum(html: &mut String, labels: &Value, title: &str, value: &str, class: &str) {
    write!(
        html,
        r#"<dt>{}</dt><dd class="{class}">{value}</dd>"#,
        l(labels, title)
    )
    .unwrap();
}
fn display(value: &Value) -> String {
    value.as_u64().map_or_else(
        || {
            if field(value).is_empty() {
                "—".into()
            } else {
                plain(value)
            }
        },
        |value| value.to_string(),
    )
}
fn render_overview(html: &mut String, state: &Value, context: &Value, labels: &Value) {
    let task = &state["task"];
    let waiting = WAITING.contains(&field(&task["status"]));
    if waiting {
        write!(
            html,
            r#"<div class="wait-guidance"><h3>{}</h3>"#,
            l(labels, "为什么还在等待")
        )
        .unwrap();
        let reasons = rows(&task["wait_reasons"]);
        let fallback = [json!("WAIT_RESOURCE_OR_NODE")];
        for reason in if reasons.is_empty() {
            &fallback[..]
        } else {
            reasons
        } {
            let (title, message) = w_reason(field(reason));
            write!(
                html,
                "<article><strong>{}</strong><p>{}</p></article>",
                l(labels, title),
                l(labels, message)
            )
            .unwrap();
        }
        write!(
            html,
            "<small>{}</small></div>",
            l(labels, "等待时间不等于预计开始时间。")
        )
        .unwrap();
    }
    html.push_str("<dl>");
    datum(
        html,
        labels,
        "业务任务 ID",
        &display(&task["app_task_id"]),
        "mono",
    );
    datum(html, labels, "任务 ID", &display(&task["task_id"]), "mono");
    datum(html, labels, "应用", &plain(&task["app_id"]), "");
    datum(html, labels, "执行器", &display(&task["executor_id"]), "");
    let node = task["node_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map_or_else(|| l(labels, "待分配"), |id| name(context, labels, id));
    datum(html, labels, "执行节点", &node, "");
    datum(html, labels, "创建时间", &date(&task["created_at"]), "");
    if waiting {
        datum(
            html,
            labels,
            "提交至今",
            &elapsed(state, context, &task["created_at"], None),
            "",
        );
    }
    if let Some(first) = rows(&state["attempts"]).first() {
        datum(
            html,
            labels,
            "首次排队等待",
            &elapsed(
                state,
                context,
                &task["created_at"],
                Some(&first["created_at"]),
            ),
            "",
        );
    }
    datum(
        html,
        labels,
        "执行代次",
        &display(&task["attempt_count"]),
        "",
    );
    if let Some(percent) = task["progress"]["percent"].as_f64() {
        datum(
            html,
            labels,
            "进度",
            &format!("{:.0}%", (percent * 100.0).round()),
            "",
        );
    }
    for (key, title) in [("stage", "阶段"), ("message", "状态说明")] {
        if !field(&task["progress"][key]).is_empty() {
            datum(html, labels, title, &plain(&task["progress"][key]), "");
        }
    }
    html.push_str("</dl>");
    if task["status"] == "failed" {
        let explanation = if task["can_retry"] == true {
            "可重试；新执行会保留在同一任务的执行历史中。"
        } else {
            "此任务当前不可重试；请查看执行历史中的结果和停止状态。"
        };
        write!(
            html,
            r#"<div class="wait-guidance"><h3>{}</h3><p>{}</p><pre>{}</pre></div>"#,
            l(labels, "任务执行失败"),
            l(labels, explanation),
            json_pre(&task["result"])
        )
        .unwrap();
    }
}
fn render_timeline(html: &mut String, state: &Value, labels: &Value) {
    write!(
        html,
        r#"<div class="task-timeline"><p class="detail-note">{}</p>"#,
        l(labels, "按最新事件在前展示已保存的状态与进度快照。")
    )
    .unwrap();
    let events = rows(&state["events"]);
    for event in events {
        write!(
            html,
            "<article>{}{}<small>{} {}</small>",
            date(&event["created_at"]),
            status(labels, &event["status"], false),
            l(labels, "状态版本"),
            display(&event["version"])
        )
        .unwrap();
        let progress = &event["progress"];
        if let Some(value) = progress["percent"].as_f64() {
            write!(
                html,
                "<p>{} {:.0}%</p>",
                l(labels, "进度"),
                (value * 100.0).round()
            )
            .unwrap();
        }
        if !field(&progress["stage"]).is_empty() || !field(&progress["message"]).is_empty() {
            write!(
                html,
                "<p>{} {}</p>",
                plain(&progress["stage"]),
                plain(&progress["message"])
            )
            .unwrap();
        }
        html.push_str("</article>");
    }
    if events.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(
                labels,
                if state["loading"] == true {
                    "正在加载任务详情"
                } else {
                    "尚无状态事件。"
                }
            )
        )
        .unwrap();
    }
    if state["older_failed"] == true {
        write!(
            html,
            r#"<p role="alert" class="detail-error">{}</p>"#,
            l(labels, "较早记录加载失败，请重试。")
        )
        .unwrap();
    }
    if state["next"].as_u64().is_some() || !field(&state["next"]).is_empty() {
        let waiting = state["older_busy"] == true;
        button(
            html,
            &l(
                labels,
                if waiting {
                    "正在加载任务详情"
                } else {
                    "加载更早事件"
                },
            ),
            "older",
            "",
            "quiet",
            "",
            waiting,
        );
    }
    html.push_str("</div>");
}
fn render_attempts(html: &mut String, state: &Value, context: &Value, labels: &Value) {
    let attempts = rows(&state["attempts"]);
    html.push_str(r#"<div class="attempt-list">"#);
    for attempt in attempts {
        write!(
            html,
            r#"<article>{}<h3>{} {}</h3><p class="mono">{}</p><dl>"#,
            status(labels, &attempt["status"], false),
            l(labels, "执行代次"),
            display(&attempt["fence"]),
            plain(&attempt["attempt_id"])
        )
        .unwrap();
        datum(
            html,
            labels,
            "执行节点",
            &name(context, labels, field(&attempt["node_id"])),
            "",
        );
        datum(html, labels, "分配时间", &date(&attempt["created_at"]), "");
        let stopped = attempt["stopped_at"]
            .as_str()
            .is_some_and(|value| !value.is_empty());
        let stop = if stopped {
            date(&attempt["stopped_at"])
        } else {
            l(labels, "尚未确认停止")
        };
        datum(html, labels, "停止时间", &stop, "");
        let occupied = if stopped {
            elapsed(
                state,
                context,
                &attempt["created_at"],
                Some(&attempt["stopped_at"]),
            )
        } else if matches!(
            field(&attempt["status"]),
            "assigned" | "running" | "cancelling" | "recovering" | "unknown"
        ) {
            elapsed(state, context, &attempt["created_at"], None)
        } else {
            "—".into()
        };
        datum(html, labels, "任务执行占用", &occupied, "");
        html.push_str("</dl>");
        if !attempt["result"].is_null() {
            write!(html, "<pre>{}</pre>", json_pre(&attempt["result"])).unwrap();
        }
        html.push_str("</article>");
    }
    if attempts.is_empty() {
        write!(
            html,
            r#"<p class="empty">{}</p>"#,
            l(
                labels,
                if state["loading"] == true {
                    "正在加载任务详情"
                } else {
                    "没有执行记录。"
                }
            )
        )
        .unwrap();
    }
    html.push_str("</div>");
}
fn render(state: &Value, context: &Value, labels: &Value) -> String {
    let task = &state["task"];
    let mut html = format!(
        r#"<div class="drawer-backdrop" data-self data-action="close"><section class="drawer task-details" role="dialog" aria-modal="true" aria-label="{}" data-scroll="task-details"><div class="drawer-title"><h2>{}</h2>{}<button type="button" class="icon-button" aria-label="{}" data-action="close">{}</button></div><p>{} <span class="detail-refresh">{}</span></p>"#,
        l(labels, "任务详情"),
        task_name(task),
        status(labels, &task["status"], false),
        l(labels, "关闭"),
        icon("close"),
        plain(&task["app_id"]),
        l(labels, "每 2.5 秒更新详情")
    );
    if state["failed"] == true {
        write!(
            html,
            r#"<p class="detail-error" role="alert">{} "#,
            l(labels, "详情暂不可用；保留上次数据。")
        )
        .unwrap();
        button(
            &mut html,
            &l(labels, "重试"),
            "refresh",
            "",
            "text-button",
            "",
            state["loading"] == true,
        );
        html.push_str("</p>");
    }
    html.push_str(r#"<div class="detail-tabs">"#);
    for (key, title) in TABS {
        button(
            &mut html,
            &l(labels, title),
            "tab",
            key,
            if state["tab"] == *key { "active" } else { "" },
            "",
            false,
        );
    }
    html.push_str("</div>");
    match field(&state["tab"]) {
        "timeline" => render_timeline(&mut html, state, labels),
        "attempts" => render_attempts(&mut html, state, context, labels),
        "json" => write!(html, r#"<pre class="code-block">{}</pre>"#, json_pre(task)).unwrap(),
        _ => render_overview(&mut html, state, context, labels),
    }
    html.push_str(r#"<div class="drawer-actions">"#);
    let busy = context["busy"] == true;
    let phase = field(&task["status"]);
    if CANCELLABLE.contains(&phase) {
        button(
            &mut html,
            &l(labels, "取消"),
            "cancel",
            "",
            "quiet",
            "",
            busy,
        );
    }
    if task["can_retry"] == true {
        button(&mut html, &l(labels, "重试"), "retry", "", "", "", busy);
    }
    if STOPPED.contains(&phase) {
        button(
            &mut html,
            &l(labels, "删除"),
            "delete",
            "",
            "quiet",
            "",
            busy,
        );
    }
    html.push_str("</div></section></div>");
    html
}
