use crate::{field, model_options};
use serde_json::{Value, json};
use std::collections::HashMap;

fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    field(&input[key]).trim()
}
fn number(input: &Value, key: &str, default: u64) -> Value {
    let raw = field(&input[key]);
    if raw.is_empty() {
        json!(default)
    } else if raw.trim().is_empty() {
        json!(0)
    } else {
        raw.trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| {
                if value.fract() == 0.0 && value >= i64::MIN as f64 && value < i64::MAX as f64 {
                    json!(value as i64)
                } else {
                    json!(value)
                }
            })
            .unwrap_or_default()
    }
}
fn list(input: &Value) -> Value {
    if input.is_array() {
        return input.clone();
    }
    json!(
        field(input)
            .split(['\n', ',', '，', ' '])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
    )
}
fn with_default<'a>(value: &'a str, default: &'a str) -> &'a str {
    if value.is_empty() { default } else { value }
}
fn copy_trimmed(payload: &mut Value, form: &Value, fields: &[&str]) {
    for key in fields {
        payload[*key] = json!(text(form, key));
    }
}
fn auth(payload: &mut Value, form: &Value) {
    if form["protocol"] == "anthropic" {
        payload["auth_mode"] = form["auth_mode"].clone();
    }
}
fn error(message: &str) -> Value {
    json!({"error":message})
}
fn registration(input: &Value) -> Value {
    let form = &input["form"];
    let validation = model_options::address(field(&form["base_url"]));
    if validation.get("error").is_some() {
        return validation;
    }
    let mut payload = json!({"domains":list(&form["domains"]),"visibility":form["visibility"],"protocol":form["protocol"],
        "api_key":form["api_key"],"heartbeat_timeout_seconds":number(form,"heartbeat_timeout_seconds",90)});
    copy_trimmed(&mut payload, form, &["service_id", "name", "base_url"]);
    auth(&mut payload, form);
    if input["administrator"] == true && form["scheduler"] == "direct" {
        payload["scheduler"] = json!({"mode":"direct"});
    }
    if form["mode"] == "single" {
        payload["model"] = json!(text(form, "model"));
        payload["endpoints"] = list(&form["endpoints"]);
        payload["capabilities"] = list(&form["capabilities"]);
        payload["model_kind"] = json!(with_default(field(&form["model_kind"]), "unknown"));
    }
    json!({"body":payload})
}
fn single_model(form: &Value, input: &Value) -> Result<Value, &'static str> {
    let id = text(form, "test_model");
    if id.is_empty() {
        return Err("请填写模型 ID");
    }
    let draft = &input["single"];
    let found = input["model_choices"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|choice| choice["id"] == id);
    let mut row = json!({"id":id});
    if metadata(&mut row, draft) {
        row["metadata_override"] = json!(true);
    } else if let Some(found) = found {
        row = found.clone();
    }
    let control = text(draft, "reasoning");
    if !control.is_empty() {
        row["reasoning_control"] =
            serde_json::from_str(control).map_err(|_| "推理配置必须为有效的 JSON")?;
        row["metadata_override"] = json!(true);
    }
    Ok(row)
}
fn metadata(row: &mut Value, form: &Value) -> bool {
    let mut entered = false;
    if let Some(kind) = form["kind"].as_str().filter(|kind| !kind.is_empty()) {
        row["kind"] = json!(kind);
        entered = true;
    }
    for key in ["capabilities", "endpoints"] {
        if form[key].as_array().is_some_and(|items| !items.is_empty()) {
            row[key] = form[key].clone();
            entered = true;
        }
    }
    entered
}
fn same_values(left: &Value, right: &Value) -> bool {
    let sorted = |value: &Value| {
        let mut values = value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        values.sort();
        values
    };
    sorted(left) == sorted(right)
}
fn model_rows(input: &Value) -> Value {
    let original: HashMap<_, _> = input["original"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| (field(&entry["id"]), entry))
        .collect();
    json!(input["current"].as_array().into_iter().flatten().map(|entry|{
        let id=field(&entry["id"]);
        let old=original.get(id).copied().unwrap_or(&Value::Null);
        let different=old["metadata_override"]==true||entry["kind"]!=old["kind"]
            ||!same_values(&entry["capabilities"],&old["capabilities"])||!same_values(&entry["endpoints"],&old["endpoints"]);
        json!({"id":id,"kind":entry["kind"],"capabilities":entry["capabilities"],"endpoints":entry["endpoints"],"metadata_override":different,
            "selected":entry["selected"]==true})
    }).collect::<Vec<_>>())
}
fn added_models(rows: &Value) -> Value {
    json!(
        rows.as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["selected"] == true)
            .map(|row| {
                let mut value =
                    json!({"id":row["id"],"metadata_override":row["metadata_override"]==true});
                metadata(&mut value, row);
                value
            })
            .collect::<Vec<_>>()
    )
}
fn upstream(input: &Value) -> Value {
    let form = &input["form"];
    let validation = model_options::address(field(&form["base_url"]));
    if validation.get("error").is_some() {
        return validation;
    }
    let mut payload = json!({
        "kind":with_default(field(&form["kind"]),"manual"),"provider":form["provider"],"visibility":form["visibility"],
        "protocol":form["protocol"],"api_key":form["api_key"],"allow_probe_failure":form["allow_probe_failure"]==true,
    });
    copy_trimmed(&mut payload, form, &["name", "base_url", "test_model"]);
    auth(&mut payload, form);
    if field(&form["id"]).is_empty() {
        payload["domains"] = list(&form["domains"]);
    }
    match field(&form["protocol"]) {
        "paddleocr" => {
            if field(&payload["test_model"]).is_empty() {
                return error("请填写模型 ID");
            }
            payload["models"] = json!([{"id":payload["test_model"]}]);
        }
        "async_task" => {
            let config = &input["async_task"];
            let raw = text(config, "default_input");
            let default = if raw.is_empty() {
                json!({})
            } else {
                let Ok(value) = serde_json::from_str::<Value>(raw) else {
                    return error("默认输入参数必须是有效的 JSON 对象");
                };
                if !value.is_object() {
                    return error("默认输入参数必须是 JSON 对象");
                }
                value
            };
            let mut task = json!({
                "query_task_param":with_default(text(config,"query_task_param"),"taskId"),
                "default_input":default,"success_states":list(&config["success_states"]),"failure_states":list(&config["failure_states"]),
                "poll_interval_ms":number(config,"poll_interval_ms",1000),"timeout_seconds":number(config,"timeout_seconds",300),
            });
            copy_trimmed(
                &mut task,
                config,
                &[
                    "create_path",
                    "query_path",
                    "task_id_path",
                    "status_path",
                    "result_path",
                    "result_json_path",
                    "input_path",
                ],
            );
            payload["model"] = json!(text(config, "model"));
            payload["async_task"] = task;
        }
        _ => {
            if form["protocol"] == "pi" {
                let provider = field(&form["native_provider"]);
                if provider.is_empty() {
                    return error("选择原生 Provider");
                }
                payload["provider"] = json!(provider);
                let raw = text(form, "native_credentials");
                if !raw.is_empty() {
                    let Ok(value) = serde_json::from_str::<Value>(raw) else {
                        return error("原生凭据必须为有效的 JSON 对象");
                    };
                    payload["provider_credentials"] = value;
                }
            }
            if input["single_model_addition"] == true {
                match single_model(form, input) {
                    Ok(model) => payload["models"] = json!([model]),
                    Err(message) => return error(message),
                }
            } else if input["model_choices_loaded"] == true {
                payload["models"] = added_models(&input["models"]);
            }
        }
    }
    json!({"body":payload})
}

