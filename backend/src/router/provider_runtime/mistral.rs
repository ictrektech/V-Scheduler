use super::*;
use crate::provider_adapter::{context, options};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const ID: &str = "mistral";
const ENV_KEY: &str = "MISTRAL_API_KEY";
const BASE: &str = "https://api.mistral.ai";
const LEVELS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Deserialize)]
struct Model {
    id: String,
    context: u64,
    max: u64,
    vision: bool,
    thinking: bool,
    effort: Option<Value>,
}

fn catalog() -> &'static [Model] {
    static MODELS: OnceLock<Vec<Model>> = OnceLock::new();
    MODELS.get_or_init(|| serde_json::from_str(include_str!("mistral-catalog.json")).unwrap())
}

fn model(body: &Value) -> Option<&'static Model> {
    catalog().iter().find(|model| body["model"] == model.id)
}

pub(super) fn supports(upstream: &Upstream, operation: &str, body: &Value) -> bool {
    if upstream.provider != ID
        || upstream.provider_credentials["type"] == "oauth"
        || !credential_environment_supported(upstream, &[ENV_KEY])
    {
        return false;
    }
    if operation == "models" {
        return true;
    }
    let Some(model) = model(body) else {
        return false;
    };
    let mut history_started = false;
    body["messages"].as_array().is_some_and(|messages| {
        messages.iter().all(|message| {
            let role = message["role"].as_str().unwrap_or_default();
            let system = matches!(role, "system" | "developer");
            if system && history_started {
                return false;
            }
            history_started |= !system;
            let image = message["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "image_url"));
            !image || model.vision && matches!(role, "user" | "tool")
        })
    })
}

fn radix36(mut number: u32) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[(number % 36) as usize]);
        number /= 36;
        if number == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).unwrap()
}

fn short_id(id: &str, attempt: usize) -> String {
    let normalized: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    if attempt == 0 && normalized.len() == 9 {
        return normalized;
    }
    let raw = if normalized.is_empty() {
        id
    } else {
        &normalized
    };
    let seed = if attempt == 0 {
        raw.to_owned()
    } else {
        format!("{raw}:{attempt}")
    };
    let mut left = 0xdeadbeef_u32;
    let mut right = 0x41c6ce57_u32;
    for unit in seed.encode_utf16() {
        left = (left ^ u32::from(unit)).wrapping_mul(2654435761);
        right = (right ^ u32::from(unit)).wrapping_mul(1597334677);
    }
    left = (left ^ (left >> 16)).wrapping_mul(2246822507)
        ^ (right ^ (right >> 13)).wrapping_mul(3266489909);
    right = (right ^ (right >> 16)).wrapping_mul(2246822507)
        ^ (left ^ (left >> 13)).wrapping_mul(3266489909);
    (radix36(right) + &radix36(left)).chars().take(9).collect()
}

fn messages(context: &Value) -> Vec<Value> {
    let mut ids = HashMap::<String, String>::new();
    let mut used = HashSet::new();
    let mut identifier = |value: &Value| {
        let id = value.as_str().unwrap_or_default();
        ids.entry(id.to_owned())
            .or_insert_with(|| {
                (0..)
                    .map(|attempt| short_id(id, attempt))
                    .find(|candidate| used.insert(candidate.clone()))
                    .unwrap()
            })
            .clone()
    };
    let image = |part: &Value| {
        json!({"type":"image_url","image_url":format!("data:{};base64,{}",
        part["mimeType"].as_str().unwrap_or_default(),part["data"].as_str().unwrap_or_default())})
    };
    let mut system = Vec::new();
    let mut messages = Vec::new();
    for message in context["messages"].as_array().unwrap() {
        if message["role"] == "system" {
            if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
                system.push(text);
            }
            continue;
        }
        let content = message["content"].as_array().unwrap();
        match message["role"].as_str() {
            Some("user") if !content.is_empty() => {
                let parts: Vec<_> = content
                    .iter()
                    .map(|part| {
                        if part["type"] == "image" {
                            image(part)
                        } else {
                            part.clone()
                        }
                    })
                    .collect();
                messages.push(json!({"role":"user","content":parts}));
            }
            Some("assistant") => {
                let mut parts = Vec::new();
                let mut calls = Vec::new();
                for part in content {
                    match part["type"].as_str() {
                        Some("text") if part["text"].as_str().is_some_and(|text| !text.trim().is_empty()) => parts.push(part.clone()),
                        Some("thinking") if part["thinking"].as_str().is_some_and(|text| !text.trim().is_empty()) => {
                            parts.push(json!({"type":"thinking","thinking":[{"type":"text","text":part["thinking"]}]}));
                        }
                        Some("toolCall") => calls.push(json!({"type":"function","id":identifier(&part["id"]),"index":0,
                            "function":{"name":part["name"],"arguments":part["arguments"].to_string()}})),
                        _ => {}
                    }
                }
                if !parts.is_empty() || !calls.is_empty() {
                    let mut assistant = json!({"role":"assistant","prefix":false});
                    if !parts.is_empty() {
                        assistant["content"] = json!(parts);
                    }
                    if !calls.is_empty() {
                        assistant["tool_calls"] = json!(calls);
                    }
                    messages.push(assistant);
                }
            }
            Some("toolResult") => {
                let text = content
                    .iter()
                    .filter(|part| part["type"] == "text")
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let images = content.iter().filter(|part| part["type"] == "image");
                let text = match (text.trim(), images.clone().next()) {
                    ("", Some(_)) => "(see attached image)",
                    ("", None) => "(no tool output)",
                    (text, _) => text,
                };
                let mut result = vec![json!({"type":"text","text":text})];
                result.extend(images.map(image));
                messages.push(
                    json!({"role":"tool","tool_call_id":identifier(&message["toolCallId"]),
                    "name":message["toolName"],"content":result}),
                );
            }
            _ => {}
        }
    }
    if !system.is_empty() {
        messages.insert(0, json!({"role":"system","content":system.join("\n\n")}));
    }
    messages
}

