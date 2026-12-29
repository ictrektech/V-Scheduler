use super::{Labels, State, request, values};
use crate::{escape_markup as esc, field};
use serde_json::{Value, json};
use std::fmt::Write;

const RANGES: &[(&str, &str, &str)] = &[
    ("15m", "15 分钟", "15 minutes"),
    ("1h", "1 小时", "1 hour"),
    ("6h", "6 小时", "6 hours"),
    ("24h", "24 小时", "24 hours"),
    ("7d", "7 天", "7 days"),
];

pub(super) fn current(state: &State) -> &str {
    if state.metric_range.is_empty() {
        "1h"
    } else {
        &state.metric_range
    }
}

pub(super) fn handle(
    state: &mut State,
    event: &Value,
    base: &str,
    effects: &mut Vec<Value>,
) -> bool {
    match field(&event["type"]) {
        "history_toggle" => {
            state.history = History {
                open: !state.history.open,
                ..Default::default()
            };
            if !state.history.open {
                state.read(base, effects);
            }
        }
        "history_column" => {
            let key = field(&event["action"]).to_owned();
            if event["value"] == true {
                state.history.columns.insert(key);
            } else {
                state.history.columns.remove(&key);
            }
        }
        "history_reset" => {
            state.history = History {
                open: true,
                ..Default::default()
            }
        }
        "history_start" | "history_end" => {
            if let Ok(t) = field(&event["value"]).parse::<i64>() {
                let h = &mut state.history;
                if event["type"] == "history_start" {
                    h.start = Some(t);
                    h.end = h.end.filter(|v| *v >= t);
                } else {
                    h.end = Some(t);
                    h.start = h.start.filter(|v| *v <= t);
                }
            }
        }
        "metric_range" => {
            let range = field(&event["value"]);
            if RANGES.iter().any(|(id, _, _)| *id == range) {
                state.history = History {
                    open: state.history.open,
                    ..Default::default()
                };
                state.metrics_stale = false;
                state.metrics = Value::Null;
                state.metric_range = range.into();
                effects.push(request(
                    &format!("{base}/metrics?range={range}"),
                    "GET",
                    None,
                    json!({"type":"metrics_read","range":range}),
                ));
            }
        }
        "metrics_read" if event["range"] == current(state) => {
            if event["ok"] == true {
                state.metrics_stale = false;
                state.metrics = event["value"].clone();
            } else {
                state.failure(event);
            }
        }
        "metrics_read" => {}
        _ => return false,
    }
    true
}

