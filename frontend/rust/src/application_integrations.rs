use crate::{encode_path_segment, escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const TITLE: &str = "应用统一接入";
const INTRO: &str = "节点遥测由 VOS App 内置组件自动上报；应用登记已批准的执行器并定时心跳，停止请求经原生退出及权重卸载核验后释放预约。";
const EMPTY: &str = "尚无应用启用统一生命周期协议；已有应用继续使用原自动绑定契约。";
const START_NOTICE: &str = "先申请批准预算，再调用应用启动 API；停止确认前保留资源预约。";
const UNCONFIRMED: &str = "启动结果待核实，已请求停止并保留预约。";
const INVALID_INPUT: &str = "请输入有效的计算输入 JSON。";
const LABELS: &[&str] = &[
    TITLE,
    INTRO,
    EMPTY,
    START_NOTICE,
    UNCONFIRMED,
    INVALID_INPUT,
    "刷新",
    "心跳新鲜",
    "心跳已过期",
    "应用心跳",
    "执行器",
    "节点",
    "批准预算",
    "状态",
    "计算控制",
    "配置就绪",
    "暂不可执行",
    "应用自行控制",
    "已注册停止接口",
    "启动计算",
    "等待原生停止核验",
    "停止并卸载",
    "取消",
    "模型或计算名称",
    "计算输入 JSON",
    "计算已启动",
];

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn refresh(state: &mut Value, effects: &mut Vec<Value>) {
    if state["refreshing"] != true {
        state["refreshing"] = json!(true);
        effects.push(json!({"kind":"request","path":"integrations","event":{"type":"loaded"}}));
    }
}

fn submit(state: &mut Value, effects: &mut Vec<Value>, path: String, body: Value, event: &str) {
    if state["busy"] != true {
        state["busy"] = json!(true);
        state["error"] = Value::Null;
        state["error_key"] = Value::Null;
        effects.push(json!({"kind":"request","path":path,"method":"POST","body":body,"event":{"type":event}}));
    }
}

fn eligible(application: &Value, executor: &Value) -> bool {
    application["fresh"] == true
        && executor["approval_current"] == true
        && executor["node"]["fresh"] == true
        && array(&application["controls"]).iter().any(|control| {
            control["executor_id"] == executor["definition"]["id"]
                && !field(&control["start_url"]).is_empty()
        })
}

fn find_target<'a>(items: &'a Value, key: &str) -> Option<(&'a Value, &'a Value)> {
    let [app, executor] = serde_json::from_str::<[String; 2]>(key).ok()?;
    let app = array(items).iter().find(|item| item["app_id"] == app)?;
    let executor = array(&app["executors"])
        .iter()
        .find(|item| item["definition"]["id"] == executor)?;
    eligible(app, executor).then_some((app, executor))
}

fn start_payload(form: &Value) -> Result<Value, serde_json::Error> {
    let input: Value = serde_json::from_str(field(&form["input"]))?;
    Ok(
        json!({"app_id":form["app_id"],"input":input,"idempotency_key":form["key"],
        "request":{"executor_id":form["executor"]["id"],
            "upstream_url":form["executor"]["upstream_urls"][0],"model_id":form["model_id"],
            "execution_token":form["execution_token"]}}),
    )
}

fn target_allowed(
    items: &Value,
    list: &str,
    key: &str,
    id: &str,
    unavailable: impl Fn(&Value) -> bool,
) -> bool {
    !id.is_empty()
        && array(items).iter().any(|app| {
            array(&app[list])
                .iter()
                .any(|entry| entry[key] == id && !unavailable(entry))
        })
}

