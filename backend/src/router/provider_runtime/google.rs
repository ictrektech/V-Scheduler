use super::*;
use serde::Deserialize;
use std::sync::OnceLock;

const PROVIDER: &str = "google";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleModel {
    id: String,
    base_url: String,
    reasoning: bool,
    input: Vec<String>,
    max_tokens: u64,
    api: String,
    #[serde(default)]
    thinking_level_map: Value,
}

fn catalog() -> &'static [GoogleModel] {
    static CATALOG: OnceLock<Vec<GoogleModel>> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("google-catalog.json")).unwrap())
}

pub(super) fn supports(upstream: &Upstream, operation: &str, body: &Value) -> bool {
    if upstream.provider != PROVIDER
        || upstream.provider_credentials["type"] == "oauth"
        || upstream.provider_credentials["env"]
            .as_object()
            .is_some_and(|env| !env.is_empty())
    {
        return false;
    }
    if operation == "models" {
        return true;
    }
    let id = body["model"].as_str().unwrap_or_default();
    let Some(model) = catalog()
        .iter()
        .find(|model| model.id == id && model.api == "google-generative-ai")
    else {
        return false;
    };
    let vision = model.input.iter().any(|input| input == "image");
    body["tools"].is_null()
        && (body["reasoning_effort"].is_null() || body["reasoning_effort"] == "off")
        && body["messages"].as_array().is_some_and(|messages| {
            messages.iter().all(|message| {
                let role = message["role"].as_str();
                let content = &message["content"];
                let blocks = content.as_array().is_some_and(|blocks| {
                    blocks.iter().all(|block| {
                        block["type"] == "text"
                            || (vision && role == Some("user") && block["type"] == "image_url")
                    })
                });
                matches!(role, Some("system" | "developer" | "user" | "assistant"))
                    && (content.is_string() || blocks)
                    && message["reasoning_content"].is_null()
                    && message["tool_calls"].is_null()
            })
        })
}

fn models() -> Value {
    let models: Vec<_> = catalog().iter().map(|model| {
        let mut capabilities = vec!["chat", "completion", "tools"];
        if model.input.iter().any(|input| input == "image") {
            capabilities.push("vision");
        }
        if model.reasoning {
            capabilities.push("thinking");
        }
        json!({"id": model.id, "kind":"chat", "capabilities":capabilities, "endpoints":["chat_completions"]})
    }).collect();
    json!({"models":models,"catalog":true})
}

