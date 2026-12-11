use super::*;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::OnceLock;

const PROVIDER: &str = "google";
const ENV_KEY: &str = "GEMINI_API_KEY";
const VERTEX: &str = "google-vertex";
const VERTEX_BASE: &str = "https://aiplatform.googleapis.com";
const VERTEX_ENV: [&str; 6] = [
    "GOOGLE_CLOUD_API_KEY",
    "GOOGLE_VERTEX_BASE_URL",
    "GOOGLE_CLOUD_PROJECT",
    "GCLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleModel {
    id: String,
    base_url: String,
    reasoning: bool,
    input: Vec<String>,
    max_tokens: u64,
    api: String,
    provider: Option<String>,
    #[serde(default)]
    thinking_level_map: Value,
}

impl GoogleModel {
    fn provider(&self) -> &str {
        self.provider.as_deref().unwrap_or(PROVIDER)
    }
}

fn keys(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        PROVIDER => Some(&[ENV_KEY]),
        VERTEX => Some(&VERTEX_ENV),
        opencode::ZEN => Some(&[opencode::KEY]),
        _ => None,
    }
}

fn catalog() -> &'static [GoogleModel] {
    static CATALOG: OnceLock<Vec<GoogleModel>> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("google-catalog.json")).unwrap())
}

pub(super) fn supports(upstream: &Upstream, operation: &str, body: &Value) -> bool {
    let Some(keys) = keys(&upstream.provider) else {
        return false;
    };
    if upstream.provider_credentials["type"] == "oauth"
        || !credential_environment_supported(upstream, keys)
    {
        return false;
    }
    if operation == "models" {
        return matches!(upstream.provider.as_str(), PROVIDER | VERTEX);
    }
    let id = body["model"].as_str().unwrap_or_default();
    let Some(model) = model_for(&upstream.provider, id) else {
        return false;
    };
    let vision = model.input.iter().any(|input| input == "image");
    body["messages"].as_array().is_some_and(|messages| {
        messages.iter().all(|message| {
            let role = message["role"].as_str();
            let content = &message["content"];
            let blocks = content.as_array().is_some_and(|blocks| {
                blocks.iter().all(|block| {
                    block["type"] == "text"
                        || (vision
                            && matches!(role, Some("user" | "tool"))
                            && block["type"] == "image_url")
                })
            });
            matches!(
                role,
                Some("system" | "developer" | "user" | "assistant" | "tool")
            ) && (content.is_string() || blocks || content.is_null() && role == Some("assistant"))
        })
    })
}

fn model_for(provider: &str, id: &str) -> Option<&'static GoogleModel> {
    catalog().iter().find(|model| {
        model.id == id
            && model.provider() == provider
            && matches!(model.api.as_str(), "google-generative-ai" | "google-vertex")
    })
}

fn vertex_endpoint(upstream: &Upstream, id: &str) -> Api<String> {
    let base = upstream.base_url.trim().trim_end_matches('/');
    let custom = !base.is_empty() && base != VERTEX_BASE && !base.contains("{location}");
    let base = if custom {
        base
    } else {
        environment_value(upstream, VERTEX_ENV[1]).unwrap_or(VERTEX_BASE)
    };
    let address = reqwest::Url::parse(base)
        .map_err(|_| Failure::new(400, "invalid Google Vertex AI base URL"))?;
    let version = custom
        && address.path().split('/').any(|section| {
            let Some(section) = section.strip_prefix('v') else {
                return false;
            };
            let numeric =
                |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            match section.split_once("beta") {
                Some((major, beta)) => numeric(major) && (beta.is_empty() || numeric(beta)),
                None => numeric(section),
            }
        });
    Ok(format!(
        "{}{}/publishers/google/models/{id}:streamGenerateContent",
        base.trim_end_matches('/'),
        if version { "" } else { "/v1" }
    ))
}

pub(super) fn model_rows(provider: &str) -> Vec<Value> {
    catalog().iter().filter(|model|model.provider()==provider).map(|model| {
        let mut capabilities = vec!["chat", "completion", "tools"];
        if model.input.iter().any(|input| input == "image") {
            capabilities.push("vision");
        }
        if model.reasoning {
            capabilities.push("thinking");
        }
        json!({"id": model.id, "kind":"chat", "capabilities":capabilities, "endpoints":["chat_completions"]})
    }).collect()
}