pub(crate) fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let mut state = input["state"].clone();
    if !state.is_object() {
        state = json!({});
    }
    let event = &input["event"];
    let value = &event["value"];
    let mut effects = Vec::new();
    match field(&event["type"]) {
        "labels" => return json!(LABELS),
        "load" | "poll" | "refresh" => refresh(&mut state, &mut effects),
        "loaded" => {
            state["refreshing"] = json!(false);
            if event["ok"] == true {
                state["items"] = value["items"].clone();
                if state["form"].is_null() {
                    state["error"] = Value::Null;
                }
            } else if state["form"].is_null() {
                state["error"] = event["message"].clone();
            }
        }
        "open" if state["busy"] != true && find_target(&state["items"], field(value)).is_some() => {
            effects.push(json!({"kind":"notify","name":"start-tokens","value":value}));
        }
        "tokens" if state["busy"] != true => {
            if let Some((app, exec)) = find_target(&state["items"], field(&value["target"])) {
                state["form"] = json!({"app_id":app["app_id"],"executor":exec["definition"],"model_id":"",
                    "input":"{}","key":value["key"],"execution_token":value["execution_token"]});
                state["error"] = Value::Null;
                state["error_key"] = Value::Null;
            }
        }
        "model" if !state["form"].is_null() => state["form"]["model_id"] = value.clone(),
        "input" if !state["form"].is_null() => state["form"]["input"] = value.clone(),
        "close" if state["busy"] != true => {
            state["form"] = Value::Null;
            state["error"] = Value::Null;
            state["error_key"] = Value::Null;
        }
        "start" if !state["form"].is_null() && state["busy"] != true => {
            match start_payload(&state["form"]) {
                Ok(payload) => submit(
                    &mut state,
                    &mut effects,
                    "integrations/executions".into(),
                    payload,
                    "started",
                ),
                Err(_) => {
                    state["error"] = Value::Null;
                    state["error_key"] = json!(INVALID_INPUT);
                }
            }
        }
        "stop"
            if target_allowed(
                &state["items"],
                "executions",
                "permit_id",
                field(value),
                |entry| entry["stop_requested"] == true,
            ) =>
        {
            submit(
                &mut state,
                &mut effects,
                format!("permits/{}/stop", encode_path_segment(field(value))),
                json!({}),
                "changed",
            );
        }
        "cancel"
            if target_allowed(&state["items"], "tasks", "task_id", field(value), |entry| {
                entry["status"] == "cancelling"
            }) =>
        {
            submit(
                &mut state,
                &mut effects,
                format!("tasks/{}/cancel", encode_path_segment(field(value))),
                json!({}),
                "changed",
            );
        }
        "started" | "changed" => {
            state["busy"] = json!(false);
            if event["ok"] != true {
                state["error"] = event["message"].clone();
            } else {
                if event["type"] == "started" {
                    state["notice"] = json!(if value["phase"] == "running" {
                        "计算已启动"
                    } else {
                        UNCONFIRMED
                    });
                    state["form"] = Value::Null;
                }
                refresh(&mut state, &mut effects);
            }
        }
        _ => {}
    }
    let html = render(&state, &input["labels"]);
    json!({"html":html,"state":state,"effects":effects})
}