fn request(body: &Value, model: &GoogleModel) -> Api<Value> {
    let metadata = json!({"api":model.api,"provider":PROVIDER,"id":model.id});
    let context = crate::provider_adapter::context(body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    let options = crate::provider_adapter::options(body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    let mut instructions = Vec::new();
    let mut contents = Vec::<Value>::new();
    for message in context["messages"].as_array().unwrap() {
        if message["role"] == "system" {
            instructions.push(message["content"].as_str().unwrap_or_default());
            continue;
        }
        let role = if message["role"] == "assistant" {
            "model"
        } else {
            "user"
        };
        let parts: Vec<_> = message["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|block| {
                if block["type"] == "image" {
                    json!({"inlineData":{"mimeType":block["mimeType"],"data":block["data"]}})
                } else {
                    json!({"text":block["text"]})
                }
            })
            .collect();
        if let Some(last) = contents.last_mut().filter(|row| row["role"] == role) {
            last["parts"].as_array_mut().unwrap().extend(parts);
        } else {
            contents.push(json!({"role":role,"parts":parts}));
        }
    }
    let mut config =
        json!({"maxOutputTokens":options["maxTokens"].as_u64().unwrap_or(model.max_tokens)});
    if let Some(temperature) = options.get("temperature") {
        config["temperature"] = temperature.clone();
    }
    if model.reasoning {
        let levels = &model.thinking_level_map;
        let minimum = levels
            .get("off")
            .filter(|value| value.is_null())
            .and_then(|_| {
                ["minimal", "low", "medium", "high"]
                    .iter()
                    .find_map(|level| levels[*level].as_str())
            });
        config["thinkingConfig"] = minimum.map_or_else(
            || json!({"thinkingBudget":0}),
            |level| json!({"thinkingLevel":level.to_ascii_uppercase()}),
        );
    }
    let mut request = json!({"contents":contents,"generationConfig":config});
    if !instructions.is_empty() {
        request["systemInstruction"] = json!({"parts":[{"text":instructions.join("\n\n")}]});
    }
    Ok(request)
}

fn translate(value: Value) -> Result<Value, ()> {
    if !value["error"].is_null() || !value["promptFeedback"]["blockReason"].is_null() {
        return Err(());
    }
    let candidate = &value["candidates"][0];
    let mut answer = String::new();
    let mut thought = String::new();
    if let Some(parts) = candidate["content"]["parts"].as_array() {
        for part in parts {
            if let Some(text) = part["text"].as_str() {
                if part["thought"] == true {
                    thought.push_str(text);
                } else {
                    answer.push_str(text);
                }
            }
        }
    }
    let finish = match candidate["finishReason"].as_str() {
        None | Some("FINISH_REASON_UNSPECIFIED") => Value::Null,
        Some("STOP") => json!("stop"),
        Some("MAX_TOKENS") => json!("length"),
        _ => return Err(()),
    };
    let mut delta = json!({});
    if !answer.is_empty() {
        delta["content"] = json!(answer);
    }
    if !thought.is_empty() {
        delta["reasoning_content"] = json!(thought);
    }
    let mut output = json!({"choices":[{"delta":delta,"finish_reason":finish}]});
    let usage = &value["usageMetadata"];
    if usage.is_object() {
        let completion = usage["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(usage["thoughtsTokenCount"].as_u64().unwrap_or(0));
        output["usage"] = json!({"prompt_tokens":usage["promptTokenCount"],"completion_tokens":completion,
            "prompt_tokens_details":{"cached_tokens":usage["cachedContentTokenCount"]}});
    }
    Ok(output)
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    let key = provider_key(upstream)?;
    if operation == "models" {
        return Ok(native_stream::response(
            200,
            "application/json",
            models().to_string(),
        ));
    }
    let model = catalog()
        .iter()
        .find(|model| body["model"] == model.id)
        .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let base = if upstream.base_url.is_empty()
        || upstream.base_url == "https://generativelanguage.googleapis.com"
    {
        &model.base_url
    } else {
        &upstream.base_url
    };
    let response = gateway
        .client
        .post(format!(
            "{}/models/{}:streamGenerateContent",
            base.trim_end_matches('/'),
            model.id
        ))
        .query(&[("alt", "sse")])
        .header("x-goog-api-key", key)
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
    native_stream::translate(response, body, translate).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_inline_image_and_text_parts_without_remote_fetches() {
        let body = json!({"model":"gemini-2.5-flash","messages":[{"role":"user","content":[
            {"type":"text","text":"Describe"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}
        ]}]});
        let model = catalog()
            .iter()
            .find(|model| model.id == "gemini-2.5-flash")
            .unwrap();
        let request = request(&body, model).unwrap();
        assert_eq!(
            request["contents"][0]["parts"][1]["inlineData"],
            json!({"mimeType":"image/png","data":"AA=="})
        );
        assert_eq!(
            request["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            0
        );
    }

    #[tokio::test]
    async fn google_native_transport_preserves_api_key_auth_and_stream_completion() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/models/{operation}", axum::routing::post(
                |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                    assert_eq!(headers["x-goog-api-key"], "fixture-key");
                    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "Instruction");
                    assert_eq!(body["contents"][0]["parts"][0]["text"], "Question");
                    let frame = json!({"candidates":[{"content":{"parts":[{"text":"thinking","thought":true},{"text":"answer"}]},
                        "finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1,"thoughtsTokenCount":1}});
                    ([( "content-type", "text/event-stream")],format!("data: {frame}\n\n"))
                }))).await.unwrap();
        });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: PROVIDER.into(),
            base_url: base,
            api_key: "fixture-key".into(),
            ..Default::default()
        };
        let mut body = json!({"model":"gemini-2.5-flash","messages":[{"role":"system","content":"Instruction"},{"role":"user","content":"Question"}]});
        for stream in [false, true] {
            body["stream"] = json!(stream);
            body["stream_options"] = json!({"include_usage":true});
            let response = super::super::response(&gateway, &upstream, "chat", body.clone())
                .await
                .unwrap();
            assert!(response.status().is_success());
            let result = response.text().await.unwrap();
            assert!(
                result.contains("thinking")
                    && result.contains("answer")
                    && result.contains("\"total_tokens\":4")
            );
            assert!(!result.contains("fixture-key"));
            if stream {
                assert!(result.ends_with("data: [DONE]\n\n"));
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
