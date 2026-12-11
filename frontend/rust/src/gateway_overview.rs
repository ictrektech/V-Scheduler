use crate::{escape_markup as esc, field, icons::icon};
use serde_json::{Value, json};
use std::{cmp::Ordering, fmt::Write};

const LABELS: &[&str] = &[
    "网关运行中",
    "暂无健康上游",
    "个上游健康",
    "个模型可用",
    "已登录",
    "内网免鉴权模式",
    "VOS 内",
    "局域网调用",
    "同域接入",
    "复制",
    "健康上游",
    "可用模型",
    "累计请求",
    "自",
    "平均延迟",
    "个请求上报",
    "暂无请求",
    "输入 Token",
    "发送给模型",
    "输出 Token",
    "模型生成",
    "总 Token",
    "输入与输出合计",
    "请求数",
    "个失败",
    "全部正常",
    "（自 ",
    "模型",
    "请求",
    "输入",
    "输出",
    "合计",
    "Token 上报",
    "失败",
    "没有符合筛选条件的模型",
    "暂无请求记录",
    "上游",
    "没有符合筛选条件的上游",
    "暂无上游请求记录",
    "用户",
    "暂无用户请求记录",
    "时间",
    "接口",
    "状态",
    "延迟",
    "流式",
    "是",
    "否",
];
fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}
fn count(value: u64) -> String {
    let text = value.to_string();
    let mut output = String::with_capacity(text.len() + text.len() / 3);
    for (index, digit) in text.chars().enumerate() {
        if index != 0 && (text.len() - index) % 3 == 0 {
            output.push(',');
        }
        output.push(digit);
    }
    output
}
fn timestamp(value: &Value) -> String {
    field(value)
        .chars()
        .skip(5)
        .take(11)
        .map(|c| if c == 'T' { ' ' } else { c })
        .collect()
}
fn latency(value: &Value) -> String {
    format!("{} ms", value.as_f64().unwrap_or(0.0))
}
fn token(row: &Value, key: &str) -> String {
    if number(&row["usage_requests"]) > 0 {
        count(number(&row[key]))
    } else {
        "—".into()
    }
}
fn tag(class: &str, content: &str) -> String {
    format!(r#"<span class="{class}">{content}</span>"#)
}
fn error_count(row: &Value) -> String {
    let count = number(&row["errors"]);
    if count == 0 {
        "0".into()
    } else {
        tag("pill bad", &count.to_string())
    }
}
pub(super) fn table(
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    right: &[usize],
    empty: &str,
) -> String {
    if rows.is_empty() {
        return format!(r#"<div class="empty">{empty}</div>"#);
    }
    let mut html = String::from(r#"<div class="table-wrap"><table><thead><tr>"#);
    for (index, heading) in headers.iter().enumerate() {
        let class = if right.contains(&index) {
            r#" class="num""#
        } else {
            ""
        };
        write!(html, "<th{class}>{heading}</th>").unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    for row in rows {
        html.push_str("<tr>");
        for (index, cell) in row.iter().enumerate() {
            let class = if right.contains(&index) {
                r#" class="num""#
            } else {
                ""
            };
            write!(html, "<td{class}>{cell}</td>").unwrap();
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div>");
    html
}
fn sorted<'a>(
    rows: &'a Value,
    query: &str,
    metric: &str,
    name: impl Fn(&'a str, &'a Value) -> &'a str,
) -> Vec<(&'a str, &'a Value)> {
    let mut rows: Vec<_> = rows
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.iter())
        .map(|(key, value)| (key.as_str(), value))
        .filter(|(key, value)| {
            query.is_empty()
                || format!("{key} {}", name(key, value))
                    .to_lowercase()
                    .contains(query)
        })
        .collect();
    rows.sort_by(|(left, a), (right, b)| {
        let order = if metric == "name" {
            Ordering::Equal
        } else {
            number(&b[metric]).cmp(&number(&a[metric]))
        };
        order
            .then_with(|| left.to_lowercase().cmp(&right.to_lowercase()))
            .then_with(|| left.cmp(right))
    });
    rows
}
fn model_name<'a>(models: &'a Value, id: &'a str, upstream: Option<&str>) -> &'a str {
    models
        .as_array()
        .into_iter()
        .flatten()
        .find(|model| {
            (model["qualified"] == id || model["id"] == id)
                && upstream.is_none_or(|upstream| model["upstream_id"] == upstream)
        })
        .and_then(|model| model["name"].as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(id)
}
pub(crate) fn render(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["operation"] == "labels" {
        return json!(LABELS);
    }
    let labels = &input["labels"];
    let l = |key: &str| esc(labels[key].as_str().unwrap_or(key));
    let status = &input["status"];
    let usage = &input["usage"];
    let totals = &usage["totals"];
    let models = &input["models"];
    let query = field(&input["query"]);
    let sort = field(&input["sort"]);
    let healthy = number(&status["upstreams_healthy"]);
    let total_upstreams = number(&status["upstreams_total"]);
    let model_count = number(&status["models"]);
    let mode = if healthy > 0 { "ok" } else { "bad" };
    let title = if healthy > 0 {
        l("网关运行中")
    } else {
        l("暂无健康上游")
    };
    let user = field(&status["user"]);
    let user = if user.is_empty() {
        l("内网免鉴权模式")
    } else {
        format!("{} {}", l("已登录"), esc(user))
    };
    let mut hero = format!(
        r#"<h2><span class="dot {mode}"></span>{title}</h2><div class="hero-sub">{healthy}/{total_upstreams} {} · {model_count} {} · {user}</div><div class="hero-endpoints">"#,
        l("个上游健康"),
        l("个模型可用")
    );
    for (key, name) in [
        ("internal", "VOS 内"),
        ("lan", "局域网调用"),
        ("same_origin", "同域接入"),
    ] {
        let address = field(&input["addresses"][key]);
        if !address.is_empty() {
            let address = esc(address);
            let label = l("复制");
            write!(hero,r#"<span class="endpoint-chip">{} · {address}<button type="button" class="copy" title="{label}" aria-label="{label}" data-url="{address}">{}</button></span>"#,l(name),icon("copy")).unwrap();
        }
    }
    hero.push_str("</div>");
    let mut stats = String::new();
    for (name, value, label) in [
        (
            "server",
            format!(r#"{healthy}<span class="unit">/{total_upstreams}</span>"#),
            l("健康上游"),
        ),
        ("layers", model_count.to_string(), l("可用模型")),
        (
            "activity",
            number(&status["requests_total"]).to_string(),
            format!(
                r#"{}<div class="hint" style="margin-top:2px">{} {}</div>"#,
                l("累计请求"),
                l("自"),
                esc(&timestamp(&status["usage_since"]))
            ),
        ),
        ("clock", latency(&totals["latency_ms_avg"]), l("平均延迟")),
    ] {
        write!(stats,r#"<div class="stat"><div class="stat-icon">{}</div><div><div class="num">{value}</div><div class="label">{label}</div></div></div>"#,icon(name)).unwrap();
    }
    let requests = number(&totals["requests"]);
    let since = timestamp(&usage["since"]);
    let since_text = if since.is_empty() {
        String::new()
    } else {
        format!("{}{}）", field(&labels["（自 "]), since)
    };
    let mut coverage = if requests == 0 {
        labels["暂无请求"].as_str().unwrap_or("暂无请求").to_owned()
    } else {
        format!(
            "{}/{} {} Token",
            number(&totals["usage_requests"]),
            requests,
            labels["个请求上报"].as_str().unwrap_or("个请求上报")
        )
    };
    if !since.is_empty() {
        write!(
            coverage,
            " · {} {since}",
            labels["自"].as_str().unwrap_or("自")
        )
        .unwrap();
    }
    let mut summary = String::new();
    let errors = number(&totals["errors"]);
    for (label, value, hint) in [
        (
            l("输入 Token"),
            token(totals, "input_tokens"),
            l("发送给模型"),
        ),
        (
            l("输出 Token"),
            token(totals, "output_tokens"),
            l("模型生成"),
        ),
        (
            l("总 Token"),
            token(totals, "total_tokens"),
            l("输入与输出合计"),
        ),
        (
            l("请求数"),
            count(requests),
            if errors == 0 {
                l("全部正常")
            } else {
                format!("{errors} {}", l("个失败"))
            },
        ),
    ] {
        write!(summary,r#"<div class="usage-kpi"><div class="usage-kpi-label">{label}</div><div class="usage-kpi-value">{value}</div><div class="usage-kpi-hint">{hint}</div></div>"#).unwrap();
    }
    let counters = |value: &Value| {
        vec![
            number(&value["requests"]).to_string(),
            token(value, "input_tokens"),
            token(value, "output_tokens"),
            token(value, "total_tokens"),
            format!(
                "{}/{}",
                number(&value["usage_requests"]),
                number(&value["requests"])
            ),
            error_count(value),
        ]
    };
    let per_model = table(
        [
            "模型",
            "请求",
            "输入",
            "输出",
            "合计",
            "Token 上报",
            "失败",
            "平均延迟",
        ]
        .map(l)
        .to_vec(),
        sorted(&usage["per_model"], query, sort, |key, _| {
            model_name(models, key, None)
        })
        .into_iter()
        .map(|(key, value)| {
            let mut row = vec![tag("mono", &esc(model_name(models, key, None)))];
            row.extend(counters(value));
            row.push(latency(&value["latency_ms_avg"]));
            row
        })
        .collect(),
        &[1, 2, 3, 4, 5, 6, 7],
        &l(if query.is_empty() {
            "暂无请求记录"
        } else {
            "没有符合筛选条件的模型"
        }),
    );
    let per_upstream = table(
        ["上游", "请求", "输入", "输出", "合计", "Token 上报", "失败"]
            .map(l)
            .to_vec(),
        sorted(&usage["per_upstream"], query, sort, |_, value| {
            field(&value["name"])
        })
        .into_iter()
        .map(|(key, value)| {
            let name = value["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(key);
            let mut row = vec![format!(
                r#"{}<div class="hint mono">{}</div>"#,
                esc(name),
                esc(key)
            )];
            row.extend(counters(value));
            row
        })
        .collect(),
        &[1, 2, 3, 4, 5, 6],
        &l(if query.is_empty() {
            "暂无上游请求记录"
        } else {
            "没有符合筛选条件的上游"
        }),
    );
    let per_user = table(
        ["用户", "请求", "失败", "平均延迟"].map(l).to_vec(),
        usage["per_user"]
            .as_object()
            .into_iter()
            .flat_map(|users| users.iter())
            .map(|(user, value)| {
                vec![
                    tag("pill kind", &esc(user)),
                    number(&value["requests"]).to_string(),
                    error_count(value),
                    latency(&value["latency_ms_avg"]),
                ]
            })
            .collect(),
        &[1, 2, 3],
        &l("暂无用户请求记录"),
    );
    let recent = table(
        [
            "时间", "用户", "模型", "上游", "接口", "输入", "输出", "状态", "延迟", "流式",
        ]
        .map(l)
        .to_vec(),
        usage["recent"]
            .as_array()
            .into_iter()
            .flatten()
            .take(30)
            .map(|row| {
                let token = |key| {
                    if row["usage_reported"] == true {
                        count(number(&row[key]))
                    } else {
                        "—".into()
                    }
                };
                let status = number(&row["status"]);
                vec![
                    tag("mono", &esc(&timestamp(&row["time"]))),
                    tag("pill kind", &esc(field(&row["user"]))),
                    tag(
                        "mono",
                        &esc(model_name(
                            models,
                            field(&row["model"]),
                            row["upstream_id"].as_str(),
                        )),
                    ),
                    esc(field(&row["upstream_name"])),
                    esc(field(&row["endpoint"])),
                    token("input_tokens"),
                    token("output_tokens"),
                    tag(
                        if status < 400 { "pill ok" } else { "pill bad" },
                        &status.to_string(),
                    ),
                    latency(&row["latency_ms"]),
                    l(if row["stream"] == true { "是" } else { "否" }),
                ]
            })
            .collect(),
        &[5, 6, 8],
        &l("暂无请求记录"),
    );
    json!({"hero":hero,"stats":stats,"coverage":coverage,"since":since_text,"summary":summary,
        "per_model":per_model,"per_upstream":per_upstream,"per_user":per_user,"recent":recent,
        "period":usage["period"].as_str().unwrap_or_else(||field(&input["period"]))})
}
