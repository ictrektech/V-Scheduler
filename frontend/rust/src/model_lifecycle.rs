use crate::{escape_markup, field, first_nonempty};
use serde_json::{Value, json};
use std::fmt::Write;

const RESIDENCY: &str = "/api/v1/model-residency";
const DESCRIPTION: &str = "关联权重、推理服务、网关模型与调度绑定；实际资源在调用时检查。";
const LINK_SERVICE: &str =
    "在推理服务中关联仓库模型，并将该服务注册到统一网关。下载完成不会自动部署外部推理后端。";
const RESIDENCY_DESCRIPTION: &str = "QA、Embedding、Rerank 可同时驻留。空闲时保留已确认的模型内存，调用前重新申请完整计算预算；资源不足时按空闲先后卸载，到期仍确认卸载。";
const LABELS: &[&str] = &[
    "模型接入状态",
    "刷新",
    DESCRIPTION,
    "权重下载",
    "个文件",
    "READY 仅表示所选范围完成",
    LINK_SERVICE,
    "推理服务",
    "接入就绪",
    "接入未就绪",
    "模型已加载",
    "模型未加载",
    "执行位置",
    "最近一次测试",
    "尚未测试",
    "暂无本地模型",
    "上游模型",
    "权重由上游管理",
    "未关联本地权重",
    "模型驻留与卸载",
    RESIDENCY_DESCRIPTION,
    "空闲保留秒数（0 为每次卸载）",
    "保存",
    "驻留模型",
    "当前没有空闲驻留模型",
    "本机 VOS",
    "上游主机",
    "执行位置未确认",
    "测试通过",
    "网络不可达",
    "请求超时",
    "测试未通过",
];
const PHASES: &[(&str, &str)] = &[
    ("PENDING", "等待下载"),
    ("DOWNLOADING", "正在下载"),
    ("VERIFYING", "正在校验"),
    ("READY", "下载完成"),
    ("FAILED", "下载失败"),
];
const STATES: &[(&str, &str)] = &[
    ("healthy", "服务可用"),
    ("unavailable", "服务不可达"),
    ("paused", "路由已暂停"),
    ("undiscovered", "尚未发现模型"),
    ("auth_failed", "鉴权失败"),
    ("discovery_failed", "发现失败"),
    ("no_models", "尚未发现模型"),
    ("full", "服务满载"),
    ("circuit_open", "路由已熔断"),
    ("lease_expired", "注册已过期"),
];
const BLOCKERS: &[(&str, &str)] = &[
    ("EXECUTION_NODE_UNAVAILABLE", "执行节点尚未就绪"),
    ("GATEWAY_MODEL_NOT_DISCOVERED", "网关尚未发现该服务模型"),
    ("NO_LINKED_GATEWAY_SERVICE", "未关联可发现的推理服务"),
    ("UPSTREAM_UNAVAILABLE", "推理后端不可达"),
    ("ROUTING_PAUSED", "路由已暂停"),
    ("WEIGHTS_NOT_READY", "权重尚未就绪"),
    ("SCHEDULER_BINDING_PENDING", "调度绑定尚未就绪"),
];

fn meaning<'a>(labels: &[(&str, &'a str)], value: &'a Value) -> &'a str {
    let key = field(value);
    labels
        .iter()
        .find_map(|(code, label)| (*code == key).then_some(*label))
        .unwrap_or(key)
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>) {
    if state["busy"] != true {
        state["busy"] = json!(true);
        effects.push(json!({"kind":"requests","requests":[
            {"path":"/api/v1/model-lifecycle"},{"path":RESIDENCY},
            {"path":"/api/v1/upstreams"},{"path":"/api/v1/auth/me","optional":true}
        ],"event":{"type":"loaded"}}));
    }
}

pub(crate) fn update(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let event = &input["event"];
    let mut state = input["state"].clone();
    if state.is_null() {
        state = json!({"seconds":60});
    }
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => {
            return json!(
                LABELS
                    .iter()
                    .copied()
                    .chain(
                        PHASES
                            .iter()
                            .chain(STATES)
                            .chain(BLOCKERS)
                            .map(|(_, label)| *label)
                    )
                    .collect::<Vec<_>>()
            );
        }
        "load" | "poll" | "refresh" => refresh(&mut state, &mut effects),
        "loaded" => {
            state["busy"] = json!(false);
            state["error"] = event["message"].clone();
            if event["ok"] == true {
                state["lifecycle"] = event["value"][0].clone();
                state["policy"] = event["value"][1].clone();
                if state["editing"] != true {
                    state["seconds"] = state["policy"]["idle_seconds"].clone();
                }
            }
        }
        "edit" => {
            state["editing"] = json!(true);
            state["seconds"] = event["value"].clone();
        }
        "save" if state["busy"] != true => {
            if let Some(seconds) = state["seconds"]
                .as_f64()
                .filter(|seconds| (0.0..=600.0).contains(seconds) && seconds.fract() == 0.0)
            {
                state["busy"] = json!(true);
                effects.push(json!({"kind":"request","method":"PUT","path":RESIDENCY,
                    "body":{"idle_seconds":seconds as u64},"event":{"type":"saved","seconds":state["seconds"]}}));
            }
        }
        "saved" => {
            state["busy"] = json!(false);
            if event["ok"] == true {
                if state["seconds"] == event["seconds"] {
                    state["editing"] = json!(false);
                }
                refresh(&mut state, &mut effects);
            } else {
                state["error"] = event["message"].clone();
            }
        }
        _ => {}
    }
    let html = render(&state, &input["labels"], &input["context"]);
    json!({"state":state,"effects":effects,"html":html})
}