fn budget(input: &Value) -> Value {
    if input["confirmed"] != true {
        return error("请先确认已了解该修改的影响");
    }
    let form = &input["form"];
    let mut body = json!({"model_id":form["model_id"],"mode":"direct"});
    if form["mode"] == "direct" {
        return json!({"body":body});
    }
    let cpu = number(form, "cpu_millicores", 0);
    let memory = number(form, "memory_mib", 0);
    if cpu.as_f64().unwrap_or_default() <= 0.0 || memory.as_f64().unwrap_or_default() <= 0.0 {
        return error("CPU 和内存预算必须大于 0");
    }
    let gpu_slots = number(form, "gpu_slots", 0);
    let gpu_memory = number(form, "gpu_memory_mib", 0);
    if gpu_memory.as_f64().unwrap_or_default() > 0.0
        && gpu_slots.as_f64().unwrap_or_default() <= 0.0
    {
        return error("设置显存预算时必须设置 GPU 槽位");
    }
    body["mode"] = json!("calibrated");
    body["resources"] = json!({"cpu_millicores":cpu,"memory_mib":memory,"gpu_slots":gpu_slots,"gpu_memory_mib":gpu_memory});
    if input["generic"] == true {
        if let Some(url) = input.get("upstream_url") {
            body["upstream_url"] = url.clone();
        }
    } else {
        for key in [
            "max_tokens",
            "options.num_ctx",
            "options.num_predict",
            "options.num_thread",
            "options.num_batch",
            "options.num_gpu",
        ] {
            let value = number(form, key, 0);
            if value
                .as_i64()
                .is_none_or(|value| value < i64::from(key != "options.num_gpu"))
            {
                return error("运行上限必须是正数");
            }
            body["limits"][key] = value;
        }
    }
    json!({"body":body})
}

