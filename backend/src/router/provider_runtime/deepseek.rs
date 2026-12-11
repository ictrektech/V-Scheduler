use super::*;
use crate::provider_adapter::{context, options};

const PROVIDER: &str = "deepseek";
const DEFAULT_BASE: &str = "https://api.deepseek.com";
const ENV_KEY: &str = "DEEPSEEK_API_KEY";

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == PROVIDER
        && upstream.provider_credentials["type"] != "oauth"
        && credential_environment_supported(upstream, &[ENV_KEY])
}

fn models() -> Value {
    let row = |id, vision| {
        let mut capabilities = vec!["chat", "completion", "tools", "thinking"];
        if vision {
            capabilities.push("vision");
        }
        json!({"id":id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
    };
    json!({"models":[row("deepseek-flash",true),row("deepseek-v4-pro",false)],"catalog":true})
}

fn chat_request(body: &Value) -> Api<Value> {
    let id = body["model"].as_str().unwrap_or_default();
    if !matches!(id, "deepseek-flash" | "deepseek-v4-pro") {
        return Err(Failure::new(
            404,
            "model is absent from native provider catalog; use a transparent upstream for custom model IDs",
        ));
    }
    let model = json!({"api":"openai-completions","provider":PROVIDER,"id":id,"vision":id=="deepseek-flash"});
    let context = context(body, &model).map_err(|error| Failure::new(400, &error))?;
    let options = options(body, &model).map_err(|error| Failure::new(400, &error))?;
    let messages = body["messages"].as_array().unwrap();
    let translated = context["messages"].as_array().unwrap();
    let mut system = Vec::new();
    let mut wire = Vec::new();
    for (source, message) in messages.iter().zip(translated) {
        match message["role"].as_str() {
            Some("system") if id == "deepseek-v4-pro" && !wire.is_empty() => {
                wire.push(json!({"role":"system","content":message["content"]}));
            }
            Some("system") => system.push(message["content"].as_str().unwrap_or_default()),
            Some("user") => {
                let blocks: Vec<_> = message["content"].as_array().unwrap().iter().map(|block| {
                    if block["type"] == "image" {
                        json!({"type":"image_url","image_url":{"url":format!("data:{};base64,{}",
                            block["mimeType"].as_str().unwrap_or("image/png"),block["data"].as_str().unwrap_or_default())}})
                    } else {
                        json!({"type":"text","text":block["text"]})
                    }
                }).collect();
                wire.push(json!({"role":"user","content":blocks}));
            }
            Some("toolResult") => {
                let text = message["content"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                wire.push(
                    json!({"role":"tool","tool_call_id":message["toolCallId"],"content":text}),
                );
            }
            _ => {
                let mut output = source.clone();
                let text = message["content"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|block| block["text"].as_str())
                    .collect::<String>();
                output["content"] = if text.is_empty() {
                    Value::Null
                } else {
                    json!(text)
                };
                if output["reasoning_content"].is_null() {
                    output["reasoning_content"] = json!("");
                }
                wire.push(output);
            }
        }
    }
    if !system.is_empty() {
        wire.insert(0, json!({"role":"system","content":system.join("\n\n")}));
    }
    let mut request =
        json!({"model":id,"messages":wire,"stream":true,"stream_options":{"include_usage":true}});
    if let Some(reasoning) = options["reasoning"].as_str() {
        request["thinking"] = json!({"type":"enabled"});
        request["reasoning_effort"] = json!(match (id, reasoning) {
            (_, "xhigh" | "max") => "max",
            ("deepseek-flash", "minimal" | "low") => "low",
            _ => "high",
        });
    } else {
        request["thinking"] = json!({"type":"disabled"});
    }
    request["max_tokens"] = json!(384000);
    for (from, to) in [("temperature", "temperature"), ("maxTokens", "max_tokens")] {
        if let Some(value) = options.get(from) {
            request[to] = value.clone();
        }
    }
    if let Some(sampling) = options["samplingParams"].as_object() {
        request.as_object_mut().unwrap().extend(sampling.clone());
    }
    if let Some(tools) = context["tools"].as_array() {
        request["tools"] = json!(
            tools
                .iter()
                .map(|tool| json!({"type":"function","function":tool}))
                .collect::<Vec<_>>()
        );
    }
    Ok(request)
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    let key = provider_key_from_env(upstream, &[ENV_KEY])?;
    if operation == "models" {
        return Ok(native_stream::response(
            200,
            "application/json",
            models().to_string(),
        ));
    }
    let base = if upstream.base_url.is_empty() {
        DEFAULT_BASE
    } else {
        upstream.base_url.trim_end_matches('/')
    };
    let request = chat_request(&body)?;
    let result = gateway
        .client
        .post(format!("{base}/chat/completions"))
        .bearer_auth(key)
        .timeout(Duration::from_secs(120))
        .json(&request)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider request failed",
            )
        })?;
    native_stream::translate(result, body, Ok).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_request_keeps_system_rules_sampling_and_tools() {
        let body = json!({"model":"deepseek-flash","messages":[{"role":"system","content":"one"},{"role":"developer","content":"two"},
            {"role":"user","content":"test"}],"reasoning_effort":"high","max_tokens":16,
            "top_p":0.8,"tools":[{"type":"function","function":{"name":"tool"}}]});
        let request = chat_request(&body).unwrap();
        assert_eq!(request["messages"][0]["content"], "one\n\ntwo");
        assert_eq!(request["messages"][1]["content"][0]["text"], "test");
        assert_eq!(request["thinking"]["type"], "enabled");
        assert_eq!(request["reasoning_effort"], "high");
        assert_eq!(request["tools"][0]["function"]["name"], "tool");
        assert_eq!(request["max_tokens"], 16);
    }
}