fn request(body: &Value, model: &Model) -> Api<Value> {
    let info = json!({"api":"mistral-conversations","provider":ID,"id":model.id});
    let context = context(body, &info).map_err(|error| Failure::new(400, &error))?;
    let options = options(body, &info).map_err(|error| Failure::new(400, &error))?;
    let max = model
        .context
        .saturating_sub(estimated_tokens(&context) + 4096)
        .max(1);
    let mut wire = json!({"model":model.id,"messages":messages(&context),"stream":true,
        "max_tokens":options["maxTokens"].as_u64().unwrap_or(model.max).clamp(1,max)});
    if let Some(temperature) = options.get("temperature") {
        wire["temperature"] = temperature.clone();
    }
    if let Some(tools) = context["tools"].as_array() {
        wire["tools"] = json!(tools.iter().map(|tool| json!({"type":"function","function":{
            "name":tool["name"],"description":tool["description"],"parameters":tool["parameters"],"strict":false
        }})).collect::<Vec<_>>());
    }
    let requested = options["reasoning"].as_str();
    if let Some(levels) = model.effort.as_ref().filter(|_| model.thinking) {
        let effort = if let Some(index) =
            requested.and_then(|level| LEVELS.iter().position(|entry| *entry == level))
        {
            LEVELS[index..]
                .iter()
                .chain(LEVELS[..index].iter().rev())
                .find_map(|level| levels[*level].as_str())
                .or(Some("high"))
        } else {
            levels["off"].as_str()
        };
        if let Some(effort) = effort {
            wire["reasoning_effort"] = json!(effort);
        }
    } else if model.thinking && requested.is_some() {
        wire["prompt_mode"] = json!("reasoning");
    }
    Ok(wire)
}

