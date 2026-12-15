use crate::{
    activity::{budget, duration, occupancy},
    escape_markup, field,
};
use serde_json::{Value, json};
use std::fmt::Write;

const STATS_DESCRIPTION: &str = "最近 24 小时；每 30 秒更新。";
const PERMIT_DESCRIPTION: &str = "展示模型调用的资源预约与释放记录。释放或移交不代表推理成功。";
const STATS_NOTE: &str =
    "占用时长包含分配与停止核验；首次等待只统计任务第一次分配。P95 至少需要 20 个样本。";
const STATS_ERROR: &str = "统计暂不可用；上次数据可能已过期。";
const HISTORY_ERROR: &str = "许可记录暂不可用；上次数据可能已过期。";
const LABELS: &[&str] = &[
    "每个业务任务只显示最新上报。取消和重试请到「任务管理」操作。",
    "没有匹配的上报",
    "应用任务上报",
    "搜索应用、算法、节点、相机、任务或状态",
    "任务观测暂不可用",
    "暂无任务上报",
    "最近上报",
    "任务健康",
    "负载与可靠性",
    STATS_DESCRIPTION,
    "统计时间",
    STATS_ERROR,
    "首次排队等待",
    "个已开始任务",
    "任务执行占用",
    "次已停止执行",
    "任务执行失败率",
    "成功",
    "失败",
    "取消不计入失败率",
    "模型许可占用",
    "条带释放时间的许可",
    STATS_NOTE,
    "模型调用许可",
    PERMIT_DESCRIPTION,
    "刷新",
    "筛选许可状态",
    "全部状态",
    "许可占用中",
    "停止待核验",
    "已释放",
    "每页 50 条；每 2.5 秒刷新。",
    HISTORY_ERROR,
    "模型 / 应用",
    "执行节点",
    "状态",
    "预约资源",
    "创建时间",
    "占用时长",
    "释放依据",
    "未记录模型",
    "已移交任务",
    "GPU 内存预算",
    "跨节点合计，按各节点独立核算",
    "共享父任务预约",
    "旧记录未保存释放时间",
    "等待执行完成",
    "尚未确认停止",
    "资源已移交至持久任务",
    "同步响应结束",
    "异步执行已停止",
    "已确认停止",
    "正在加载许可记录",
    "没有匹配的许可记录",
    "上一页",
    "第 {page} 页",
    "下一页",
];

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn queue_read(state: &mut Value, effects: &mut Vec<Value>, which: &str, path: &str) {
    let busy = format!("{which}_busy");
    if state[&busy] == true {
        return;
    }
    state[busy] = json!(true);
    effects.push(json!({"kind":"request","path":path,"event":{"type":which,"generation":state["generation"]}}));
}