fn model_patch(input: &Value) -> Value {
    let mut body = json!({"model":input["model"],"upstream_id":input["upstream_id"],"domains":input["domains"]});
    let visibility = &input["visibility"];
    if visibility["disabled"] != true && visibility["value"] != visibility["original"] {
        if !field(&visibility["value"]).is_empty() {
            body["visibility"] = visibility["value"].clone();
        } else {
            body["visibility"] = Value::Null;
        }
    }
    let changes = &input["metadata"];
    if changes != &input["baseline"] {
        body["capabilities"] = changes[1].clone();
        if input["deployment"] != true {
            body["endpoints"] = changes[2].clone();
            if !field(&changes[0]).is_empty() {
                body["kind"] = changes[0].clone();
            }
        }
    }
    let reasoning = &input["reasoning"];
    if reasoning["value"] != reasoning["original"] {
        let raw = text(reasoning, "value");
        let parsed = if raw.is_empty() {
            Value::Null
        } else {
            let Ok(value) = serde_json::from_str(raw) else {
                return error("推理配置必须为有效的 JSON");
            };
            value
        };
        body["reasoning_control"] = parsed;
    }
    json!({"body":body})
}

pub(crate) fn execute(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    match field(&input["operation"]) {
        "upstream" => upstream(&input),
        "registration" => registration(&input),
        "model_rows" => model_rows(&input),
        "budget" => budget(&input),
        "model_patch" => model_patch(&input),
        "routing" => {
            json!({"body":{"weight":number(&input,"weight",0),"max_inflight":number(&input,"max_inflight",0),
            "disabled":input["disabled"]==true,"direct":input["direct"]==true}})
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_credentials_and_async_defaults_preserve_wire_fields() {
        let raw = json!({"operation":"upstream","form":{"kind":"cloud","name":" Provider ","base_url":"https://provider.example",
            "protocol":"pi","native_provider":"fixture","native_credentials":"{\"refresh_token\":\"fixture\"}","api_key":""},
            "model_choices_loaded":true,"models":[{"id":"upstream","selected":true,"kind":"chat","metadata_override":true}]});
        let upstream = execute(raw.to_string().as_bytes());
        assert_eq!(upstream["body"]["provider"], "fixture");
        assert_eq!(upstream["body"]["name"], "Provider");
        assert_eq!(upstream["body"]["models"][0]["id"], "upstream");
        let mut raw = raw;
        raw["form"]["protocol"] = json!("async_task");
        raw["async_task"] = json!({"model":"fixture","query_task_param":"","default_input":"{\"size\":1}","success_states":"succeeded,ready"});
        let async_task = execute(raw.to_string().as_bytes());
        assert_eq!(
            async_task["body"]["async_task"]["query_task_param"],
            "taskId"
        );
        assert_eq!(
            async_task["body"]["async_task"]["success_states"],
            json!(["succeeded", "ready"])
        );
        assert_eq!(
            async_task["body"]["async_task"]["default_input"],
            json!({"size":1})
        );
    }

    #[test]
    fn applies_only_changed_model_fields_and_validates_budget() {
        let chosen = json!(["embedding", ["embeddings"], ["embeddings"]]);
        let patch = model_patch(
            &json!({"model":"test/model","upstream_id":"test","domains":["general"],"metadata":chosen,"baseline":chosen}),
        );
        assert!(patch["body"].get("capabilities").is_none());
        assert!(patch["body"].get("reasoning_control").is_none());
        let mut input = json!({"confirmed":true,"generic":true,"upstream_url":"https://node.example","form":{
            "model_id":"test","mode":"calibrated","cpu_millicores":"1500","memory_mib":"512","gpu_memory_mib":"300"}});
        assert!(budget(&input).get("error").is_some());
        input["form"]["gpu_slots"] = json!("1");
        let result = budget(&input);
        assert_eq!(result["body"]["resources"]["gpu_slots"], 1);
        assert_eq!(result["body"]["upstream_url"], "https://node.example");
        assert!(result["body"].get("limits").is_none());
    }

    #[test]
    fn registration_keeps_direct_mode_admin_only() {
        let input = json!({"form":{"protocol":"anthropic","auth_mode":"x-api-key","base_url":"https://provider.example",
            "scheduler":"direct","mode":"single","model":" fixture ","heartbeat_timeout_seconds":"90"}});
        assert_eq!(registration(&input)["body"]["auth_mode"], "x-api-key");
        assert!(registration(&input)["body"].get("scheduler").is_none());
        let mut input = input;
        input["administrator"] = json!(true);
        assert_eq!(registration(&input)["body"]["scheduler"]["mode"], "direct");
    }
}