fn decode(mut frame: Value, ids: &mut HashSet<u64>) -> Result<Value, ()> {
    if !frame.is_object() || !frame["error"].is_null() {
        return Err(());
    }
    let usage = &mut frame["usage"];
    if usage.is_object() && usage["prompt_tokens_details"]["cached_tokens"].is_null() {
        if let Some(cached) = [
            "prompt_token_details",
            "promptTokensDetails",
            "promptTokenDetails",
        ]
        .iter()
        .find_map(|key| {
            usage[*key]["cached_tokens"]
                .as_u64()
                .or_else(|| usage[*key]["cachedTokens"].as_u64())
        })
        .or_else(|| usage["num_cached_tokens"].as_u64())
        .or_else(|| usage["numCachedTokens"].as_u64())
        {
            let count = cached.min(usage["prompt_tokens"].as_u64().unwrap_or(0));
            usage["prompt_tokens_details"] = json!({"cached_tokens":count});
        }
    }
    let Some(choice) = frame["choices"]
        .as_array_mut()
        .and_then(|choices| choices.first_mut())
    else {
        return Ok(frame);
    };
    if !choice.is_object() || !(choice["delta"].is_null() || choice["delta"].is_object()) {
        return Err(());
    }
    match choice["finish_reason"].as_str() {
        Some("model_length") => choice["finish_reason"] = json!("length"),
        Some("stop" | "length" | "tool_calls") | None => {}
        _ => return Err(()),
    }
    let delta = &mut choice["delta"];
    if let Some(parts) = delta["content"].as_array() {
        let mut text = String::new();
        let mut thinking = String::new();
        for part in parts {
            match part["type"].as_str() {
                Some("thinking") => thinking.extend(
                    part["thinking"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|block| block["text"].as_str()),
                ),
                Some("text") => text.push_str(part["text"].as_str().unwrap_or_default()),
                _ => text.push_str(part.as_str().unwrap_or_default()),
            }
        }
        delta["content"] = json!(text);
        if !thinking.is_empty() {
            delta["reasoning_content"] = json!(thinking);
        }
    }
    if let Some(calls) = delta["tool_calls"].as_array_mut() {
        for (position, call) in calls.iter_mut().enumerate() {
            if !call.is_object() || !call["function"].is_object() {
                return Err(());
            }
            let index = call["index"].as_u64().unwrap_or(position as u64);
            call["index"] = json!(index);
            if ids.insert(index)
                && call["id"]
                    .as_str()
                    .is_none_or(|id| id.is_empty() || id == "null")
            {
                call["id"] = json!(short_id(&format!("toolcall:{index}"), 0));
            }
            if call["function"]["arguments"].is_object() {
                call["function"]["arguments"] = json!(call["function"]["arguments"].to_string());
            }
        }
    }
    Ok(frame)
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    let key = provider_key_from_env(upstream, &[ENV_KEY])?;
    if operation == "models" {
        let models: Vec<_> = catalog().iter().map(|model| {
            let mut capabilities = vec!["chat","completion","tools"];
            if model.vision { capabilities.push("vision"); }
            if model.thinking { capabilities.push("thinking"); }
            json!({"id":model.id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
        }).collect();
        return Ok(native_stream::response(
            200,
            "application/json",
            json!({"models":models,"catalog":true}).to_string(),
        ));
    }
    let model = model(&body)
        .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let base = if upstream.base_url.is_empty() {
        BASE
    } else {
        upstream.base_url.trim_end_matches('/')
    };
    let response = gateway
        .client
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(key)
        .header("accept", "text/event-stream")
        .timeout(Duration::from_secs(120))
        .json(&request(&body, model)?)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider request failed",
            )
        })?;
    let mut ids = HashSet::new();
    native_stream::translate(response, body, move |frame| decode(frame, &mut ids)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preserves_mistral_thinking_and_tool_history_in_both_response_modes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let route = Router::new().route("/v1/chat/completions",axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer mistral-fixture");
                assert_eq!(body["reasoning_effort"], "high");
                assert_eq!(body["max_tokens"], 32);
                assert_eq!(body["messages"][1]["content"][1]["image_url"], "data:image/png;base64,AA==");
                let assistant = &body["messages"][2];
                let tool = &body["messages"][3];
                assert_eq!(assistant["content"][0]["thinking"][0]["text"], "prior plan");
                assert_eq!(assistant["tool_calls"][0]["id"], tool["tool_call_id"]);
                assert_eq!(tool["tool_call_id"].as_str().unwrap().len(), 9);
                assert_eq!(tool["name"], "lookup");
                assert_eq!(tool["content"][0]["text"], "tool response");
                let frames = [
                    json!({"choices":[{"delta":{"content":[{"type":"thinking","thinking":[{"type":"text","text":"plan"}]},
                        {"type":"text","text":"answer"}]}}]}),
                    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"null","function":{"name":"lookup","arguments":{"target":"Oslo"}}}]},"finish_reason":"tool_calls"}]}),
                    json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2,"numCachedTokens":1}}),
                ];
                let events = frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>() + "data: [DONE]\n\n";
                ([("content-type","text/event-stream")],events)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, route).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: ID.into(),
            base_url: base,
            provider_credentials: json!({"type":"api_key","env":{(ENV_KEY):"mistral-fixture"}}),
            ..Default::default()
        };
        for stream in [false, true] {
            let body = json!({"model":"labs-leanstral-1-5-1","max_tokens":32,"reasoning_effort":"medium","stream":stream,
                "stream_options":{"include_usage":true},"messages":[{"role":"system","content":"Instruction"},
                    {"role":"user","content":[{"type":"text","text":"Question"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]},
                    {"role":"assistant","reasoning_content":"prior plan","tool_calls":[
                        {"type":"function","id":"previous-call-123","function":{"name":"lookup","arguments":"{}"}}
                    ]},{"role":"tool","tool_call_id":"previous-call-123","content":" tool response "}]});
            let response = super::super::response(&gateway, &upstream, "chat", body)
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            let output = response.text().await.unwrap();
            assert!(
                output.contains("plan") && output.contains("answer") && output.contains("Oslo")
            );
            assert!(output.contains("\"cached_tokens\":1"));
            if stream {
                assert!(output.ends_with("data: [DONE]\n\n"));
            } else {
                let output: Value = serde_json::from_str(&output).unwrap();
                assert_eq!(
                    output["choices"][0]["message"]["tool_calls"][0]["id"],
                    short_id("toolcall:0", 0)
                );
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
