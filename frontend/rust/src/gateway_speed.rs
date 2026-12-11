use crate::{escape_markup as esc, field, gateway_overview::table, speed};
use serde_json::{Value, json};
use std::fmt::Write;

const EMPTY: &str = "暂无可测量的流式调用。发起一次流式请求后再查看。";
const NO_SERIES: &str = "暂无此指标的数据。";
const NO_THROUGHPUT: &str = "暂无可计算总吞吐速度的新样本。";
const LABELS: &[&str] = &[
    EMPTY,
    NO_SERIES,
    NO_THROUGHPUT,
    "调用序号",
    "实际模型",
    "各并发档的总吞吐速度",
    "并发数",
    "总吞吐速度",
    "观测时长",
    "生成速度",
    "首 Token 等待",
    "逐次调用数据",
    "完成时间",
    "输出 Token",
];

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn source(point: &Value) -> String {
    format!(
        "{} / {}",
        esc(field(&point["upstream_id"])),
        esc(field(&point["model"]))
    )
}

pub(crate) fn render(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["operation"] == "labels" {
        return json!(LABELS);
    }
    let label = |key: &str| esc(input["labels"][key].as_str().unwrap_or(key));
    let points = array(&input["points"]);
    if points.is_empty() {
        return json!(format!(r#"<p class="empty">{}</p>"#, label(EMPTY)));
    }
    let fmt = |value: &Value| {
        esc(value
            .as_number()
            .and_then(|amount| {
                input["formatted"]
                    .get(amount.to_string())
                    .and_then(Value::as_str)
            })
            .unwrap_or("—"))
    };
    let auto = input["auto"] == true;
    let mut aggregate_headers = vec![
        label("并发数"),
        format!("{} (token/s)", label("总吞吐速度")),
        format!("{} (s)", label("观测时长")),
    ];
    if auto {
        aggregate_headers.insert(0, label("实际模型"));
    }
    let rows = array(&input["throughput"])
        .iter()
        .map(|row| {
            let mut row_html = vec![
                fmt(&row["concurrency"]),
                fmt(&row["aggregate_tokens_per_second"]),
                fmt(&row["observed_seconds"]),
            ];
            if auto {
                row_html.insert(0, source(row));
            }
            row_html
        })
        .collect();
    let mut output = format!(
        r#"<section class="speed-graph"><h4>{}</h4><div class="speed-rows">{}</div></section>"#,
        label("各并发档的总吞吐速度"),
        table(aggregate_headers, rows, &[], &label(NO_THROUGHPUT))
    );
    for (metric, title, unit, css) in [
        ("tokens_per_second", "生成速度", "token/s", "speed-tps"),
        ("ttft_ms", "首 Token 等待", "ms", "speed-ttft"),
    ] {
        let title = label(title);
        write!(
            output,
            r#"<section class="speed-graph {css}"><h4>{title} <small>{unit}</small></h4>"#
        )
        .unwrap();
        let plot = speed::series(
            json!({"points":points,"metric":metric})
                .to_string()
                .as_bytes(),
        );
        let dots = array(&plot["dots"]);
        if dots.is_empty() {
            write!(
                output,
                r#"<p class="empty">{}</p></section>"#,
                label(NO_SERIES)
            )
            .unwrap();
            continue;
        }
        write!(output,r#"<div class="speed-chart-area"><div class="speed-y"><span>{}</span><span>0</span></div><svg viewBox="0 0 700 130" role="group" aria-label="{title}"><path class="speed-axis" d="M8 8H692 M8 65H692 M8 122H692"/>"#,fmt(points.iter().max_by(|left,right| left[metric].as_f64().unwrap_or(0.0).total_cmp(&right[metric].as_f64().unwrap_or(0.0))).map_or(&Value::Null, |point| &point[metric]))).unwrap();
        for segment in array(&plot["segments"])
            .iter()
            .map(array)
            .filter(|segment| segment.len() > 1)
        {
            let segment_html = segment
                .iter()
                .map(|dot| format!("{},{}", field(&dot["x"]), field(&dot["y"])))
                .collect::<Vec<_>>()
                .join(" ");
            write!(output, r#"<polyline points="{segment_html}"/>"#).unwrap();
        }
        for dot in dots {
            let index = dot["index"].as_u64().unwrap_or_default() as usize;
            let point = &points[index];
            let value = format!("{} {unit}", fmt(&point[metric]));
            let mut context = format!(
                "{} {} · {}",
                label("调用序号"),
                index + 1,
                esc(field(&point["display_time"]))
            );
            if auto {
                write!(context, " · {}", source(point)).unwrap();
            }
            write!(output,r#"<circle cx="{}" cy="{}" r="4" tabindex="0" role="img" aria-label="{title}: {value} · {context}" data-speed-point="{value}" data-speed-context="{context}"/>"#,field(&dot["x"]),field(&dot["y"])).unwrap();
        }
        let count = points.len();
        let call = label("调用序号");
        let (first, middle, last) = if count == 1 {
            ("".to_owned(), format!("{call} 1"), String::new())
        } else {
            ("1".into(), call, count.to_string())
        };
        write!(output,r#"</svg><div class="speed-tooltip" aria-hidden="true" hidden><strong></strong><span></span></div></div><div class="speed-call-axis"><span>{first}</span><span>{middle}</span><span>{last}</span></div></section>"#).unwrap();
    }
    let mut headers = vec![
        label("调用序号"),
        label("完成时间"),
        label("输出 Token"),
        "token/s".into(),
        format!("{} (ms)", label("首 Token 等待")),
    ];
    if auto {
        headers.insert(2, label("实际模型"));
    }
    let rows = points
        .iter()
        .enumerate()
        .rev()
        .map(|(index, point)| {
            let mut row = vec![
                (index + 1).to_string(),
                esc(field(&point["display_time"])),
                fmt(&point["output_tokens"]),
                fmt(&point["tokens_per_second"]),
                fmt(&point["ttft_ms"]),
            ];
            if auto {
                row.insert(2, source(point));
            }
            row
        })
        .collect();
    write!(output,r#"<details class="speed-details"><summary>{} · {}</summary><div class="speed-rows">{}</div></details>"#,
        label("逐次调用数据"),points.len(),table(headers,rows,&[],&label(NO_SERIES))).unwrap();
    json!(output)
}