fn evidence(html: &mut String, model: &Value, context: &Value, label: impl Fn(&str) -> String) {
    let upstream = field(&model["upstream_id"]);
    let name = field(&model["native_model"]);
    let location = &context["locations"][upstream];
    let result_key = json!([upstream, name]).to_string();
    let result = &context["tests"][&result_key];
    write!(html,"<p><strong>{}</strong> · {} <code>{}</code></p><p><strong>{}</strong> · {} {} <code>{}</code></p>",
        label("执行位置"), label(location["label"].as_str().unwrap_or("执行位置未确认")),
        escape_markup(field(&location["host"])), label("最近一次测试"),
        label(result["label"].as_str().unwrap_or("尚未测试")), escape_markup(field(&result["time"])),
        escape_markup(field(&result["host"]))).unwrap();
}

fn render(state: &Value, labels: &Value, context: &Value) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let text = |value: &Value| escape_markup(field(value));
    let disabled = if state["busy"] == true {
        " disabled"
    } else {
        ""
    };
    let mut html = format!(
        r#"<section class="panel lifecycle"><div class="section-head"><h2>{}</h2><button type="button" class="quiet" data-action="refresh" data-focus="refresh"{disabled}>{}</button></div><p>{}</p>"#,
        label("模型接入状态"),
        label("刷新"),
        label(DESCRIPTION)
    );
    if !field(&state["error"]).is_empty() {
        write!(
            html,
            r#"<p class="error" role="alert">{}</p>"#,
            text(&state["error"])
        )
        .unwrap();
    }
    let items = rows(&state["lifecycle"]["items"]);
    for item in items {
        let download = &item["download"];
        let weight = if download.is_null() {
            text(&item["weight_state"])
        } else {
            label(meaning(PHASES, &download["phase"]))
        };
        let progress = download["progress"]
            .as_f64()
            .map_or_else(String::new, |value| {
                format!("{:.0}%", (100.0 * value.clamp(0.0, 1.0)).round())
            });
        write!(
            html,
            "<article><h3>{}</h3><code>{}</code><p><strong>{}</strong> · {weight} {progress}</p>",
            escape_markup(first_nonempty(&item["name"], &item["model_id"])),
            text(&item["model_id"]),
            label("权重下载")
        )
        .unwrap();
        let count = rows(&item["selected_files"]).len();
        if count > 0 {
            write!(
                html,
                "<p>{count} {} · {}</p>",
                label("个文件"),
                label("READY 仅表示所选范围完成")
            )
            .unwrap();
        }
        let blockers = rows(&item["blockers"]);
        for reason in blockers {
            write!(html, "<p>{}</p>", label(meaning(BLOCKERS, reason))).unwrap();
        }
        if blockers
            .iter()
            .any(|reason| reason == "NO_LINKED_GATEWAY_SERVICE")
        {
            write!(html, "<p>{}</p>", label(LINK_SERVICE)).unwrap();
        }
        for deployment in rows(&item["deployments"]) {
            write!(
                html,
                "<div><strong>{}</strong><p><code>{}</code></p><p><strong>{}</strong> · {} · {}",
                text(&deployment["service_id"]),
                text(&deployment["gateway_model"]),
                label("推理服务"),
                label(meaning(STATES, &deployment["route_state"])),
                label(if deployment["configured_callable"] == true {
                    "接入就绪"
                } else {
                    "接入未就绪"
                })
            )
            .unwrap();
            if let Some(running) = deployment["model_running"].as_bool() {
                write!(
                    html,
                    "<span> · {}</span>",
                    label(if running {
                        "模型已加载"
                    } else {
                        "模型未加载"
                    })
                )
                .unwrap();
            }
            html.push_str("</p>");
            evidence(&mut html, deployment, context, label);
            for reason in rows(&deployment["blockers"]) {
                write!(html, "<p>{}</p>", label(meaning(BLOCKERS, reason))).unwrap();
            }
            html.push_str("</div>");
        }
        html.push_str("</article>");
    }
    if items.is_empty() && disabled.is_empty() {
        write!(html, "<p>{}</p>", label("暂无本地模型")).unwrap();
    }
    html.push_str("</section>");
    let upstream_models = rows(&state["lifecycle"]["upstream_models"]);
    if !upstream_models.is_empty() {
        write!(
            html,
            r#"<section class="panel lifecycle"><h2>{}</h2>"#,
            label("上游模型")
        )
        .unwrap();
        for model in upstream_models {
            write!(html,"<article><h3>{}</h3><code>{}</code><p><strong>{}</strong> · {}</p><p><strong>{}</strong> · {}</p>",
                escape_markup(first_nonempty(&model["name"],&model["gateway_model"])), text(&model["upstream_id"]),
                label("权重下载"), label(if model["weight_source"] == "upstream" { "权重由上游管理" } else { "未关联本地权重" }),
                label("推理服务"), label(meaning(STATES, &model["service_state"]))).unwrap();
            evidence(&mut html, model, context, label);
            html.push_str("</article>");
        }
        html.push_str("</section>");
    }
    let seconds = state["seconds"]
        .as_f64()
        .map_or_else(String::new, |seconds| seconds.to_string());
    write!(html,r#"<section class="panel lifecycle"><h2>{}</h2><p>{}</p><form data-submit="save"><label>{} <input data-action="edit" data-event="input" data-focus="seconds" type="number" min="0" max="600" required value="{seconds}"></label><button type="submit"{disabled}>{}</button></form>"#,
        label("模型驻留与卸载"),label(RESIDENCY_DESCRIPTION),label("空闲保留秒数（0 为每次卸载）"),label("保存")).unwrap();
    let policy = &state["policy"];
    let residents = policy["residents"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| {
            if policy["resident"].is_null() {
                &[]
            } else {
                std::slice::from_ref(&policy["resident"])
            }
        });
    for entry in residents {
        let idle = entry["idle_seconds"]
            .as_u64()
            .map_or_else(String::new, |value| value.to_string());
        write!(
            html,
            "<p>{}: {} / {} · {idle}s</p>",
            label("驻留模型"),
            text(&entry["upstream_id"]),
            text(&entry["model_id"])
        )
        .unwrap();
    }
    if residents.is_empty() && policy["resident"].is_null() {
        write!(html, "<p>{}</p>", label("当前没有空闲驻留模型")).unwrap();
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_preserves_unsaved_residency_and_renders_scoped_inference_evidence() {
        let run = |state: Value, event: Value| {
            let key = json!(["remote", "qwen"]).to_string();
            let context = json!({"locations":{"remote":{"label":"上游主机","host":"fixture:8000"}},
                "tests":{(key):{"label":"测试通过","time":"12:05","host":"fixture:8000"}}});
            update(
                json!({"state":state,"event":event,"context":context})
                    .to_string()
                    .as_bytes(),
            )
        };
        let reply = run(Value::Null, json!({"type":"load"}));
        assert_eq!(reply["effects"][0]["requests"][3]["optional"], true);
        let reply = run(reply["state"].clone(), json!({"type":"edit","value":0}));
        let reply = run(
            reply["state"].clone(),
            json!({"type":"loaded","ok":true,"value":[
                {"items":[{"model_id":"<saved model>","download":{"phase":"READY","progress":1.2},
                  "deployments":[{"upstream_id":"remote","native_model":"qwen","configured_callable":true,
                     "model_running":false}]}]},
                {"idle_seconds":45,"resident":{"upstream_id":"remote","model_id":"qwen","idle_seconds":5}}
            ]}),
        );
        assert_eq!(reply["state"]["seconds"], 0);
        let html = reply["html"].as_str().unwrap();
        for expected in [
            "&lt;saved model&gt;",
            "下载完成 100%",
            "测试通过 12:05",
            "模型未加载",
            "remote / qwen · 5s",
            "上游主机 <code>fixture:8000</code>",
        ] {
            assert!(html.contains(expected), "{expected}");
        }
        let reply = run(reply["state"].clone(), json!({"type":"save"}));
        assert_eq!(reply["effects"][0]["body"]["idle_seconds"], 0);
        let reply = run(reply["state"].clone(), json!({"type":"edit","value":90}));
        let reply = run(
            reply["state"].clone(),
            json!({"type":"saved","ok":true,"seconds":0}),
        );
        assert_eq!(reply["state"]["seconds"], 90);
        assert_eq!(reply["state"]["editing"], true);
        assert_eq!(reply["effects"][0]["event"]["type"], "loaded");
    }
}