fn fetch(state: &mut Value, effects: &mut Vec<Value>, stats: bool) {
    if state["mode"] != "connected" {
        return;
    }
    let cursor = state["cursor"].as_u64().unwrap_or_default();
    let filter = field(&state["filter"]);
    let mut path = format!("permits?limit=50&cursor={cursor}");
    if !filter.is_empty() {
        write!(path, "&state={filter}").unwrap();
    }
    queue_read(state, effects, "history", &path);
    if stats {
        queue_read(state, effects, "stats", "statistics");
    }
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let context = &input["context"];
    let kind = field(&event["type"]);
    if kind == "labels" {
        return json!(LABELS);
    }
    let mut state = input["state"].clone();
    let mut effects = Vec::new();
    let now = context["now"].as_i64().unwrap_or_default();
    let mode = if context["demo"] == true {
        "demo"
    } else if context["connected"] == true {
        "connected"
    } else {
        "offline"
    };
    if state["mode"] != mode {
        state = json!({"generation":state["generation"].as_u64().unwrap_or_default()+1,"mode":mode,
            "cursor":0,"filter":state["filter"]});
        if mode == "demo" {
            demo(&mut state, now);
        }
        fetch(&mut state, &mut effects, true);
    }
    if mode == "connected"
        && matches!(kind, "refresh" | "poll" | "load" | "init" | "context")
        && state["cv_busy"] != true
        && (kind == "refresh"
            || state["cv_at"].is_null()
            || now - state["cv_at"].as_i64().unwrap_or(0) >= 5000)
    {
        state["cv_pending"] = json!([]);
        state["cv_cursor"] = json!(0);
        queue_read(
            &mut state,
            &mut effects,
            "cv",
            "tasks/status?app=*&limit=200",
        );
    }
    match kind {
        "cv-search" => state["cv_query"] = event["value"].clone(),
        "cv" if event["generation"] == state["generation"] => {
            state["cv_busy"] = json!(false);
            state["cv_at"] = json!(now);
            state["cv_error"] = json!(event["ok"] != true);
            if event["ok"] == true {
                let page = rows(&event["value"]["items"]);
                let cursor = field(&event["value"]["next_cursor"])
                    .parse::<i64>()
                    .unwrap_or_default();
                if let Some(items) = state["cv_pending"].as_array_mut() {
                    items.extend_from_slice(page);
                }
                if page.len() == 200 && cursor > state["cv_cursor"].as_i64().unwrap_or(0) {
                    state["cv_cursor"] = json!(cursor);
                    queue_read(
                        &mut state,
                        &mut effects,
                        "cv",
                        &format!("tasks/status?app=*&limit=200&cursor={cursor}"),
                    );
                } else {
                    state["cv_cursor"] = json!(0);
                    state["cv"] = state["cv_pending"].take();
                }
            }
        }
        "refresh" => fetch(&mut state, &mut effects, true),
        "poll" => {
            let stats =
                now.saturating_sub(state["stats_at"].as_i64().unwrap_or_default()) >= 30_000;
            fetch(&mut state, &mut effects, stats);
        }
        "filter" | "previous" | "next" if state["history_busy"] != true => {
            let cursor = state["cursor"].as_u64().unwrap_or_default();
            let next = match kind {
                "filter" => {
                    let filter = field(&event["value"]);
                    state["filter"] =
                        json!(if ["active", "suspect", "released"].contains(&filter) {
                            filter
                        } else {
                            ""
                        });
                    0
                }
                "previous" => cursor.saturating_sub(50),
                _ => state["next_cursor"].as_u64().unwrap_or(cursor),
            };
            if kind == "filter" || cursor != next {
                state["cursor"] = json!(next);
                if mode != "demo" {
                    state["history"] = Value::Null;
                }
                state["next_cursor"] = Value::Null;
                fetch(&mut state, &mut effects, false);
            }
        }
        "stats" | "history" if event["generation"] == state["generation"] => {
            let busy = format!("{kind}_busy");
            let error = format!("{kind}_error");
            state[busy] = json!(false);
            let failed = event["ok"] != true && event["session"] != true;
            state[error] = json!(failed);
            if event["ok"] == true {
                if kind == "stats" {
                    state["stats"] = event["value"].clone();
                } else {
                    state["history"] = event["value"]["items"].clone();
                    state["next_cursor"] = json!(
                        field(&event["value"]["next_cursor"])
                            .parse::<u64>()
                            .ok()
                            .or_else(|| event["value"]["next_cursor"].as_u64())
                    );
                }
            } else if event["session"] == true {
                effects.push(json!({"kind":"notify","name":"expired","value":if kind=="stats"{"scheduler_statistics"}else{"permit_history"}}));
            }
            if kind == "stats" && event["session"] != true {
                state["stats_at"] = json!(now);
            }
        }
        _ => {}
    }
    let html = render(&state, &input["labels"], context);
    json!({"state":state,"html":html,"effects":effects})
}