fn gemini_major(id: &str) -> Option<u8> {
    let version = id.strip_prefix("gemini-")?.trim_start_matches("live-");
    version.split(['.', '-']).next()?.parse().ok()
}

fn tool_id(id: &Value) -> String {
    id.as_str()
        .unwrap_or_default()
        .chars()
        .take(64)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn inline_image(block: &Value) -> Value {
    json!({"inlineData":{"mimeType":block["mimeType"],"data":block["data"]}})
}

fn config_thinking(model: &GoogleModel, requested: &Value) -> Value {
    let id = &model.id;
    let discrete = gemini_major(id).is_some_and(|version| version >= 3)
        && (id.contains("-pro") || id.contains("-flash"))
        || matches!(
            id.as_str(),
            "gemini-flash-latest" | "gemini-flash-lite-latest"
        )
        || id.contains("gemma-4")
        || id.contains("gemma4");
    let levels = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let level = requested
        .as_str()
        .and_then(|level| levels.iter().position(|value| value == &level))
        .and_then(|index| {
            levels[index..]
                .iter()
                .chain(levels[..index].iter().rev())
                .find_map(|level| {
                    model.thinking_level_map[*level]
                        .as_str()
                        .map(str::to_ascii_lowercase)
                        .or_else(|| {
                            (model.thinking_level_map.is_null()
                                && matches!(*level, "minimal" | "low" | "medium" | "high"))
                            .then(|| (*level).to_owned())
                        })
                })
        });
    if let Some(level) = level {
        if discrete {
            return json!({"includeThoughts":true,"thinkingLevel":level.to_ascii_uppercase()});
        }
        let budget = if id.contains("2.5-flash") || id.contains("2.5-pro") {
            match level.as_str() {
                "minimal" if id.contains("2.5-flash-lite") => 512,
                "minimal" => 128,
                "low" => 2048,
                "medium" => 8192,
                _ if id.contains("2.5-pro") => 32768,
                _ => 24576,
            }
        } else {
            -1
        };
        return json!({"includeThoughts":true,"thinkingBudget":budget});
    }
    if discrete
        && model
            .thinking_level_map
            .get("off")
            .is_some_and(Value::is_null)
    {
        if let Some(fallback) = levels
            .iter()
            .find_map(|level| model.thinking_level_map[*level].as_str())
        {
            return json!({"thinkingLevel":fallback.to_ascii_uppercase()});
        }
    }
    json!({"thinkingBudget":0})
}

fn request(body: &Value, model: &GoogleModel) -> Api<Value> {
    let metadata = json!({"api":model.api,"provider":model.provider(),"id":model.id});
    let context = crate::provider_adapter::context(body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    let options = crate::provider_adapter::options(body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    let mut instructions = Vec::new();
    let mut contents = Vec::<Value>::new();
    let version = gemini_major(&model.id);
    let include_id = version.is_some_and(|version| version >= 3)
        || model.id.starts_with("claude-")
        || model.id.starts_with("gpt-oss-");
    let nested_images = version.is_none_or(|version| version >= 3);
    for message in context["messages"].as_array().unwrap() {
        if message["role"] == "system" {
            instructions.push(message["content"].as_str().unwrap_or_default());
            continue;
        }
        let content = message["content"].as_array().unwrap();
        if message["role"] == "toolResult" {
            let mut images: Vec<_> = content
                .iter()
                .filter(|block| block["type"] == "image")
                .map(inline_image)
                .collect();
            let output = content
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut response = json!({"name":message["toolName"],"response":{
                "output":if output.is_empty() && !images.is_empty() { "(see attached image)" } else { &output }
            }});
            if include_id {
                response["id"] = json!(tool_id(&message["toolCallId"]));
            }
            if nested_images && !images.is_empty() {
                response["parts"] = json!(std::mem::take(&mut images));
            }
            let part = json!({"functionResponse":response});
            if let Some(last) = contents.last_mut().filter(|last| {
                last["role"] == "user" && last["parts"][0].get("functionResponse").is_some()
            }) {
                last["parts"].as_array_mut().unwrap().push(part);
            } else {
                contents.push(json!({"role":"user","parts":[part]}));
            }
            if !images.is_empty() {
                images.insert(0, json!({"text":"Tool result image:"}));
                contents.push(json!({"role":"user","parts":images}));
            }
            continue;
        }
        let role = if message["role"] == "assistant" {
            "model"
        } else {
            "user"
        };
        let parts: Vec<_> = content
            .iter()
            .filter_map(|block| match block["type"].as_str() {
                Some("image") => Some(inline_image(block)),
                Some("thinking")
                    if block["thinking"]
                        .as_str()
                        .is_some_and(|thought| !thought.trim().is_empty()) =>
                {
                    Some(json!({"thought":true,"text":block["thinking"]}))
                }
                Some("toolCall") => {
                    let mut call = json!({"name":block["name"],"args":block["arguments"]});
                    if include_id {
                        call["id"] = json!(tool_id(&block["id"]));
                    }
                    Some(json!({"functionCall":call}))
                }
                Some("text")
                    if role != "model"
                        || block["text"]
                            .as_str()
                            .is_some_and(|text| !text.trim().is_empty()) =>
                {
                    Some(json!({"text":block["text"]}))
                }
                _ => None,
            })
            .collect();
        if parts.is_empty() {
            continue;
        }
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
        config["thinkingConfig"] = config_thinking(model, &options["reasoning"]);
    }
    let mut request = json!({"contents":contents,"generationConfig":config});
    if !instructions.is_empty() {
        request["systemInstruction"] = json!({"parts":[{"text":instructions.join("\n\n")}]});
    }
    if let Some(tools) = context["tools"].as_array() {
        let declarations: Vec<_> = tools
            .iter()
            .map(|tool| {
                json!({"name":tool["name"],
            "description":tool["description"],"parametersJsonSchema":tool["parameters"]})
            })
            .collect();
        request["tools"] = json!([{"functionDeclarations":declarations}]);
    }
    Ok(request)
}

fn translate(value: Value, ids: &mut HashSet<String>) -> Result<Value, ()> {
    if !value["error"].is_null() || !value["promptFeedback"]["blockReason"].is_null() {
        return Err(());
    }
    let candidate = &value["candidates"][0];
    let mut answer = String::new();
    let mut thought = String::new();
    let mut calls = Vec::new();
    if let Some(parts) = candidate["content"]["parts"].as_array() {
        for part in parts {
            if let Some(text) = part["text"].as_str() {
                if part["thought"] == true {
                    thought.push_str(text);
                } else {
                    answer.push_str(text);
                }
            }
            if let Some(call) = part["functionCall"].as_object() {
                let index = ids.len();
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty() && !ids.contains(*id))
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("gemini_{}", uuid::Uuid::new_v4().simple()));
                ids.insert(id.clone());
                let arguments = call
                    .get("args")
                    .cloned()
                    .unwrap_or_else(|| json!({}))
                    .to_string();
                calls.push(json!({"index":index,"id":id,"function":{"name":call.get("name"),"arguments":arguments}}));
            }
        }
    }
    let finish = match candidate["finishReason"].as_str() {
        None | Some("FINISH_REASON_UNSPECIFIED") => Value::Null,
        Some("STOP") => json!(if ids.is_empty() { "stop" } else { "tool_calls" }),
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
    if !calls.is_empty() {
        delta["tool_calls"] = json!(calls);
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
    let keys =
        keys(&upstream.provider).ok_or_else(|| Failure::new(400, "unknown native provider"))?;
    let key = provider_key_from_env(upstream, &keys[..1])?.trim();
    if upstream.provider == VERTEX
        && (key.is_empty()
            || key == "gcp-vertex-credentials"
            || key.starts_with('<') && key.ends_with('>'))
    {
        return Err(upstream_failure(
            401,
            "native provider credentials are missing or incomplete",
        ));
    }
    if operation == "models" {
        return Ok(native_stream::response(
            200,
            "application/json",
            json!({"models":model_rows(&upstream.provider),"catalog":true}).to_string(),
        ));
    }
    let model = model_for(
        &upstream.provider,
        body["model"].as_str().unwrap_or_default(),
    )
    .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let base = if upstream.base_url.is_empty()
        || upstream.base_url == "https://generativelanguage.googleapis.com"
        || opencode::uses_preset(upstream)
    {
        &model.base_url
    } else {
        &upstream.base_url
    };
    let endpoint = if upstream.provider == VERTEX {
        vertex_endpoint(upstream, &model.id)?
    } else {
        format!(
            "{}/models/{}:streamGenerateContent",
            base.trim_end_matches('/'),
            model.id
        )
    };
    let response = gateway
        .client
        .post(endpoint)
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
    let mut ids = HashSet::new();
    native_stream::translate(response, body, move |value| translate(value, &mut ids)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn routes_vertex_express_with_the_publisher_path_and_scoped_key() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route(
            "/custom/v1beta1/publishers/google/models/gemini-2.5-flash:streamGenerateContent",
            axum::routing::post(|headers: HeaderMap, uri: axum::http::Uri, axum::Json(wire): axum::Json<Value>| async move {
                assert_eq!(headers["x-goog-api-key"], "vertex-fixture");
                assert_eq!(uri.query(), Some("alt=sse"));
                assert_eq!(wire["contents"][0]["parts"][0]["text"], "Vertex request");
                let frame = json!({"candidates":[{"content":{"parts":[{"text":"Vertex reply"}]},"finishReason":"STOP"}]});
                ([( "content-type", "text/event-stream")], format!("data: {frame}\n\n"))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let mut upstream = Upstream {
            provider: VERTEX.into(),
            base_url: VERTEX_BASE.into(),
            provider_credentials: json!({"env":{"GOOGLE_CLOUD_API_KEY":"vertex-fixture"}}),
            ..Default::default()
        };
        assert_eq!(
            vertex_endpoint(&upstream, "gemini-2.5-flash").unwrap(),
            "https://aiplatform.googleapis.com/v1/publishers/google/models/gemini-2.5-flash:streamGenerateContent"
        );
        upstream.base_url = format!("{origin}/custom/v1beta1/");
        let catalog: Value = super::super::response(&gateway, &upstream, "models", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(catalog["models"].as_array().unwrap().len(), 14);
        for stream in [false, true] {
            let result = super::super::response(&gateway,&upstream,"chat",json!({
                "model":"gemini-2.5-flash","messages":[{"role":"user","content":"Vertex request"}],"stream":stream,
            })).await.unwrap();
            assert_eq!(result.status(), 200);
            let output = result.text().await.unwrap();
            assert!(output.contains("Vertex reply"));
            assert_eq!(output.contains("data: [DONE]"), stream);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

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

    #[test]
    fn supports_reasoning_and_tool_history_for_gemini_versions() {
        let mut body = json!({"model":"gemini-3.1-pro-preview","reasoning_effort":"minimal",
            "messages":[
                {"role":"user","content":"Weather?"},
                {"role":"assistant","tool_calls":[{"type":"function","id":"call:one","function":{"name":"weather","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"call:one","content":"Sunny"}
            ],"tools":[{"type":"function","function":{"name":"weather"}}]});
        let get_model = |id| catalog().iter().find(|model| model.id == id).unwrap();
        let wire = request(&body, get_model("gemini-3.1-pro-preview")).unwrap();
        assert_eq!(
            wire["contents"][1]["parts"][0]["functionCall"]["id"],
            "call_one"
        );
        assert_eq!(
            wire["contents"][2]["parts"][0]["functionResponse"]["id"],
            "call_one"
        );
        assert_eq!(
            wire["contents"][2]["parts"][0]["functionResponse"]["response"]["output"],
            "Sunny"
        );
        assert_eq!(
            wire["tools"][0]["functionDeclarations"][0]["name"],
            "weather"
        );
        assert_eq!(
            wire["generationConfig"]["thinkingConfig"],
            json!({"includeThoughts":true,"thinkingLevel":"LOW"})
        );
        body["model"] = json!("gemini-2.5-flash");
        let wire = request(&body, get_model("gemini-2.5-flash")).unwrap();
        assert!(
            wire["contents"][1]["parts"][0]["functionCall"]
                .get("id")
                .is_none()
        );
        assert_eq!(
            wire["generationConfig"]["thinkingConfig"],
            json!({"includeThoughts":true,"thinkingBudget":128})
        );

        let mut ids = HashSet::new();
        let first = translate(json!({"candidates":[{"content":{"parts":[{"functionCall":{"name":"weather","args":{"city":"Oslo"}}}]}}]}), &mut ids).unwrap();
        let first = &first["choices"][0]["delta"]["tool_calls"][0];
        assert_eq!(first["function"]["name"], "weather");
        assert_eq!(first["function"]["arguments"], "{\"city\":\"Oslo\"}");
        let terminal =
            translate(json!({"candidates":[{"finishReason":"STOP"}]}), &mut ids).unwrap();
        assert_eq!(terminal["choices"][0]["finish_reason"], "tool_calls");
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
            provider_credentials: json!({"type":"api_key","env":{"GEMINI_API_KEY":"fixture-key"}}),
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