pub(super) fn render(html: &mut String, state: &State, l: Labels) {
    let heading = l("推理指标", "Inference metrics");
    write!(
        html,
        r#"<section class="inference-settings-section" data-reading-anchor="inference-metrics"><div class="metric-heading"><h3>{heading}</h3>"#
    )
    .unwrap();
    if state.metrics_stale {
        let warning = l("指标刷新失败，等待重试，已有数据可能过期", "Metrics refresh failed. Retrying. Displayed data may be stale.");
        write!(html, r#"<small role="status">{warning}</small>"#).unwrap();
    }
    if state.metrics["supported"] == false {
        write!(
            html,
            "</div><p>{}</p></section>",
            l(
                "此推理引擎暂未提供指标",
                "Metrics unavailable for this inference engine"
            )
        )
        .unwrap();
        return;
    }
    write!(
        html,
        r#"<label>{}<select data-action="metric_range" data-focus="metric-range">"#,
        l("时间范围", "Time range")
    )
    .unwrap();
    for (key, cn, en) in RANGES {
        let selected = if *key == current(state) {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<option value="{key}"{selected}>{}</option>"#,
            l(cn, en)
        )
        .unwrap();
    }
    write!(html, r#"</select></label><button type="button" data-action="history_toggle" data-focus="history-toggle" aria-pressed="{}">{}</button></div>"#,
        state.history.open, if state.history.open { l("返回实时", "Back to live") } else { l("历史采样", "Sample history") }).unwrap();
    if matches!(field(&state.metrics["engine"]), "tensorfold" | "sglang") {
        write!(html, "<p>{}</p>", l(
            "累计值自引擎启动起计算，包含直连请求。吞吐为整个部署的速率，单次流式调用速度请在「模型与上游」查看。",
            "Counters include direct requests since engine startup. Throughput covers the deployment. See Models & providers for individual gateway streams."
        )).unwrap();
    }
    if matches!(field(&state.metrics["engine"]), "vllm" | "sglang") {
        write!(html, "<p>{}</p>", l(
            "延迟分位数按每个采样点前 5 分钟的请求统计。空闲时仍可包含之前的请求，— 表示最新采样无数据。",
            "Latency percentiles cover the 5 minutes before each point, including earlier requests when idle. A dash indicates no current sample."
        )).unwrap();
    }
    if state.history.open {
        history(html, &state.metrics, &state.history, l);
    } else {
        groups(html, &state.metrics, l);
    }
    html.push_str("</section>");
}

pub(crate) fn groups(html: &mut String, metrics: &Value, l: Labels) {
    let groups = values(&metrics["groups"]);
    if groups.is_empty() {
        write!(
            html,
            "<p>{}</p>",
            l("此时间范围内暂无数据", "No samples in this time range")
        )
        .unwrap();
    }
    html.push_str(r#"<div class="metric-grid">"#);
    let mut empty = Vec::new();
    let step = metrics["step"].as_f64().filter(|v| *v > 0.);
    let start = metrics["start"].as_f64();
    let end = metrics["end"].as_f64();
    // Prometheus evaluates on start + n * step, not necessarily at end.
    let latest = match (start, end, step) {
        (Some(a), Some(b), Some(d)) if b >= a => Some(a + ((b - a) / d).floor() * d),
        _ => None,
    };
    for (index, group) in groups.iter().enumerate() {
        let name = metric_name(group, l);
        let unit = field(&group["unit"]);
        let series = values(&group["series"]);
        let samples: Vec<Vec<(f64, f64)>> = series
            .iter()
            .map(|series| {
                values(&series["points"])
                    .iter()
                    .filter_map(|point| Some((point[0].as_f64()?, point[1].as_f64()?)))
                    .collect()
            })
            .collect();
        if !samples.iter().all(Vec::is_empty) {
            write!(
                html,
                r#"<figure class="inference-metric" data-reading-anchor="metric-{index}-{name}"><figcaption>{name}</figcaption>"#
            )
            .unwrap();
            let x_min = samples
                .iter()
                .flatten()
                .map(|(x, _)| *x)
                .fold(f64::INFINITY, f64::min);
            let x_max = samples
                .iter()
                .flatten()
                .map(|(x, _)| *x)
                .fold(f64::NEG_INFINITY, f64::max);
            let x_min = start.unwrap_or(x_min);
            let x_max = end.unwrap_or(x_max);
            let y_min = samples
                .iter()
                .flatten()
                .map(|(_, y)| *y)
                .fold(0.0, f64::min);
            let y_max = samples
                .iter()
                .flatten()
                .map(|(_, y)| *y)
                .fold(0.0, f64::max);
            let palette = [
                "#405cda", "#008577", "#b45412", "#9147ba", "#bb3260", "#2274a7",
            ];
            let color =
                |i: usize| palette[(if samples.len() == 1 { index } else { i }) % palette.len()];
            let label = |i: usize| {
                esc(&series[i]["labels"]
                    .as_object()
                    .into_iter()
                    .flat_map(|labels| labels.values())
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" · "))
            };
            let reading = |v: f64| {
                let mut scaled = v;
                let mut suffix = unit;
                if matches!(unit, "B/s" | "B" | "Hz") {
                    let (base, units) = match unit {
                        "B" => (1024., ["KiB", "MiB", "GiB", "TiB"]),
                        "Hz" => (1000., ["kHz", "MHz", "GHz", "THz"]),
                        _ => (1024., ["KiB/s", "MiB/s", "GiB/s", "TiB/s"]),
                    };
                    for next in units {
                        if scaled.abs() < base {
                            break;
                        }
                        scaled /= base;
                        suffix = next;
                    }
                }
                if unit == "tok" || (unit.is_empty() && scaled.fract() == 0.0) {
                    return format!(
                        r#"<strong>{scaled:.0} <small>{}</small></strong>"#,
                        esc(suffix)
                    );
                }
                if unit == "s" && scaled > 0.0 && scaled < 1.0 {
                    scaled *= 1000.0;
                    suffix = "ms";
                }
                format!(
                    r#"<strong>{scaled:.2} <small>{}</small></strong>"#,
                    esc(suffix)
                )
            };
            let current_reading = |i: usize| {
                let last = series[i]["points"].as_array()?.last()?;
                if metrics["active"] == false || last[0].as_f64()? < latest.unwrap_or(x_max) {
                    return None;
                }
                Some(reading(last[1].as_f64()?))
            };
            let display = |i| {
                current_reading(i).unwrap_or_else(|| {
                    format!(
                        "<strong>— <small>{}</small></strong>",
                        l("暂无新样本", "No recent sample")
                    )
                })
            };
            if samples.len() == 1 {
                write!(html, r#"<div class="metric-reading">{}</div>"#, display(0)).unwrap();
            }
            write!(html,r#"<svg class="metric-chart" viewBox="0 0 320 88" preserveAspectRatio="none" role="img" aria-label="{name}"><path d="M2 6H318M2 44H318M2 82H318" fill="none" stroke="currentColor" stroke-dasharray="3 4"/>"#).unwrap();
            for (i, points) in samples.iter().enumerate() {
                if points.is_empty() {
                    continue;
                }
                let ink = color(i);
                let mut path = String::new();
                let mut previous = None;
                for &(time, value) in points {
                    let x = if x_max == x_min {
                        316.
                    } else {
                        4. + (time - x_min) * 312. / (x_max - x_min)
                    };
                    let y = 82. - (value - y_min) * 76. / (y_max - y_min).max(f64::EPSILON);
                    let gap =
                        previous.is_none_or(|t| time - t > step.unwrap_or(f64::INFINITY) * 1.5);
                    let command = if gap { "M" } else { "L" };
                    write!(path, "{command}{x:.2},{y:.2} ").unwrap();
                    if gap || time == points.last().unwrap().0 {
                        write!(
                            html,
                            r#"<circle cx="{x:.2}" cy="{y:.2}" r="2.5" fill="{ink}"/>"#
                        )
                        .unwrap();
                    }
                    previous = Some(time);
                }
                write!(html,r#"<g><title>{}</title><path fill="none" stroke="{ink}" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round" d="{path}"/></g>"#,label(i)).unwrap();
            }
            let elapsed = (x_max - x_min).round() as u64;
            let span = if elapsed >= 3600 && elapsed % 3600 < 60 {
                format!("{} h", elapsed / 3600)
            } else if elapsed >= 3600 {
                format!("{} h {} min", elapsed / 3600, elapsed % 3600 / 60)
            } else if elapsed >= 60 {
                format!("{} min", elapsed / 60)
            } else {
                format!("{elapsed} s")
            };
            write!(
                html,
                r#"</svg><div class="metric-axis"><span>−{span}</span><span>{}</span></div>"#,
                l("查询结束", "Range end")
            )
            .unwrap();
            if samples.len() > 1 {
                write!(
                    html,
                    r#"<div class="metric-series" role="region" tabindex="0" aria-label="{name}">"#
                )
                .unwrap();
            }
            for (i, points) in samples.iter().enumerate() {
                if !points.is_empty() {
                    write!(html,r#"<div class="metric-legend"><i style="background:{}"></i><span>{}</span>{}</div>"#,color(i),label(i),if samples.len()>1{display(i)}else{String::new()}).unwrap();
                }
            }
            if samples.len() > 1 {
                html.push_str("</div>");
            }
            html.push_str("</figure>");
        } else {
            empty.push(name);
        }
    }
    html.push_str("</div>");
    if !empty.is_empty() {
        write!(
            html,
            r#"<details class="metric-empty"><summary>{} ({})</summary><p>{}</p></details>"#,
            l("暂无采样的指标", "Metrics without samples"),
            empty.len(),
            empty.join(" · ")
        )
        .unwrap();
    }
}
#[test]
fn metrics_render_units_and_group_missing_samples() {
    let mut html = String::new();
    groups(
        &mut html,
        &json!({"groups":[{"name":"磁盘使用率","unit":"B","series":[{"labels":{"mount":"<root>"},"points":[[1,1073741824]]}]},{"name":"GPU 使用率","series":[]}]}),
        |_, en| en.into(),
    );
    for needle in [
        "Disk usage",
        "GiB",
        "&lt;root&gt;",
        "GPU usage",
        "Metrics without samples",
        "<circle",
    ] {
        assert!(html.contains(needle));
    }
    assert_eq!(html.matches("<figure").count(), 1);
}

#[test]
fn missing_latest_latency_preserves_history_without_bridging_gaps() {
    for (last, expected) in [(Value::Null, "暂无新样本"), (json!(0), "0.00")] {
        let mut html = String::new();
        groups(
            &mut html,
            &json!({"start":0,"end":43,"step":10,"groups":[{
                "name":"Latency","unit":"s","series":[{"points":[[0,1],[10,null],[20,2],[30,3],[40,last]]}]
            }]}),
            |cn, _| cn.to_owned(),
        );
        assert!(html.contains(expected));
        assert!(html.contains("M149.12"));
    }
}

fn metric_name(group: &Value, l: Labels) -> String {
    let raw = field(&group["name"]);
    esc(&l(
        raw,
        match raw {
            "CPU 使用率" => "CPU usage",
            "内存使用率" => "Memory usage",
            "系统负载（1m）" => "Load average (1 min)",
            "系统负载（5m）" => "Load average (5 min)",
            "系统负载（15m）" => "Load average (15 min)",
            "磁盘使用率" => "Disk usage",
            "网络接收速率" => "Network receive",
            "网络发送速率" => "Network transmit",
            "磁盘读取速率" => "Disk reads",
            "磁盘写入速率" => "Disk writes",
            "文件系统可用空间" => "Available space",
            "运行时长" => "Uptime",
            "GPU 使用率" => "GPU usage",
            "显存已用" => "GPU memory used",
            "显存总量" => "Total GPU memory",
            "显存使用率" => "GPU memory usage",
            "GPU 显存（进程占用）" => "GPU memory by process",
            "GPU 温度" => "GPU temperature",
            "显存温度" => "Memory temperature",
            "功耗" => "Power draw",
            "功耗上限" => "Power limit",
            "图形时钟" => "Graphics clock",
            "SM 时钟" => "SM clock",
            "显存时钟" => "Memory clock",
            "计算进程数" => "Compute processes",
            "采集成功" => "Collection successful",
            "nvidia-smi 退出码" => "nvidia-smi exit code",
            "运行中请求" => "Running requests",
            "排队请求" => "Queued requests",
            "当前上下文 Token" => "Current context tokens",
            "最大上下文 Token" => "Maximum context tokens",
            "会话表会话数" => "Sessions in table",
            "会话表 Token" => "Session table tokens",
            "累计输入 Token" => "Cumulative prompt tokens",
            "累计输出 Token" => "Cumulative generated tokens",
            "累计缓存 Token" => "Cumulative cached tokens",
            "输入吞吐" => "Prompt throughput",
            "输出吞吐" => "Generation throughput",
            "缓存吞吐" => "Cache throughput",
            "平均首 Token 时延" => "Mean time to first token",
            "平均预填充耗时" => "Mean prefill time",
            "平均排队耗时" => "Mean queue time",
            "平均解码耗时" => "Mean decode time",
            "Token 使用率（KV-cache）" => "KV cache utilization",
            "缓存命中率" => "Cache hit rate",
            "撤回（retract）请求数" => "Retracted requests",
            "中断请求速率" => "Aborted requests",
            "请求速率（按状态码）" => "Requests by status code",
            "排队耗时（P95）" => "Queue time (P95)",
            "首 token 时延（P50）" => "Time to first token (P50)",
            "首 token 时延（P95）" => "Time to first token (P95)",
            "首 token 时延（P99）" => "Time to first token (P99)",
            "输出 token 间隔（P50）" => "Inter-token latency (P50)",
            "输出 token 间隔（P95）" => "Inter-token latency (P95)",
            "输出 token 间隔（P99）" => "Inter-token latency (P99)",
            "端到端时延（P50）" => "End-to-end latency (P50)",
            "端到端时延（P95）" => "End-to-end latency (P95)",
            "端到端时延（P99）" => "End-to-end latency (P99)",
            _ => raw,
        },
    ))
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct History {
    pub open: bool,
    columns: std::collections::BTreeSet<String>,
    start: Option<i64>,
    end: Option<i64>,
}

fn history(html: &mut String, metrics: &Value, h: &History, l: Labels) {
    let all = values(&metrics["groups"]);
    let mut rows = std::collections::BTreeMap::new();
    let mut columns = Vec::new();
    for group in &all {
        for series in values(&group["series"]) {
            let Some(points) = series["points"].as_array().filter(|p| !p.is_empty()) else {
                continue;
            };
            let index = columns.len();
            for point in points {
                if let Some(time) = point[0].as_f64() {
                    rows.entry(time as i64)
                        .or_insert_with(std::collections::BTreeMap::new)
                        .insert(index, point[1].as_f64());
                }
            }
            columns.push((group, series));
        }
    }
    if rows.is_empty() {
        groups(html, metrics, l);
        return;
    }
    write!(html,r#"<div class="history-tools"><span>{}</span><button type="button" data-action="history_reset">{}</button></div>"#,
        l("历史快照 · 勾选列绘图，按时间行设置起止。未勾选时显示全部。","Snapshot · Select columns to plot and set bounds by row. No selection shows all."),
        l("重置选择","Reset selection")).unwrap();
    write!(html,r#"<div class="history-scroll" role="region" aria-label="{}" tabindex="0" data-scroll="metric-history"><table><thead><tr><th scope="col">{}</th>"#,
        l("历史采样","Sample history"), l("本地时间","Local time")).unwrap();
    let mut plot = Vec::new();
    let keep = |t: i64| h.start.is_none_or(|v| t >= v) && h.end.is_none_or(|v| t <= v);
    let count = columns.len();
    for (i, (group, mut series)) in columns.into_iter().enumerate() {
        let key = i.to_string();
        let selected = h.columns.contains(&key);
        let checked = if selected { " checked" } else { "" };
        let name = metric_name(group, l);
        let labels = series["labels"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        write!(html,r#"<th scope="col"><label><input type="checkbox" data-action="history_column" data-operation="{key}" data-focus="history-{key}"{checked}>{name}</label><small>{} {}</small></th>"#,esc(field(&group["unit"])),esc(&labels)).unwrap();
        if selected || h.columns.is_empty() {
            series["points"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p[0].as_f64().is_some_and(|v| keep(v as i64)));
            let mut filtered = group.clone();
            filtered["series"] = json!([series]);
            plot.push(filtered);
        }
    }
    html.push_str("</tr></thead><tbody>");
    for (time, row) in rows.iter().rev() {
        write!(
            html,
            r#"<tr class="{}"><th scope="row"><time data-unix="{time}">{time}</time>"#,
            if keep(*time) { "included" } else { "excluded" }
        )
        .unwrap();
        for (key, title, bound) in [
            ("start", l("起点", "Start"), h.start),
            ("end", l("终点", "End"), h.end),
        ] {
            write!(html,r#"<button type="button" data-action="history_{key}" data-value="{time}" data-focus="{key}-{time}" aria-pressed="{}">{title}</button>"#,bound==Some(*time)).unwrap();
        }
        html.push_str("</th>");
        for i in 0..count {
            let value = match row.get(&i) {
                Some(Some(v)) if v.fract() == 0. => format!("{v:.0}"),
                Some(Some(v)) => format!("{v:.5}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned(),
                _ => "—".to_owned(),
            };
            write!(html, "<td>{value}</td>").unwrap();
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div>");
    groups(
        html,
        &json!({"groups":plot,"step":metrics["step"],
        "start":h.start.or_else(||rows.keys().next().copied()),
        "end":h.end.or_else(||rows.keys().next_back().copied())}),
        l,
    );
}

#[test]
fn history_filters_chart_only_and_keeps_the_table_available() {
    let metrics = json!({"step":10,"active":false,"groups":[
        {"name":"first","series":[{"points":[[0,11],[10,22],[20,33]]}]},
        {"name":"second","series":[{"points":[[0,null],[10,55],[20,66]]}]}
    ]});
    let h = History {
        open: true,
        columns: ["1".into()].into(),
        start: Some(10),
        end: Some(10),
    };
    let mut html = String::new();
    history(&mut html, &metrics, &h, |_, en| en.into());
    let (table, charts) = html.split_once("</table>").unwrap();
    assert!(table.contains("<td>—</td>") && table.contains("<td>33</td>"));
    assert!(charts.contains("second") && !charts.contains("first"));
    assert!(charts.contains(">55 ") && !charts.contains(">66 "));
}