fn render(state: &Value, labels: &Value) -> String {
    let label = |key: &str| escape_markup(labels[key].as_str().unwrap_or(key));
    let text = |value: &Value| {
        if value.is_number() {
            value.to_string()
        } else {
            escape_markup(field(value))
        }
    };
    let waiting = |value: bool| if value { " disabled" } else { "" };
    let busy = state["busy"] == true;
    let error = if state["error_key"].is_string() {
        label(field(&state["error_key"]))
    } else {
        text(&state["error"])
    };
    let mut html = format!(
        r#"<section class="panel integrations"><div class="section-head"><h2>{}</h2><button type="button" class="quiet" data-action="refresh" data-focus="refresh">{}</button></div><p>{}</p>"#,
        label(TITLE),
        label("刷新"),
        label(INTRO)
    );
    if !error.is_empty() && state["form"].is_null() {
        write!(html, r#"<p role="alert">{error}</p>"#).unwrap();
    }
    if let Some(notice) = state["notice"].as_str() {
        write!(html, r#"<p role="status">{}</p>"#, label(notice)).unwrap();
    }
    let items = array(&state["items"]);
    if items.is_empty() && state["notice"].is_null() {
        write!(html, "<p>{}</p>", label(EMPTY)).unwrap();
    }
    for item in items {
        let freshness = if item["fresh"] == true {
            "心跳新鲜"
        } else {
            "心跳已过期"
        };
        write!(html,r#"<article><h3>{} · {} · r{}</h3><p>{}：{}</p><div class="table-scroll"><table><thead><tr>"#,
            text(&item["app_id"]),label(freshness),text(&item["revision"]),label("应用心跳"),text(&item["heartbeat"])).unwrap();
        for column in ["执行器", "节点", "批准预算", "状态", "计算控制"] {
            write!(html, "<th>{}</th>", label(column)).unwrap();
        }
        html.push_str("</tr></thead><tbody>");
        for exec in array(&item["executors"]) {
            let def = &exec["definition"];
            let r = &def["resources"];
            let node = &exec["node"];
            let ready = exec["approval_current"] == true
                && node["fresh"] == true
                && node["draining"] != true
                && node["management_enabled"] == true;
            write!(
                html,
                "<tr><td>{}</td><td>{}</td><td>{} mCPU / {} MiB / {} GPU</td><td>{}</td><td>",
                text(&def["id"]),
                text(&def["node_id"]),
                text(&r["cpu_millicores"]),
                text(&r["memory_mib"]),
                text(&r["gpu_slots"]),
                label(if ready {
                    "配置就绪"
                } else {
                    "暂不可执行"
                })
            )
            .unwrap();
            let controls = array(&item["controls"]);
            let controlled = controls
                .iter()
                .any(|control| control["executor_id"] == def["id"]);
            let startable = controls.iter().any(|control| {
                control["executor_id"] == def["id"] && !field(&control["start_url"]).is_empty()
            });
            write!(
                html,
                "<span>{}</span>",
                label(if controlled {
                    "已注册停止接口"
                } else {
                    "应用自行控制"
                })
            )
            .unwrap();
            if startable {
                let key = escape_markup(&json!([item["app_id"], def["id"]]).to_string());
                write!(html,r#"<button class="quiet" data-action="open" data-value="{key}" data-focus="start:{key}"{}>{}</button>"#,
                    waiting(busy||!eligible(item,exec)),label("启动计算")).unwrap();
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table></div>");
        for execution in array(&item["executions"]) {
            let id = text(&execution["permit_id"]);
            let stopped = execution["stop_requested"] == true;
            let phase = if execution["controlled"] == true {
                format!(" · {}", text(&execution["control_phase"]))
            } else {
                String::new()
            };
            write!(html,r#"<div class="section-head"><code>{} · {}{phase}</code><button class="quiet" data-action="stop" data-value="{id}" data-focus="stop:{id}"{}>{}</button></div>"#,
                text(&execution["model_id"]),text(&execution["state"]),waiting(busy||stopped),
                label(if stopped {"等待原生停止核验"}else{"停止并卸载"})).unwrap();
        }
        for task in array(&item["tasks"]) {
            let id = text(&task["task_id"]);
            let cancelled = task["status"] == "cancelling";
            write!(html,r#"<div class="section-head"><code>{} · {}</code><button class="quiet" data-action="cancel" data-value="{id}" data-focus="cancel:{id}"{}>{}</button></div>"#,
                text(&task["executor_id"]),text(&task["status"]),waiting(busy||cancelled),
                label(if cancelled {"等待原生停止核验"}else{"取消"})).unwrap();
        }
        html.push_str("</article>");
    }
    if !state["form"].is_null() {
        let form = &state["form"];
        let title = label("启动计算");
        write!(html,r#"<div class="control-backdrop" data-action="close" data-self><section class="control-dialog" role="dialog" aria-modal="true" aria-label="{title}"><h3>{title}</h3>"#).unwrap();
        if !error.is_empty() {
            write!(html, r#"<p role="alert">{error}</p>"#).unwrap();
        }
        write!(html,r#"<p>{} · {}</p><label>{}<input data-action="model" data-event="input" data-focus="model" maxlength="512" value="{}"></label><label>{}<textarea data-action="input" data-event="input" data-focus="input" rows="8" spellcheck="false">{}</textarea></label><p>{}</p><div class="section-head"><button class="quiet" data-action="close"{}>{}</button><button data-action="start"{}>{title}</button></div></section></div>"#,
            text(&form["app_id"]),text(&form["executor"]["id"]),label("模型或计算名称"),text(&form["model_id"]),
            label("计算输入 JSON"),text(&form["input"]),label(START_NOTICE),waiting(busy),label("取消"),waiting(busy)).unwrap();
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dispatch(state: &Value, event: Value) -> Value {
        update(json!({"state":state,"event":event}).to_string().as_bytes())
    }

    #[test]
    fn starts_only_an_approved_executor_and_keeps_unconfirmed_reservations_visible() {
        let start = dispatch(&Value::Null, json!({"type":"load"}));
        assert_eq!(start["effects"][0]["path"], "integrations");
        let catalog = json!({"items":[{"app_id":"fixture<&","fresh":true,
            "executors":[{"definition":{"id":"native","upstream_urls":["http://internal.test/v1"]},
                "approval_current":true,"node":{"fresh":true}}],
            "controls":[{"executor_id":"native","start_url":"http://internal.test/start"}],
            "executions":[{"permit_id":"native/permit","state":"active","stop_requested":true}],
            "tasks":[{"task_id":"queued","status":"queued"}]
        }]});
        let current = dispatch(
            &start["state"],
            json!({"type":"loaded","ok":true,"value":catalog}),
        );
        assert!(field(&current["html"]).contains("fixture&lt;&amp;"));
        let key = r#"["fixture<&","native"]"#;
        let open = dispatch(&current["state"], json!({"type":"open","value":key}));
        assert_eq!(open["effects"][0]["name"], "start-tokens");
        let form = dispatch(
            &open["state"],
            json!({"type":"tokens","value":{
            "target":key,"key":"fixture-idem","execution_token":"fixture-secret"}}),
        );
        assert!(!field(&form["html"]).contains("fixture-secret"));
        let rejected = dispatch(
            &form["state"],
            json!({"type":"stop","value":"native/permit"}),
        );
        assert_eq!(rejected["effects"], json!([]));
        let confirm = dispatch(&form["state"], json!({"type":"start"}));
        let request = &confirm["effects"][0];
        assert_eq!(request["path"], "integrations/executions");
        assert_eq!(
            request["body"]["request"]["upstream_url"],
            "http://internal.test/v1"
        );
        assert_eq!(request["body"]["idempotency_key"], "fixture-idem");
        let received = dispatch(
            &confirm["state"],
            json!({"type":"started","ok":true,"value":{"phase":"stop_pending"}}),
        );
        assert!(field(&received["html"]).contains(UNCONFIRMED));
        assert_eq!(received["state"]["form"], Value::Null);
    }
}
