use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use crate::field;

pub(super) const WAIT_REASONS: &[(&str, &str, &str)] = &[
    (
        "WAIT_NODE_OFFLINE",
        "节点离线",
        "等待节点恢复连接；请检查目标设备和采集进程。",
    ),
    (
        "WAIT_NODE_DRAINING",
        "节点正在排空",
        "节点暂停接收新任务；需要时可在资源卡恢复调度。",
    ),
    (
        "WAIT_TELEMETRY_STALE",
        "资源采样已过期",
        "等待新鲜的资源采样，避免按过期数据分配任务。",
    ),
    (
        "WAIT_EXECUTOR_UNAVAILABLE",
        "执行器不可用",
        "请检查目标节点是否已安装并登记对应执行器。",
    ),
    (
        "WAIT_EXECUTOR_UNHEALTHY",
        "执行器健康检查失败",
        "请检查业务服务是否启动，以及健康检查地址是否可达。",
    ),
    (
        "WAIT_CAPACITY",
        "预约容量已满",
        "等待已预约任务确认停止并释放资源。",
    ),
    (
        "WAIT_OBSERVED_PRESSURE",
        "设备资源压力较高",
        "实际资源余量不足；请等待外部负载降低或释放已有预约。",
    ),
    (
        "WAIT_PRIOR_EXECUTION",
        "等待前一次执行停止",
        "旧执行未确认停止，资源仍被保留。请先核验执行端。",
    ),
    (
        "WAIT_RETRY_BACKOFF",
        "等待自动重试",
        "任务正在退避等待；到期后会重新排队。",
    ),
    (
        "WAIT_RESOURCE_OR_NODE",
        "等待资源或节点",
        "等待可用节点与资源预算，不代表任务失败。",
    ),
];

pub(super) fn tasks(input: &Value) -> Value {
    let mut executors = HashMap::new();
    for node in input["nodes"].as_array().into_iter().flatten() {
        for executor in node["executors"].as_array().into_iter().flatten() {
            let id = field(&executor["id"]);
            if !id.is_empty() {
                executors.entry(id).or_insert_with(|| field(&node["id"]));
            }
        }
    }

    let query = field(&input["query"]).trim().to_lowercase();
    let app = field(&input["app"]);
    let node_filter = field(&input["node"]);
    let status_filter = field(&input["status"]);
    let now = input["now"].as_i64().unwrap_or_default();
    let mut nodes = BTreeMap::new();
    let mut shown = Vec::new();
    let mut counts = BTreeMap::new();
    let mut lanes: BTreeMap<&str, Lane> = BTreeMap::new();

    for (index, entry) in input["tasks"].as_array().into_iter().flatten().enumerate() {
        let task = &entry["task"];
        let task_id = field(&task["task_id"]);
        let task_app = field(&task["app_id"]);
        let status = field(&task["status"]);
        let executor = field(&task["executor_id"]);
        let node = match field(&task["node_id"]) {
            "" => executors.get(executor).copied().unwrap_or("unassigned"),
            node => node,
        };
        nodes.insert(task_id, node);
        if !app.is_empty() && app != task_app || !node_filter.is_empty() && node_filter != node {
            continue;
        }
        let searchable = [task_id, field(&task["app_task_id"]), task_app, executor]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>();
        if !query.is_empty() && !searchable.join(" ").to_lowercase().contains(&query) {
            continue;
        }
        *counts.entry(status).or_insert(0usize) += 1;
        if !status_filter.is_empty() && status_filter != "all" && status_filter != status {
            continue;
        }
        shown.push(index);
        let lane = lanes.entry(node).or_default();
        let created = field(&task["created_at"]);
        match status {
            "queued" | "retry_wait" => {
                let priority = match field(&task["scheduling"]["priority"]) {
                    "high" => 2,
                    "interactive" => 1,
                    _ => 0,
                };
                let age = entry["created_ms"]
                    .as_i64()
                    .map(|created| now.saturating_sub(created).max(0) / 30_000)
                    .unwrap_or_default();
                lane.waiting
                    .push((Reverse(age + priority), created, task_id, index));
            }
            "assigned" | "running" | "cancelling" | "recovering" => {
                lane.current.push((created, task_id, index));
            }
            "failed" | "succeeded" | "cancelled" => lane.recent.push((Reverse(created), index)),
            _ => {}
        }
    }
    let lanes: BTreeMap<_, _> = lanes
        .into_iter()
        .map(|(node, mut lane)| {
            lane.waiting.sort_unstable();
            lane.current.sort_unstable();
            lane.recent.sort_unstable();
            let waiting: Vec<_> = lane
                .waiting
                .into_iter()
                .map(|(_, _, _, index)| index)
                .collect();
            let current: Vec<_> = lane
                .current
                .into_iter()
                .map(|(_, _, index)| index)
                .collect();
            let recent: Vec<_> = lane
                .recent
                .into_iter()
                .take(2)
                .map(|(_, index)| index)
                .collect();
            (
                node,
                json!({"waiting": waiting, "current": current, "recent": recent}),
            )
        })
        .collect();
    json!({"counts": counts, "shown": shown, "nodes": nodes, "lanes": lanes})
}