fn demo(state: &mut Value, now: i64) {
    state["stats"] = json!({"window":{"until_ms":now},"first_queue_wait":{"samples":24,"p50_ms":2800,"p95_ms":12000},
        "attempts":{"succeeded":20,"failed":2,"failure_rate":2.0/22.0,
            "occupancy":{"samples":24,"p50_ms":18000,"p95_ms":42000}},
        "permits":{"occupancy":{"samples":8,"p50_ms":4500}}});
    state["history"] = json!([
        {"permit_id":"demo-permit-active","app_id":"v-router","node_id":"demo-gpu-01","state":"active",
            "model_id":"sample-chat","createdMs":now-14000,
            "resources":{"cpu_millicores":1000,"memory_mib":1024,"gpu_slots":1,"gpu_memory_mib":2048}},
        {"permit_id":"demo-permit-released","app_id":"v-router","node_id":"demo-gpu-02","state":"released",
            "model_id":"sample-embedding","createdMs":now-60000,"releasedMs":now-55000,
            "evidence":"synchronous_response_completed",
            "resources":{"cpu_millicores":1000,"memory_mib":1024,"gpu_slots":1,"gpu_memory_mib":1024}},
    ]);
}

fn value_or_dash(value: &Value) -> String {
    value
        .as_u64()
        .map_or_else(|| "—".into(), |value| value.to_string())
}

