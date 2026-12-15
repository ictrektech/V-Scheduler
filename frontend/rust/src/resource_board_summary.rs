// Current task snapshot, separate from the rolling statistics for execution attempts.
use super::*;
use std::collections::BTreeMap;

pub(super) fn navigation(html: &mut String, state: &Value, labels: &Value, demo: bool) {
    html.push_str(r#"<nav class="task-switch">"#);
    for (key, title) in [
        ("queue", "任务管理"),
        ("activity", "状态与统计"),
        ("pool", "节点与资源"),
    ] {
        let selected = if key == "queue" {
            !matches!(field(&state["tab"]), "activity" | "pool")
        } else {
            state["tab"] == key
        };
        write!(html,r#"<button type="button" data-action="task-tab" data-value="{key}" aria-pressed="{selected}">{}</button>"#,l(labels,title)).unwrap();
    }
    if demo {
        write!(
            html,
            "<small>{}</small>",
            l(
                labels,
                "样例数据；操作只影响当前演示，不会执行计算或修改真实任务。"
            )
        )
        .unwrap();
    }
    html.push_str("</nav>");
}

pub(super) fn summary(
    html: &mut String,
    context: &Value,
    labels: &Value,
    filters: &Value,
    board: &Value,
) {
    let tasks = rows(&context["tasks"]);

    let mut apps = BTreeMap::new();
    let mut nodes = BTreeMap::new();
    let shown = rows(&board["shown"]);
    for i in shown {
        let Some(t) = i.as_u64().and_then(|i| tasks.get(i as usize)) else {
            continue;
        };

        *apps.entry(field(&t["app_id"])).or_insert(0usize) += 1;
        *nodes
            .entry(
                t["node_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unassigned"),
            )
            .or_insert(0usize) += 1;
    }
    let total = shown.len();
    write!(html,r#"<section class="task-summary"><div class="task-summary-title"><h2>{}</h2><small>{} · {} {}</small></div><div class="task-totals">"#,l(labels,"任务统计"),l(labels,"筛选作用于已加载任务"),l(labels,"已加载任务"),tasks.len()).unwrap();
    for (key, title) in [("all", "全部状态")]
        .into_iter()
        .chain(STATUS.iter().copied())
    {
        let count = if key == "all" {
            board["counts"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(Value::as_u64)
                .sum()
        } else {
            board["counts"][key].as_u64().unwrap_or_default()
        };
        let active = filters["status"] == key;
        let next = if active { "all" } else { key };
        write!(html,r#"<button type="button" class="total-{key}" data-action="filter" data-operation="status" data-value="{next}" aria-pressed="{active}"><span>{}</span><strong>{count}</strong></button>"#,l(labels,title)).unwrap();
    }
    html.push_str("</div>");
    if total > 0 {
        html.push_str("<div class='task-distribution'>");
        for (key, title, groups) in [
            ("app", "按应用统计", apps),
            ("node", "按执行节点统计", nodes),
        ] {
            let mut groups: Vec<_> = groups.into_iter().collect();
            groups.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            write!(
                html,
                "<div><h3>{} · {}</h3><div class='task-bars' data-scroll='breakdown-{key}'>",
                l(labels, title),
                groups.len()
            )
            .unwrap();
            for (id, n) in groups {
                let title = if key == "app" {
                    escape_markup(id)
                } else if id == "unassigned" {
                    l(labels, "待分配")
                } else if record(&context["nodes"], "id", &json!(id)).is_null() {
                    escape_markup(id)
                } else {
                    name(context, labels, id)
                };
                let next = if filters[key] == id {
                    String::new()
                } else {
                    escape_markup(id)
                };
                write!(html,r#"<button type="button" data-action="filter" data-operation="{key}" data-value="{next}" title="{title}"><span>{title}</span><meter min="0" max="{total}" value="{n}"></meter><b>{n}</b></button>"#).unwrap();
            }
            html.push_str("</div></div>");
        }
        html.push_str("</div>");
    }
    html.push_str("</section>");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_filters_and_tabs_keep_non_video_tasks() {
        let context = json!({"region":"queue","connected":true,"tasks":[
            {"app_id":"audio<&","app_task_id":"transcribe","task_id":"a","status":"running","node_id":"edge"},
            {"app_id":"index","task_id":"b","status":"failed","can_retry":true}
        ]});
        let run = |state: Value, event: Value| {
            update(
                json!({"context":context,"state":state,"event":event})
                    .to_string()
                    .as_bytes(),
            )
        };
        let first = run(Value::Null, json!({"type":"refresh"}));
        let html = field(&first["html"]);
        assert!(
            html.contains("audio&lt;&amp;") && html.contains("edge") && html.contains("transcribe")
        );
        for action in ["retry", "delete", "cancel"] {
            assert!(html.contains(&format!("data-action=\"{action}\"")));
        }
        let failed = run(
            first["state"].clone(),
            json!({"type":"filter","action":"status","value":"failed"}),
        );
        assert!(!field(&failed["html"]).contains("transcribe"));
        assert!(field(&failed["html"]).contains("运行中</span><strong>1"));
        let reports = run(
            failed["state"].clone(),
            json!({"type":"task-tab","value":"activity"}),
        );
        assert!(!field(&reports["html"]).contains("task-totals"));
        let back = run(
            reports["state"].clone(),
            json!({"type":"task-tab","value":"queue"}),
        );
        assert_eq!(back["state"]["filters"]["status"], "failed");
    }
}
