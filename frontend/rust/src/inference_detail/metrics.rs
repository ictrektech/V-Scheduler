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
        "metric_range" => {
            let range = field(&event["value"]);
            if RANGES.iter().any(|(id, _, _)| *id == range) {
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
        r#"<section class="inference-settings-section"><h3>{heading}</h3>"#
    )
    .unwrap();
    if state.metrics["supported"] == false {
        write!(
            html,
            "<p>{}</p></section>",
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
    html.push_str("</select></label>");
    groups(html, &state.metrics, l);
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
    for group in groups {
        let name = esc(field(&group["name"]));
        let unit = esc(field(&group["unit"]));
        write!(html,r#"<figure class="inference-metric"><figcaption>{name} <small>{unit}</small></figcaption>"#).unwrap();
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
            write!(html,r##"<svg viewBox="0 0 480 104" role="img" aria-label="{name}"><path d="M10 8v86h460" fill="none" stroke="#cbd5e1"/>"##).unwrap();
            for (i, points) in samples.iter().enumerate() {
                let color = ["#087e8b", "#4354bc", "#a25021", "#8651a0"][i % 4];
                write!(
                    html,
                    r#"<polyline fill="none" stroke="{color}" stroke-width="2" points=""#
                )
                .unwrap();
                for (x, y) in points {
                    let x = 10.0 + (x - x_min) * 460.0 / (x_max - x_min).max(1.0);
                    let y = 94.0 - (y - y_min) * 86.0 / (y_max - y_min).max(f64::EPSILON);
                    write!(html, "{x:.2},{y:.2} ").unwrap();
                }
                html.push_str("\"/>");
            }
            html.push_str("</svg>");
            for (i, points) in samples.iter().enumerate() {
                if let Some((_, value)) = points.last() {
                    let label = series[i]["labels"]
                        .as_object()
                        .into_iter()
                        .flat_map(|labels| labels.values())
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" · ");
                    write!(
                        html,
                        "<p>{} <strong>{value:.2}</strong> {unit}</p>",
                        esc(&label)
                    )
                    .unwrap();
                }
            }
        }
        html.push_str("</figure>");
    }
}