fn render(state: &Value, labels: &Value, context: &Value) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let stats = &state["stats"];
    let stat_busy = state["stats_busy"] == true;
    let history_busy = state["history_busy"] == true;
    let demo = state["mode"] == "demo";
    let disabled = |value: bool| if value { " disabled" } else { "" };
    let mut html = String::new();
    if !demo && state["mode"] == "connected" {
        let query = field(&state["cv_query"]);
        let items = rows(&state["cv"]);
        write!(html,r#"<section class="section panel"><div class="section-head"><h2>{} · {}</h2><input type="search" data-event="input" data-action="cv-search" data-focus="cv-search" value="{}" placeholder="{}" aria-label="{}"></div>"#,label("应用任务上报"),items.len(),escape_markup(query),label("搜索应用、算法、节点、相机、任务或状态"),label("搜索应用、算法、节点、相机、任务或状态")).unwrap();
        if state["cv_error"] == true {
            write!(html, "<p role='alert'>{}</p>", label("任务观测暂不可用")).unwrap();
        } else if items.is_empty() {
            write!(html, "<p>{}</p>", label("暂无任务上报")).unwrap();
        } else {
            write!(
                html,
                "<p>{}</p><div class='report-counts'>",
                label("每个业务任务只显示最新上报。取消和重试请到「任务管理」操作。")
            )
            .unwrap();
            for key in ["PENDING", "RUNNING", "SUCCESS", "FAILED"] {
                let count = items.iter().filter(|v| v["state"] == key).count();
                write!(html, "<span>{key} <b>{count}</b></span>").unwrap();
            }
            html.push_str("</div><div class='cv-grid' data-scroll='reports'>");
            let mut matched = 0;
            for item in items {
                let ext = &item["extensions"];
                let values = [
                    &item["app"],
                    &item["algorithm_id"],
                    &item["node_id"],
                    &ext["camera_id"],
                    &item["task_id"],
                    &item["state"],
                    &item["health"]["state"],
                    &item["stage"],
                    &item["message"],
                ];
                let parts = values.map(field);
                if !parts
                    .join(" ")
                    .to_lowercase()
                    .contains(&query.to_lowercase())
                {
                    continue;
                }
                let [app, algo, node, camera, task, status, health, stage, msg] =
                    parts.map(escape_markup);
                matched += 1;
                let progress = item["progress"]
                    .as_f64()
                    .map(|n| format!(" · {n}%"))
                    .unwrap_or_default();
                let tone = match health.as_str() {
                    "HEALTHY" => "ok",
                    "UNKNOWN" | "PAUSED" => "idle",
                    _ => "warn",
                };
                write!(html,r#"<article class="cv-item {tone}"><div><strong>{task}</strong><b>{health}</b></div><small>{app} · {algo}</small><p>{status}{progress} {stage}</p><p>{node} {camera}</p><p>{msg}</p><small>{} · {}</small></article>"#,label("最近上报"),escape_markup(field(&item["observed_at"]))).unwrap();
            }
            if matched == 0 {
                write!(html, "<p>{}</p>", label("没有匹配的上报")).unwrap();
            }
            html.push_str("</div>");
        }
        html.push_str("</section>");
    }
    html.push_str(&format!(
        r#"<section class="section panel activity-statistics" aria-busy="{stat_busy}"><div class="section-head"><div><h2>{}</h2><p>{}</p></div>"#,
        label("负载与可靠性"),
        label(STATS_DESCRIPTION)
    ));
    if !stats.is_null() {
        write!(
            html,
            r#"<small>{} <time data-local-ms="{}"></time></small>"#,
            label("统计时间"),
            stats["window"]["until_ms"]
                .as_i64()
                .map_or_else(String::new, |value| value.to_string())
        )
        .unwrap();
    }
    html.push_str("</div>");
    if state["stats_error"] == true {
        write!(
            html,
            r#"<p class="activity-note" role="status">{}</p>"#,
            label(STATS_ERROR)
        )
        .unwrap();
    }
    html.push_str(r#"<div class="activity-metrics">"#);
    let timing = |meter: &Value| {
        format!(
            "P50 {} · P95 {}",
            duration(meter["p50_ms"].as_f64()),
            duration(meter["p95_ms"].as_f64())
        )
    };
    for (title, meter, caption) in [
        ("首次排队等待", &stats["first_queue_wait"], "个已开始任务"),
        (
            "任务执行占用",
            &stats["attempts"]["occupancy"],
            "次已停止执行",
        ),
        ("任务执行失败率", &Value::Null, ""),
        (
            "模型许可占用",
            &stats["permits"]["occupancy"],
            "条带释放时间的许可",
        ),
    ] {
        let (amount, detail) = if title == "任务执行失败率" {
            let failed = stats["attempts"]["failure_rate"]
                .as_f64()
                .map_or_else(|| "—".into(), |value| format!("{:.1}%", value * 100.0));
            let detail = format!(
                "{} {} · {} {} · {}",
                label("成功"),
                value_or_dash(&stats["attempts"]["succeeded"]),
                label("失败"),
                value_or_dash(&stats["attempts"]["failed"]),
                label("取消不计入失败率")
            );
            (failed, detail)
        } else {
            (
                timing(meter),
                format!("{} {}", value_or_dash(&meter["samples"]), label(caption)),
            )
        };
        write!(
            html,
            "<article><span>{}</span><strong>{amount}</strong><small>{detail}</small></article>",
            label(title)
        )
        .unwrap();
    }
    write!(html,r#"</div><p class="activity-note">{}</p></section><section class="section panel permit-history" aria-busy="{history_busy}"><div class="section-head"><div><h2>{}</h2><p>{}</p></div><button class="quiet" type="button" data-action="refresh" data-focus="permit-refresh"{}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 7v5h-5M4 17v-5h5M5 8a8 8 0 0 1 13-3l2 3M4 16l2 3a8 8 0 0 0 13-3"/></svg>{}</button></div><div class="table-toolbar"><select data-action="filter" data-focus="permit-filter" aria-label="{}"{}>"#,
        label(STATS_NOTE),label("模型调用许可"),label(PERMIT_DESCRIPTION),disabled(history_busy||stat_busy||demo),
        label("刷新"),label("筛选许可状态"),disabled(history_busy)).unwrap();
    let filter = field(&state["filter"]);
    for (value, title) in [
        ("", "全部状态"),
        ("active", "许可占用中"),
        ("suspect", "停止待核验"),
        ("released", "已释放"),
    ] {
        let selected = if value == filter { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{}</option>"#,
            label(title)
        )
        .unwrap();
    }
    write!(
        html,
        "</select><small>{}</small></div>",
        label("每页 50 条；每 2.5 秒刷新。")
    )
    .unwrap();
    if state["history_error"] == true {
        write!(
            html,
            r#"<p class="activity-note" role="status">{}</p>"#,
            label(HISTORY_ERROR)
        )
        .unwrap();
    }
    html.push_str(r#"<div class="table-wrap"><table><thead><tr>"#);
    for column in [
        "模型 / 应用",
        "执行节点",
        "状态",
        "预约资源",
        "创建时间",
        "占用时长",
        "释放依据",
    ] {
        write!(html, "<th>{}</th>", label(column)).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    let permits = rows(&state["history"])
        .iter()
        .filter(|row| !demo || filter.is_empty() || row["state"] == filter)
        .collect::<Vec<_>>();
    if permits.is_empty() {
        write!(
            html,
            r#"<tr><td colspan="7" class="empty">{}</td></tr>"#,
            label(if history_busy {
                "正在加载许可记录"
            } else {
                "没有匹配的许可记录"
            })
        )
        .unwrap();
    }
    for permit in permits {
        render_permit(&mut html, permit, context, label);
    }
    html.push_str("</tbody></table></div>");
    let cursor = state["cursor"].as_u64().unwrap_or_default();
    let page = (cursor / 50 + 1).to_string();
    write!(html,r#"<div class="permit-pages"><button class="quiet" type="button" data-action="previous" data-focus="previous"{}>{}</button><span>{}</span><button class="quiet" type="button" data-action="next" data-focus="next"{}>{}</button></div></section>"#,
        disabled(history_busy||cursor==0||demo),label("上一页"),label("第 {page} 页").replace("{page}",&page),
        disabled(history_busy||state["next_cursor"].is_null()||demo),label("下一页")).unwrap();
    html
}

fn render_permit(
    html: &mut String,
    permit: &Value,
    context: &Value,
    label: impl Fn(&str) -> String,
) {
    let text = |value: &Value| escape_markup(field(value));
    let state = field(&permit["state"]);
    let evidence = field(&permit["evidence"]);
    let delegated = evidence.starts_with("delegated_task:");
    let title = match state {
        "active" => "许可占用中",
        "suspect" => "停止待核验",
        _ if delegated => "已移交任务",
        _ => "已释放",
    };
    let source = match state {
        "active" => "等待执行完成",
        "suspect" => "尚未确认停止",
        _ if delegated => "资源已移交至持久任务",
        _ if evidence == "synchronous_response_completed" => "同步响应结束",
        _ if evidence == "async_terminal_state_confirmed" => "异步执行已停止",
        _ => "已确认停止",
    };
    let model = if field(&permit["model_id"]).is_empty() {
        label("未记录模型")
    } else {
        text(&permit["model_id"])
    };
    let id = field(&permit["permit_id"]);
    let node = |id: &Value| {
        let id = field(id);
        let display = context["names"][id].as_str().unwrap_or(id);
        escape_markup(display)
    };
    write!(html,r#"<tr><td><strong>{model}</strong><small>{}</small><small title="{}">{}</small></td><td>{}"#,
        text(&permit["app_id"]),escape_markup(id),escape_markup(&id.chars().take(8).collect::<String>()),node(&permit["node_id"])).unwrap();
    let placements = rows(&permit["placements"]);
    for placement in placements {
        write!(html, "<small>+ {}</small>", node(&placement["node_id"])).unwrap();
    }
    write!(
        html,
        r#"</td><td><span class="status {}">{}</span></td><td class="permit-budget">"#,
        escape_markup(state),
        label(title)
    )
    .unwrap();
    let resources = budget(permit);
    if resources.is_object() {
        let resource = |name| resources[name].as_f64().unwrap_or_default();
        write!(
            html,
            "<span>{} vCPU · {:.1} GiB RAM</span><small>{} GPU · {:.1} GiB {}</small>",
            resource("cpu_millicores") / 1000.0,
            resource("memory_mib") / 1024.0,
            resource("gpu_slots"),
            resource("gpu_memory_mib") / 1024.0,
            label("GPU 内存预算")
        )
        .unwrap();
    } else {
        html.push_str("<span>—</span>");
    }
    if !placements.is_empty() {
        write!(
            html,
            "<small>{}</small>",
            label("跨节点合计，按各节点独立核算")
        )
        .unwrap();
    }
    if !field(&permit["parent_task_id"]).is_empty() {
        write!(html, "<small>{}</small>", label("共享父任务预约")).unwrap();
    }
    let created = permit["createdMs"]
        .as_i64()
        .map_or_else(String::new, |value| value.to_string());
    let elapsed = duration(occupancy(
        &json!({"state":state,"createdMs":permit["createdMs"],
        "releasedMs":permit["releasedMs"],"nowMs":context["now"]}),
    ));
    let no_release = if state == "released" && permit["releasedMs"].is_null() {
        label("旧记录未保存释放时间")
    } else {
        String::new()
    };
    write!(html,r#"</td><td><time datetime="{}" data-local-ms="{created}"></time></td><td title="{no_release}">{elapsed}</td><td>{}</td></tr>"#,
        text(&permit["created_at"]),label(source)).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_report_without_camera_displays_percent_and_health_separately() {
        let html = render(
            &json!({"mode":"connected","cv":[{"task_id":"recording","algorithm_id":"asr","state":"RUNNING","health":{"state":"UNKNOWN"},"progress":37.5}]}),
            &Value::Null,
            &Value::Null,
        );
        for key in [
            "recording",
            "RUNNING · 37.5%",
            "UNKNOWN",
            "RUNNING <b>1",
            "应用任务上报",
        ] {
            assert!(html.contains(key));
        }
    }

    #[test]
    fn cv_monitor_escapes_reports_and_searches_camera() {
        let run = |state: Value, event: Value| {
            update(
                json!({"state":state,"event":event,"context":{"connected":true,"now":1}})
                    .to_string()
                    .as_bytes(),
            )
        };
        let load = run(Value::Null, json!({"type":"load"}));
        assert!(
            load["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["path"] == "tasks/status?app=*&limit=200")
        );
        let view = run(
            load["state"].clone(),
            json!({"type":"cv","generation":load["state"]["generation"],"ok":true,"value":{"items":[{"task_id":"<cam>","health":{"state":"WORKER_LOST"},"extensions":{"camera_id":"entry"}}]}}),
        );
        let html = field(&view["html"]);
        assert!(html.contains("WORKER_LOST") && !html.contains("<cam>"));
        let query = run(
            view["state"].clone(),
            json!({"type":"cv-search","value":"other"}),
        );
        assert!(!field(&query["html"]).contains("WORKER_LOST"));
    }
    #[test]
    fn discards_previous_session_results_and_preserves_release_evidence_and_distributed_budget() {
        let run =
            |state: Value, event: Value, demo: bool, now: i64| {
                update(json!({
            "state":state,"event":event,"context":{"connected":true,"demo":demo,"now":now,
            "names":{"primary":"Configured node","peer":"Peer name"}}
        }).to_string().as_bytes())
            };
        let load = run(Value::Null, json!({"type":"load"}), false, 40_000);
        assert_eq!(load["effects"][0]["path"], "permits?limit=50&cursor=0");
        assert_eq!(load["effects"][1]["path"], "statistics");
        let row = json!({"permit_id":"fixture","model_id":"model","node_id":"primary",
            "state":"released","createdMs":1,"evidence":"delegated_task:child","parent_task_id":"parent",
            "delegated_resources":{"cpu_millicores":500,"gpu_slots":1},
            "placements":[{"node_id":"peer","resources":{"cpu_millicores":500,"gpu_slots":2}}]});
        let reply = json!({"type":"history","generation":1,"ok":true,"value":{"items":[row],"next_cursor":"50"}});
        let result = run(load["state"].clone(), reply.clone(), false, 40_001);
        let html = field(&result["html"]);
        for expected in [
            "Configured node",
            "Peer name",
            "1 vCPU",
            "3 GPU",
            "已移交任务",
            "旧记录未保存释放时间",
            "资源已移交至持久任务",
        ] {
            assert!(html.contains(expected), "{expected}");
        }
        let page = run(
            result["state"].clone(),
            json!({"type":"next"}),
            false,
            40_002,
        );
        assert_eq!(page["effects"][0]["path"], "permits?limit=50&cursor=50");
        let offline = run(page["state"].clone(), reply, true, 40_003);
        assert!(field(&offline["html"]).contains("sample-chat"));
        assert!(!field(&offline["html"]).contains("Configured node"));
        assert!(offline["effects"].as_array().unwrap().is_empty());
    }
}
