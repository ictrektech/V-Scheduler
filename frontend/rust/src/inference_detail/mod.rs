mod access;
mod files;
mod logs;
mod parameters;
pub(crate) mod metrics;
mod weights;

use crate::{encode_path_segment as enc, escape_markup as esc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

type Labels = fn(&str, &str) -> String;
fn zh(cn: &str, _: &str) -> String {
    esc(cn)
}
fn en(_: &str, en: &str) -> String {
    esc(en)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    deployment: Value,
    access: Value,
    runs: Vec<Value>,
    containers: Vec<Value>,
    run: Value,
    run_steps: Vec<Value>,
    run_logs: Vec<Value>,
    temporal: Value,
    metrics: Value,
    metrics_stale: bool,
    metric_range: String,
    history: metrics::History,
    selection: String,
    pinned_run: bool,
    filter: String,
    modal: String,
    error: String,
    pending: String,
    draft: Value,
    loading: bool,
    log: logs::Log,
    files: files::Files,
    weights: weights::Weights,
}

impl State {
    fn failure(&mut self, event: &Value) {
        if event["status"] == 401 && matches!(field(&event["type"]), "read_result" | "run_result") {
            return;
        }
        self.error = event["message"].as_str().unwrap_or("request_failed").into();
    }
    fn error_markup(&self, html: &mut String, l: Labels) {
        if self.error.is_empty() {
            return;
        }
        let error = if self.error == "proxy_range" {
            l(
                "请输入 62000–62019 的整数端口",
                "Enter an integer port from 62000 to 62019",
            )
        } else if self.error == "weights_required" {
            l(
                "请选择权重文件并填写有效的目标目录",
                "Select weight files and a valid target directory",
            )
        } else if self.error == "file_limit" {
            l(
                "覆盖内容超过大小限制",
                "Override exceeds the content size limit",
            )
        } else if self.error == "request_failed" {
            l("操作失败，请重试", "Operation failed. Please retry.")
        } else {
            esc(&self.error)
        };
        write!(html, r#"<p class="error" role="alert">{error}</p>"#).unwrap();
    }
    fn read(&mut self, base: &str, effects: &mut Vec<Value>) {
        self.loading = true;
        effects.push(json!({"kind":"requests","requests":[{"path":base},{"path":format!("{base}/access"),"optional":true},
           {"path":format!("{base}/runs"),"optional":true},{"path":format!("{base}/containers"),"optional":true},{"path":format!("{base}/metrics?range={}",metrics::current(self)),"optional":true}],
           "event":{"type":"read_result","range":metrics::current(self)}}));
    }

    fn read_run(&self, base: &str, effects: &mut Vec<Value>) {
        let id = enc(&self.selection);
        effects.push(json!({"kind":"requests","requests":[{"path":format!("{base}/runs/{id}")},{"path":format!("{base}/runs/{id}/logs"),"optional":true},
            {"path":format!("{base}/runs/{id}/steps"),"optional":true}],"event":{"type":"run_result","id":self.selection}}));
    }
}

fn values(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}
fn request(path: &str, method: &str, body: Option<Value>, event: Value) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}

fn button(html: &mut String, label: &str, action: &str, value: &str, disabled: bool) {
    let value = esc(value);
    let disabled = if disabled { " disabled" } else { "" };
    write!(html,r#"<button type="button" class="quiet" data-action="{action}" data-value="{value}" data-focus="{action}:{value}"{disabled}>{label}</button>"#).unwrap();
}
fn item(html: &mut String, label: &str, text: &str) {
    let text = if text.is_empty() {
        "–".into()
    } else {
        esc(text)
    };
    write!(html, "<div><dt>{label}</dt><dd>{text}</dd></div>").unwrap();
}
fn formatted(html: &mut String, value: &Value) {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    write!(html, "<pre>{}</pre>", esc(&text)).unwrap();
}
fn heading(html: &mut String, title: &str) {
    write!(
        html,
        r#"<section class="inference-settings-section"><h3>{title}</h3>"#
    )
    .unwrap();
}
fn change(state: &mut State, event: &Value, context: &Value, effects: &mut Vec<Value>) {
    let id = field(&context["id"]);
    if id.is_empty() {
        return;
    }
    let base = format!("deployments/{}", enc(id));
    if access::handle(state, event, &base, effects)
        || logs::handle(state, event, &base, effects)
        || files::handle(state, event, &base, effects)
        || weights::handle(state, event, &base, effects)
        || metrics::handle(state, event, &base, effects)
    {
        return;
    }
    let ok = event["ok"] == true;
    let value = &event["value"];
    match field(&event["type"]) {
        "parameters" if !state.deployment.is_null() => state.modal = "parameters".into(),
        "load" | "refresh" if !state.loading => state.read(&base, effects),
        "poll" if !state.loading && state.pending.is_empty() && state.modal.is_empty() => {
            state.read(&base, effects)
        }
        "read_result" => {
            state.loading = false;
            if ok {
                let first = state.deployment.is_null();
                state.deployment = value[0].clone();
                if first && state.deployment["engine"] == "comfyui" {
                    weights::files_read(&base, effects);
                }
                if state.pending.is_empty() && !value[1].is_null() {
                    state.access = value[1].clone();
                }
                if !value[2].is_null() {
                    state.runs = values(&value[2]["data"]);
                }
                if !value[3].is_null() {
                    state.containers = values(&value[3]["data"]);
                }
                if !state.history.open && event["range"] == metrics::current(state) {
                    state.metrics_stale = value[4].is_null();
                    if !state.metrics_stale {
                        state.metrics = value[4].clone();
                    }
                    if !state.metrics_stale && state.metric_range.is_empty()
                        && state.metrics["active"] == false
                        && state.metrics["supported"] == true
                        && values(&state.metrics["groups"]).is_empty()
                    {
                        state.metric_range = "24h".into();
                        effects.push(request(
                            &format!("{base}/metrics?range=24h"),
                            "GET",
                            None,
                            json!({"type":"metrics_read","range":"24h"}),
                        ));
                    }
                }
                if !state.pinned_run {
                    let latest =
                        crate::inference_deployments::relevant_run(&state.deployment, &state.runs)
                            .map(|run| field(&run["id"]))
                            .unwrap_or_default();
                    if state.selection != latest {
                        state.selection = latest.into();
                        state.run = Value::Null;
                        state.run_logs.clear();
                        state.run_steps.clear();
                    }
                }
                if !state.selection.is_empty() {
                    state.read_run(&base, effects);
                }
            } else {
                state.failure(event);
            }
        }
        "run" => {
            state.selection = field(value).into();
            state.pinned_run = true;
            state.run = Value::Null;
            state.run_logs.clear();
            state.run_steps.clear();
            state.read_run(&base, effects);
        }
        "run_result" if event["id"] == state.selection => {
            if ok {
                state.run = value[0].clone();
                state.run_logs = values(&value[1]["data"]);
                state.run_steps = values(&value[2]["data"]);
                if state.run_steps.is_empty() {
                    state.run_steps = values(&value[0]["steps"]);
                }
            } else {
                state.failure(event);
            }
        }
        "run_filter" => state.filter = field(value).into(),
        "temporal" if !state.selection.is_empty() => {
            state.modal = "temporal".into();
            state.temporal = Value::Null;
            let id = enc(&state.selection);
            effects.push(request(
                &format!("{base}/runs/{id}/temporal"),
                "GET",
                None,
                json!({"type":"temporal_result","id":state.selection}),
            ));
        }
        "temporal_result" if event["id"] == state.selection => {
            if ok {
                state.temporal = value.clone();
            } else {
                state.failure(event);
            }
        }
        "copy" => effects.push(json!({"kind":"copy","text":value,"event":{"type":"copied"}})),
        "close" if state.pending.is_empty() => {
            state.modal.clear();
            state.error.clear();
        }
        "back" => effects.push(json!({"kind":"notify","name":"route","value":"/runs"})),
        _ => {}
    }
}

fn render(state: &State, context: &Value) -> String {
    let l: Labels = if field(&context["locale"]).starts_with("zh") {
        zh
    } else {
        en
    };
    let row = &state.deployment;
    let avatar = crate::icons::model_avatar(field(&row["family"]));
    let version = crate::inference_deployments::version_badge(row);
    let badges = if row.is_null() {
        String::new()
    } else {
        crate::inference_deployments::status_badges(row, l)
    };
    let mut html = format!(
        r#"<section class="section panel inference-detail"><div class="section-title"><div class="deployment-identity">{avatar}<div><h2>{} {version}</h2>{badges}</div></div><div class="deployment-actions">"#,
        esc(row["name"]
            .as_str()
            .unwrap_or_else(|| field(&context["id"])))
    );
    button(&mut html, &l("参数详情", "Parameter details"), "parameters", "", row.is_null());
    button(
        &mut html,
        &l("返回部署列表", "Back to deployments"),
        "back",
        "",
        false,
    );
    button(
        &mut html,
        &l("刷新", "Refresh"),
        "refresh",
        "",
        state.loading,
    );
    button(
        &mut html,
        &l("文件覆盖", "File overrides"),
        "file_overrides",
        "",
        row.is_null(),
    );
    html.push_str("</div></div>");
    if state.modal.is_empty() {
        state.error_markup(&mut html, l);
    }
    if !row.is_null() {
        crate::inference_deployments::diagnostic(&mut html, row, l);
        if matches!(field(&row["state"]), "failed" | "degraded" | "stopped") {
            if let Some(latest) = crate::inference_deployments::relevant_run(row, &state.runs)
                .filter(|run| run["state"] == "failed")
            {
                let reason = field(&latest["error"]).trim();
                if !reason.is_empty() && reason != field(&row["last_error"]).trim() {
                    write!(
                        html,
                        r#"<p class="deploy-reason" data-scroll="latest-run-error:{}"><strong>{}</strong> {}</p>"#,
                        esc(field(&latest["id"])),
                        l("最近运行错误", "Latest run error"),
                        esc(reason)
                    )
                    .unwrap();
                }
                if latest["id"] == state.selection {
                    for step in &state.run_steps {
                        let error = field(&step["error"]).trim();
                        if !error.is_empty()
                            && error != reason
                            && error != field(&row["last_error"]).trim()
                        {
                            write!(
                                html,
                                r#"<p class="deploy-reason" data-scroll="latest-step-error:{}"><strong>{} {}</strong> {}</p>"#,
                                esc(field(&step["id"])),
                                esc(field(&step["title"])),
                                esc(field(&step["node_name"])),
                                esc(error)
                            )
                            .unwrap();
                        }
                    }
                }
            }
        }
        heading(&mut html, &l("运行配置", "Deployment configuration"));
        html.push_str(r#"<dl class="deployment-overview">"#);
        for (key, cn, en) in [
            ("card_name", "模型卡片", "Model card"),
            ("effective_weight_id", "生效权重", "Effective weights"),
            ("inference_engine", "推理引擎", "Inference engine"),
            ("inference_engine_version", "引擎版本", "Engine version"),
            ("effective_hub_source", "权重来源", "Weight source"),
            ("auto_restart_policy", "自动重启策略", "Restart policy"),
            ("auto_restart_phase", "重启阶段", "Restart phase"),
            (
                "auto_restart_last_error",
                "最近重启错误",
                "Last restart error",
            ),
        ] {
            if !field(&row[key]).is_empty() {
                item(&mut html, &l(cn, en), field(&row[key]));
            }
        }
        html.push_str(r#"</dl><ul class="deployment-nodes">"#);
        for node in values(&row["nodes"]) {
            let role = match field(&node["role"]) {
                "head" => l("主节点", "Head node"),
                "worker" => l("工作节点", "Worker"),
                role => esc(role),
            };
            let text = [role, esc(field(&node["name"])), esc(field(&node["host"]))]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            write!(html, "<li>{text}</li>").unwrap();
        }
        html.push_str("</ul></section>");
        access::render(&mut html, state, context, l);
        if row["engine"] == "comfyui" {
            weights::render(&mut html, state, l);
        }
        metrics::render(&mut html, state, l);
        run_history(&mut html, state, l);
        heading(&mut html, &l("推理容器", "Inference containers"));
        html.push_str("<ul>");
        for container in &state.containers {
            write!(
                html,
                "<li><code>{}</code> · {} · <code>{}</code> ",
                esc(field(&container["name"])),
                esc(field(&container["node_name"])),
                esc(field(&container["image"]))
            )
            .unwrap();
            button(
                &mut html,
                &l("查看日志", "View logs"),
                "container_logs",
                field(&container["id"]),
                false,
            );
            html.push_str("</li>");
        }
        html.push_str("</ul></section>");
    }
    match state.modal.as_str() {
        "parameters" => parameters::render(&mut html, row, l),
        "proxy" => access::modal(&mut html, state, l),
        "logs" => logs::render(&mut html, state, l),
        "files" => files::render(&mut html, state, l),
        "weights" => weights::modal(&mut html, state, l),
        "temporal" => {
            write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="Temporal"><header><h3>Temporal</h3>"#).unwrap();
            button(&mut html, &l("关闭", "Close"), "close", "", false);
            html.push_str("</header>");
            state.error_markup(&mut html, l);
            formatted(&mut html, &state.temporal);
            html.push_str("</dialog>");
        }
        _ => {}
    }
    html.push_str("</section>");
    html
}

fn node_log(html: &mut String, step: &Value, log: &Value, l: Labels) {
    let key = format!("log:{}:{}", enc(field(&step["id"])), enc(field(&log["id"])));
    let running = log["running"] == true;
    let status = if running {
        l("实时输出", "Live output")
    } else {
        format!("exit={}", log["exit_code"])
    };
    let open = if running { " open" } else { "" };
    write!(
        html,
        r#"<details data-disclosure="{key}"{open}><summary>{} · {} {} · {status}</summary>"#,
        esc(field(&log["node_name"])),
        l("尝试", "Attempt"),
        log["attempt"]
    )
    .unwrap();
    if running && field(&log["stdout"]).is_empty() && field(&log["stderr"]).is_empty() {
        write!(
            html,
            "<p>{}</p>",
            l(
                "脚本运行中，等待输出…",
                "Script running, waiting for output…"
            )
        )
        .unwrap();
    }
    if log["truncated"] == true {
        write!(
            html,
            "<p>{}</p>",
            l(
                "日志过长，仅显示部分内容",
                "Long output, showing a partial log"
            )
        )
        .unwrap();
    }
    for stream in ["stdout", "stderr"] {
        let text = field(&log[stream]);
        if !text.is_empty() {
            write!(html,r#"<small>{stream}</small><pre class="live-output" data-follow data-scroll="{key}:{stream}">{}</pre>"#,esc(text)).unwrap();
        }
    }
    html.push_str("</details>");
}

#[test]
fn running_node_output_is_visible_and_escaped() {
    let mut html = String::new();
    node_log(
        &mut html,
        &json!({"id":"s"}),
        &json!({"id":"l","running":true,"stdout":"<1>","stderr":"warning","attempt":1}),
        |_, en| en.into(),
    );
    assert!(
        html.contains("Live output")
            && html.contains("&lt;1&gt;")
            && html.contains("warning")
            && !html.contains("exit=")
    );
}

fn run_history(html: &mut String, state: &State, l: Labels) {
    heading(html, &l("运行与步骤", "Runs and steps"));
    write!(
        html,
        r#"<label>{}<select data-action="run_filter" data-focus="run-filter">"#,
        l("运行类型", "Run type")
    )
    .unwrap();
    for (value, cn, en) in [
        ("", "全部", "All"),
        ("start", "启动", "Start"),
        ("stop", "停止", "Stop"),
        ("health", "探活", "Health check"),
    ] {
        let selected = if state.filter == value {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<option value="{value}"{selected}>{}</option>"#,
            l(cn, en)
        )
        .unwrap();
    }
    html.push_str("</select></label><ul>");
    for run in state
        .runs
        .iter()
        .filter(|run| state.filter.is_empty() || run["kind"] == state.filter)
    {
        let id = field(&run["id"]);
        let stamp = esc(field(&run["started_at"]));
        write!(
            html,
            r#"<li><time data-local-date datetime="{stamp}">{stamp}</time> {} · {} "#,
            esc(field(&run["kind"])),
            esc(field(&run["state"]))
        )
        .unwrap();
        button(html, &l("查看步骤", "View steps"), "run", id, false);
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    if !state.run.is_null() {
        let run = &state.run["run"];
        if run["has_temporal"] == true {
            button(
                html,
                &l("Temporal 活动", "Temporal activities"),
                "temporal",
                "",
                false,
            );
        }
        let error = field(&run["error"]).trim();
        if !error.is_empty() {
            write!(
                html,
                r#"<p class="deploy-reason" data-scroll="run-error:{}">{}</p>"#,
                esc(&state.selection),
                esc(error)
            )
            .unwrap();
        }
        if field(&run["summary"]).trim() != error {
            write!(html, "<p>{}</p>", esc(field(&run["summary"]))).unwrap();
        }
        for step in &state.run_steps {
            let error = field(&step["error"]).trim();
            if !error.is_empty() {
                write!(
                    html,
                    r#"<p class="deploy-reason" data-scroll="step-error:{}"><strong>{} {}</strong> {}</p>"#,
                    esc(field(&step["id"])),
                    esc(field(&step["title"])),
                    esc(field(&step["node_name"])),
                    esc(error)
                )
                .unwrap();
            }
            write!(
                html,
                r#"<details data-disclosure="step:{}"><summary>{} · {} · {}</summary>"#,
                esc(field(&step["id"])),
                esc(field(&step["title"])),
                esc(field(&step["node_name"])),
                esc(field(&step["state"]))
            )
            .unwrap();
            if !step["detail"].is_null() {
                formatted(html, &step["detail"]);
            }
            for log in state
                .run_logs
                .iter()
                .filter(|log| log["stage"] == step["stage"])
            {
                node_log(html, step, log, l);
            }
            html.push_str("</details>");
        }
        for section in ["node_data", "global_data"] {
            if !values(&state.run[section]).is_empty() {
                let title = if section == "node_data" {
                    l("节点数据", "Node data")
                } else {
                    l("全局数据", "Global data")
                };
                write!(
                    html,
                    r#"<details data-disclosure="{section}"><summary>{title}</summary>"#
                )
                .unwrap();
                formatted(html, &state.run[section]);
                html.push_str("</details>");
            }
        }
    }
    html.push_str("</section>");
}

pub(crate) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["event"]["type"] == "labels" {
        return json!([]);
    }
    let mut state = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let mut effects = Vec::new();
    change(&mut state, &input["event"], &input["context"], &mut effects);
    let html = render(&state, &input["context"]);
    json!({"html":html,"state":state,"effects":effects})
}

#[test]
fn unavailable_poll_preserves_metrics_until_a_valid_empty_response() {
    let mut state = State::default();
    state.metrics = json!({"groups":[{"name":"CPU"}]});
    let mut event = json!({"type":"read_result","range":metrics::current(&state),"ok":true,
        "value":[{"name":"test"},null,null,null,null]});
    let context = json!({"id":"test","locale":"en"});
    change(&mut state, &event, &context, &mut vec![]);
    assert!(state.metrics_stale);
    assert_eq!(state.metrics["groups"][0]["name"], "CPU");
    event["value"][4] = json!({"groups":[]});
    change(&mut state, &event, &context, &mut vec![]);
    assert!(!state.metrics_stale);
    assert_eq!(state.metrics["groups"], json!([]));
}

#[test]
fn follow_new_failures_until_a_run_is_selected() {
    let mut state = State {
        selection: "old".into(),
        run_steps: vec![json!({"error":"stale"})],
        ..Default::default()
    };
    let context = json!({"id":"d","locale":"en"});
    let read = json!({"type":"read_result","ok":true,"value":[{"id":"d","state":"failed","last_error":"image failure"},null,
        {"data":[{"id":"new","state":"failed","error":"registry denied"}]}]});
    let mut effects = vec![];
    change(&mut state, &read, &context, &mut effects);
    assert_eq!(state.selection, "new");
    assert!(state.run_steps.is_empty());
    let result = json!({"type":"run_result","ok":true,"id":"new","value":[{"run":{"error":"registry denied"}},null,
        {"data":[{"id":"pull","title":"Pull","node_name":"node-1","error":"bad <tag>"}]}]});
    change(&mut state, &result, &context, &mut effects);
    let html = render(&state, &context);
    for key in [
        "deployment-error:d",
        "latest-run-error:new",
        "latest-step-error:pull",
        "run-error:new",
        "step-error:pull",
    ] {
        assert_eq!(html.matches(&format!(r#"data-scroll="{key}""#)).count(), 1);
    }
    let top = html.split("Deployment configuration").next().unwrap();
    for message in [
        "image failure",
        "registry denied",
        "node-1",
        "bad &lt;tag&gt;",
    ] {
        assert!(top.contains(message));
    }
    change(
        &mut state,
        &json!({"type":"run","value":"old"}),
        &context,
        &mut effects,
    );
    change(&mut state, &read, &context, &mut effects);
    change(&mut state, &result, &context, &mut effects);
    assert_eq!(state.selection, "old");
    assert!(state.run_steps.is_empty());
}