#[derive(Default)]
struct Lane<'a> {
    waiting: Vec<(Reverse<i64>, &'a str, &'a str, usize)>,
    current: Vec<(&'a str, &'a str, usize)>,
    recent: Vec<(Reverse<&'a str>, usize)>,
}

pub(super) fn timeline(input: &Value) -> Value {
    let previous = input["previous"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let incoming = input["incoming"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let cursor = |event: &Value| event["cursor"].as_u64();
    let mut items: BTreeMap<_, _> = previous
        .iter()
        .map(|event| (cursor(event), event))
        .collect();
    let gap = input["latest"] == true
        && !previous.is_empty()
        && !incoming.is_empty()
        && !incoming
            .iter()
            .any(|event| items.contains_key(&cursor(event)));
    if gap {
        items.clear();
    }
    items.extend(incoming.iter().map(|event| (cursor(event), event)));
    json!({"gap":gap,"items":items.into_values().rev().collect::<Vec<_>>()})
}

pub fn calculate(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    if input["kind"] == "timeline" {
        timeline(&input)
    } else {
        tasks(&input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_tasks_under_the_configured_node_with_aging_and_business_search() {
        let entry = |id, priority, created_at, created_ms| {
            json!({"task":{"task_id":id,"app_id":"classify","app_task_id":"Report-2048","executor_id":"infer",
                "status":"queued","created_at":created_at,"scheduling":{"priority":priority}},"created_ms":created_ms})
        };
        let mut input = json!({
            "now":90_000,"query":" REPORT-2048 ","app":"classify","node":"configured",
            "nodes":[{"id":"configured","executors":[{"id":"infer"}]},{"id":"other","executors":[{"id":"infer"}]}],
            "tasks":[entry("high", "high", "later", 90_000),entry("aged", "background", "earlier", 0)]
        });
        let got = tasks(&input);
        assert_eq!(got["shown"], json!([0, 1]));
        assert_eq!(got["lanes"]["configured"]["waiting"], json!([1, 0]));
        assert_eq!(got["nodes"]["aged"], "configured");
        input["node"] = json!("other");
        assert_eq!(tasks(&input)["shown"], json!([]));
    }

    #[test]
    fn polls_without_dropping_older_events_and_resets_cursor_after_a_gap() {
        let mut input = json!({
            "previous":[{"cursor":7},{"cursor":4}],
            "incoming":[{"cursor":9},{"cursor":7,"version":2}],
            "latest":true
        });
        assert_eq!(
            timeline(&input),
            json!({"gap":false,"items":[{"cursor":9},{"cursor":7,"version":2},{"cursor":4}]})
        );
        input["incoming"] = json!([{"cursor":15}]);
        assert_eq!(
            timeline(&input),
            json!({"gap":true,"items":[{"cursor":15}]})
        );
        input["latest"] = json!(false);
        assert_eq!(
            timeline(&input)["items"],
            json!([{"cursor":15},{"cursor":7},{"cursor":4}])
        );
    }
}
