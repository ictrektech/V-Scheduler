use super::*;
use crate::provider_adapter::{context, options};
use serde::Deserialize;

const PROVIDER: &str = "openai";
const BASE: &str = "https://api.openai.com/v1";
const ENV_KEY: &str = "OPENAI_API_KEY";
const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

fn settings(provider: &str) -> Option<(&'static str, &'static str)> {
    match provider {
        PROVIDER => Some((BASE, ENV_KEY)),
        "xai" => Some(("https://api.x.ai/v1", "XAI_API_KEY")),
        "meta" => Some(("https://api.meta.ai/v1", "META_API_KEY")),
        azure::ID => Some(("", azure::KEY)),
        cloudflare::GATEWAY => Some(("", cloudflare::KEY)),
        opencode::ZEN => Some(("https://opencode.ai/zen/v1", opencode::KEY)),
        opencode::GO => Some(("https://opencode.ai/zen/go/v1", opencode::KEY)),
        codex::ID => Some((codex::BASE, "")),
        copilot::ID => Some((copilot::BASE, copilot::KEY)),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Model {
    id: String,
    #[serde(default)]
    mid_conversation_system: bool,
    context: u64,
    max: u64,
    vision: bool,
    thinking: bool,
    levels: Value,
    #[serde(default)]
    no_reasoning_effort: bool,
    #[serde(default)]
    provider: Option<String>,
}

impl Model {
    fn provider(&self) -> &str {
        self.provider.as_deref().unwrap_or(PROVIDER)
    }
}

fn catalog() -> &'static [Model] {
    static CATALOG: OnceLock<Vec<Model>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("openai-responses-catalog.json")).unwrap()
    })
}

fn model_for(provider: &str, body: &Value) -> Option<&'static Model> {
    catalog()
        .iter()
        .find(|model| model.provider() == provider && body["model"] == model.id)
}

pub(super) fn supports(upstream: &Upstream, operation: &str, body: &Value) -> bool {
    let Some((_, env_key)) = settings(&upstream.provider) else {
        return false;
    };
    let keys = [env_key];
    let env = if upstream.provider == azure::ID {
        azure::ENV
    } else {
        cloudflare::env(&upstream.provider).unwrap_or(&keys)
    };
    let compatible_auth = match upstream.provider.as_str() {
        codex::ID => codex::supports(upstream),
        copilot::ID => copilot::supports(upstream),
        _ => {
            (upstream.provider_credentials["type"] != "oauth"
                || responses_oauth::Provider::for_upstream(upstream).is_some())
                && credential_environment_supported(upstream, env)
        }
    };
    if !compatible_auth {
        return false;
    }
    if operation == "models" {
        return upstream.provider != copilot::ID;
    }
    model_for(&upstream.provider, body).is_some()
}

pub(super) fn model_rows(provider: &str) -> Vec<Value> {
    catalog().iter().filter(|model| model.provider() == provider).map(|model| {
        let mut capabilities = vec!["chat","completion","tools"];
        if model.vision { capabilities.push("vision"); }
        if model.thinking { capabilities.push("thinking"); }
        json!({"id":model.id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
    }).collect()
}

fn models(provider: &str) -> Value {
    let mut models = model_rows(provider);
    if provider == azure::ID {
        models.extend(openai_compatible::azure_chat_models());
    }
    json!({"models":models,"catalog":true})
}

fn normalized_id(id: &str) -> String {
    id.chars()
        .take(64)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_end_matches('_')
        .to_owned()
}

fn call_id(id: &Value) -> (String, Option<String>) {
    let id = id.as_str().unwrap_or_default();
    if let Some((call, item)) = id.split_once('|') {
        let item = normalized_id(item);
        let item = if item.starts_with("fc_") {
            item
        } else {
            normalized_id(&format!("fc_{item}"))
        };
        (normalized_id(call), Some(item))
    } else {
        (normalized_id(id), None)
    }
}

fn input(
    context: &Value,
    developer: bool,
    include_system: bool,
    mid_conversation: bool,
) -> Vec<Value> {
    let mut messages = Vec::new();
    let mut instructions = Vec::new();
    let mut conversation_started = false;
    let instruction_role = if developer { "developer" } else { "system" };
    for (index, message) in context["messages"].as_array().unwrap().iter().enumerate() {
        let role = message["role"].as_str().unwrap_or_default();
        if role == "system" {
            let text = message["content"].as_str().unwrap_or_default();
            if !text.is_empty() {
                if mid_conversation && (include_system || conversation_started) {
                    messages.push(json!({"role":instruction_role,"content":text}));
                } else {
                    instructions.push(text);
                }
            }
            continue;
        }
        conversation_started = true;
        let blocks = message["content"].as_array().unwrap();
        match role {
            "user" => {
                let content: Vec<_> = blocks.iter().map(|block| {
                    if block["type"] == "image" {
                        json!({"type":"input_image","detail":"auto","image_url":format!("data:{};base64,{}",
                            block["mimeType"].as_str().unwrap(),block["data"].as_str().unwrap())})
                    } else {
                        json!({"type":"input_text","text":block["text"]})
                    }
                }).collect();
                if !content.is_empty() {
                    messages.push(json!({"role":"user","content":content}));
                }
            }
            "assistant" => {
                let mut text_index = 0;
                for block in blocks {
                    match block["type"].as_str() {
                        Some("text") => {
                            let id = if text_index == 0 {
                                format!("msg_pi_{index}")
                            } else {
                                format!("msg_pi_{index}_{text_index}")
                            };
                            text_index += 1;
                            messages.push(json!({"type":"message","role":"assistant","id":id,"status":"completed",
                                "content":[{"type":"output_text","text":block["text"],"annotations":[]}]}));
                        }
                        Some("toolCall") => {
                            let (id, item) = call_id(&block["id"]);
                            let mut call = json!({"type":"function_call","call_id":id,"name":block["name"],
                                "arguments":block["arguments"].to_string()});
                            if let Some(item) = item {
                                call["id"] = json!(item);
                            }
                            messages.push(call);
                        }
                        _ => {}
                    }
                }
            }
            "toolResult" => {
                let text = blocks
                    .iter()
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let output = if blocks.iter().any(|block| block["type"] == "image") {
                    let mut output = Vec::new();
                    if !text.is_empty() {
                        output.push(json!({"type":"input_text","text":text}));
                    }
                    output.extend(blocks.iter().filter(|block| block["type"] == "image").map(|block| {
                        json!({"type":"input_image","detail":"auto","image_url":format!("data:{};base64,{}",
                            block["mimeType"].as_str().unwrap(),block["data"].as_str().unwrap())})
                    }));
                    json!(output)
                } else {
                    json!(if text.is_empty() {
                        "(no tool output)"
                    } else {
                        &text
                    })
                };
                messages.push(json!({"type":"function_call_output","call_id":call_id(&message["toolCallId"]).0,
                    "output":output}));
            }
            _ => {}
        }
    }
    if include_system && !instructions.is_empty() {
        messages.insert(
            0,
            json!({"role":instruction_role,
            "content":instructions.join("\n\n")}),
        );
    }
    messages
}

fn reasoning(model: &Model, requested: Option<&str>) -> Option<(String, bool)> {
    if !model.thinking || model.no_reasoning_effort {
        return None;
    }
    if let Some(index) = requested.and_then(|level| LEVELS.iter().position(|item| *item == level)) {
        if let Some(mapped) = LEVELS[index..]
            .iter()
            .chain(LEVELS[1..index].iter().rev())
            .find_map(|level| model.levels[*level].as_str())
        {
            return Some((mapped.to_owned(), true));
        }
    }
    model
        .levels
        .get("off")
        .map_or(Some(("none".to_owned(), false)), |off| {
            off.as_str().map(|off| (off.to_owned(), false))
        })
}

fn request(body: &Value, model: &Model) -> Api<Value> {
    let codex = model.provider() == codex::ID;
    let metadata = json!({"api":if codex {"openai-codex-responses"} else {"openai-responses"},
        "provider":model.provider(),"id":model.id,"vision":model.vision});
    let context = context(body, &metadata).map_err(|error| Failure::new(400, &error))?;
    let options = options(body, &metadata).map_err(|error| Failure::new(400, &error))?;
    let available = model
        .context
        .saturating_sub(estimated_tokens(&context) + 4096)
        .max(1);
    let tokens = options["maxTokens"]
        .as_u64()
        .unwrap_or(model.max)
        .clamp(1, available)
        .max(16);
    let mut wire = json!({"model":model.id,"input":input(&context,model.thinking,!codex,model.mid_conversation_system),
        "stream":true,"store":false,"max_output_tokens":tokens});
    if let Some((effort, summary)) = reasoning(model, options["reasoning"].as_str()) {
        wire["reasoning"] = json!({"effort":effort});
        if summary {
            wire["reasoning"]["summary"] = json!("auto");
            wire["include"] = json!(["reasoning.encrypted_content"]);
        }
    }
    if model.thinking && model.provider() == "xai" {
        wire["include"] = json!(["reasoning.encrypted_content"]);
    }
    if let Some(temperature) = options.get("temperature") {
        wire["temperature"] = temperature.clone();
    }
    if let Some(tools) = context["tools"].as_array() {
        wire["tools"] = json!(
            tools
                .iter()
                .map(|tool| json!({"type":"function","name":tool["name"],
            "description":tool["description"],"parameters":tool["parameters"],"strict":if codex {Value::Null} else {json!(false)}}))
                .collect::<Vec<_>>()
        );
    }
    if let Some(sampling) = options["samplingParams"].as_object() {
        wire.as_object_mut().unwrap().extend(sampling.clone());
    }
    if codex {
        let messages = context["messages"].as_array().unwrap();
        let lead_end = if model.mid_conversation_system {
            messages
                .iter()
                .position(|message| message["role"] != "system")
                .unwrap_or(messages.len())
        } else {
            messages.len()
        };
        let system = messages[..lead_end]
            .iter()
            .filter(|message| message["role"] == "system")
            .filter_map(|message| message["content"].as_str().filter(|text| !text.is_empty()))
            .collect::<Vec<_>>()
            .join("\n\n");
        wire.as_object_mut().unwrap().remove("max_output_tokens");
        wire["instructions"] = json!(if system.is_empty() {
            "You are a helpful assistant."
        } else {
            &system
        });
        wire["text"] = json!({"verbosity":"low"});
        wire["include"] = json!(["reasoning.encrypted_content"]);
        wire["tool_choice"] = json!("auto");
        wire["parallel_tool_calls"] = json!(true);
    }
    Ok(wire)
}

fn decode(value: Value) -> Result<Value, ()> {
    let index = &value["output_index"];
    let delta = &value["delta"];
    let item = &value["item"];
    let output = match value["type"].as_str() {
        Some("response.output_text.delta" | "response.refusal.delta") => {
            json!({"choices":[{"delta":{"content":delta}}]})
        }
        Some("response.reasoning_text.delta" | "response.reasoning_summary_text.delta") => {
            json!({"choices":[{"delta":{"reasoning_content":delta}}]})
        }
        Some("response.reasoning_summary_part.done") => {
            json!({"choices":[{"delta":{"reasoning_content":"\n\n"}}]})
        }
        Some("response.output_item.added") if item["type"] == "function_call" => {
            let call = item["call_id"].as_str().ok_or(())?;
            let item_id = item["id"].as_str();
            let id = item_id.map_or_else(|| call.to_owned(), |item| format!("{call}|{item}"));
            json!({"choices":[{"delta":{"tool_calls":[{"index":index,"id":id,"function":{"name":item["name"]}}]}}]})
        }
        Some("response.function_call_arguments.delta") => {
            json!({"choices":[{"delta":{"tool_calls":[{"index":index,"function":{"arguments":delta}}]}}]})
        }
        Some("response.function_call_arguments.done") => {
            json!({"choices":[{"delta":{"tool_calls":[{"index":index,"function":{"final_arguments":value["arguments"]}}]}}]})
        }
        Some("response.output_item.done") if item["type"] == "function_call" => {
            json!({"choices":[{"delta":{"tool_calls":[{"index":index,"confirmed":true,"function":{"final_arguments":item["arguments"]}}]}}]})
        }
        Some("response.completed" | "response.incomplete" | "response.done") => {
            let response = &value["response"];
            let has_calls = response["output"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["type"] == "function_call"));
            let reason = match response["status"].as_str() {
                Some("incomplete")
                    if response["incomplete_details"]["reason"] == "max_output_tokens" =>
                {
                    "length"
                }
                None | Some("completed") if has_calls => "tool_calls",
                None | Some("completed") => "stop",
                _ => return Err(()),
            };
            let usage = &response["usage"];
            json!({"choices":[{"finish_reason":reason}],"usage":{"prompt_tokens":usage["input_tokens"],
                "completion_tokens":usage["output_tokens"],"prompt_tokens_details":{"cached_tokens":usage["input_tokens_details"]["cached_tokens"]}},
                "done":true,"confirm_tools":true})
        }
        Some("error" | "response.failed") => return Err(()),
        _ => json!({}),
    };
    Ok(output)
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    let (default_base, env_key) =
        settings(&upstream.provider).ok_or_else(|| Failure::new(400, "unknown native provider"))?;
    let codex = if upstream.provider == codex::ID {
        Some(codex::access(gateway, upstream).await?)
    } else {
        None
    };
    let copilot = if upstream.provider == copilot::ID {
        Some(copilot::access(gateway, upstream).await?)
    } else {
        None
    };
    let key = if codex.is_none() && copilot.is_none() {
        if let Some(provider) = responses_oauth::Provider::for_upstream(upstream) {
            provider.access(gateway, upstream).await?
        } else {
            provider_key_from_env(upstream, &[env_key])?.to_owned()
        }
    } else {
        String::new()
    };
    if operation == "models" {
        return Ok(native_stream::response(
            200,
            "application/json",
            models(&upstream.provider).to_string(),
        ));
    }
    let model = model_for(&upstream.provider, &body)
        .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let base = if upstream.base_url.is_empty() || opencode::uses_preset(upstream) {
        default_base
    } else {
        &upstream.base_url
    };
    let mut wire = request(&body, model)?;
    if upstream.provider == PROVIDER
        && base.trim_end_matches('/') == default_base
        && !key.starts_with("sk-")
    {
        let wire = wire.as_object_mut().unwrap();
        for option in [
            "max_output_tokens",
            "temperature",
            "prompt_cache_retention",
            "prompt_cache_options",
        ] {
            wire.remove(option);
        }
    }
    let request = if let Some(access) = codex {
        access.request(gateway, upstream)
    } else if let Some(access) = copilot {
        if !access.allows(&body["model"]) {
            return Err(Failure::new(
                404,
                "model is absent from native provider catalog",
            ));
        }
        access.authenticate(
            gateway.client.post(format!("{}/responses", access.base)),
            &body,
        )
    } else if upstream.provider == cloudflare::GATEWAY {
        let access = cloudflare::credentials(upstream)?;
        access.authenticate(
            gateway
                .client
                .post(format!("{}/responses", access.base(upstream, "openai"))),
        )
    } else if upstream.provider == azure::ID {
        wire["model"] = json!(azure::deployment(upstream, &model.id));
        gateway
            .client
            .post(azure::url(upstream, true)?)
            .header("api-key", key)
    } else {
        gateway
            .client
            .post(format!("{}/responses", base.trim_end_matches('/')))
            .bearer_auth(key)
    };
    let response = request
        .timeout(Duration::from_secs(120))
        .json(&wire)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider request failed",
            )
        })?;
    native_stream::translate(response, body, decode).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_inline_tool_images_in_the_responses_function_output() {
        let body = json!({"model":"gpt-4o-mini","messages":[
            {"role":"assistant","tool_calls":[{"id":"rendered","type":"function",
                "function":{"name":"render","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"rendered","content":[{"type":"text","text":"Preview"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,YQ=="}}]}
        ]});
        let model = model_for(PROVIDER, &body).unwrap();
        let wire = request(&body, model).unwrap();
        let output = &wire["input"][1]["output"];
        assert_eq!(output[0]["text"], "Preview");
        assert_eq!(output[1]["image_url"], "data:image/png;base64,YQ==");
    }

    #[test]
    fn keeps_later_instructions_in_transcript_for_models_that_accept_them() {
        let mut body = json!({"model":"gpt-5.5","messages":[
            {"role":"system","content":"Initial"},
            {"role":"user","content":"Question"},
            {"role":"developer","content":"Update"},
            {"role":"user","content":"Followup"}
        ]});
        let openai = request(&body, model_for(PROVIDER, &body).unwrap()).unwrap();
        assert_eq!(openai["input"][0]["content"], "Initial");
        assert_eq!(
            openai["input"][2],
            json!({"role":"developer","content":"Update"})
        );
        let codex = request(&body, model_for(codex::ID, &body).unwrap()).unwrap();
        assert_eq!(codex["instructions"], "Initial");
        assert_eq!(
            codex["input"][1],
            json!({"role":"developer","content":"Update"})
        );
        body["model"] = json!("gpt-4.1");
        let older = request(&body, model_for(PROVIDER, &body).unwrap()).unwrap();
        assert_eq!(older["input"][0]["content"], "Initial\n\nUpdate");
        assert_eq!(older["input"].as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn preserves_codex_subscription_headers_and_instruction_fields() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let token = codex::fixture_token("fixture-account");
        let fixture = Router::new().route("/codex/responses", axum::routing::post({
            let expected = format!("Bearer {token}");
            move |headers: HeaderMap, axum::Json(wire): axum::Json<Value>| {
                let expected=expected.clone();
                async move {
                    assert!(headers["authorization"] == expected);
                    assert_eq!(headers["chatgpt-account-id"], "fixture-account");
                    assert_eq!(headers["openai-beta"], "responses=experimental");
                    assert_eq!(wire["model"],"gpt-6-sol");
                    assert_eq!(wire["instructions"],"fixture instructions");
                    assert_eq!(wire["input"][0]["role"],"user");
                    assert_eq!(wire["input"][0]["content"][1]["image_url"],"data:image/png;base64,AA==");
                    assert!(wire.get("max_output_tokens").is_none());
                    assert_eq!(wire["reasoning"]["effort"],"low");
                    assert_eq!(wire["text"]["verbosity"],"low");
                    let frames = [
                        json!({"type":"response.output_text.delta","delta":"Codex reply"}),
                        json!({"type":"response.done","response":{"status":"completed","output":[]}}),
                    ];
                    ([( "content-type", "text/event-stream")], frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>())
                }
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: codex::ID.into(),
            base_url: format!("{base}/codex/"),
            provider_credentials: json!({"type":"oauth","access":token,"refresh":"fixture-refresh",
                "expires":chrono::Utc::now().timestamp_millis()+3600_000}),
            ..Default::default()
        };
        let catalog: Value = super::super::response(&gateway, &upstream, "models", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(catalog["models"].as_array().unwrap().len(), 9);
        for stream in [false, true] {
            let body = json!({"model":"gpt-6-sol","max_tokens":24,"stream":stream,"reasoning_effort":"minimal",
                "messages":[{"role":"system","content":"fixture instructions"},
                {"role":"user","content":[{"type":"text","text":"Hi"},{"type":"image_url",
                    "image_url":{"url":"data:image/png;base64,AA=="}}]}]});
            let result = super::super::response(&gateway, &upstream, "chat", body)
                .await
                .unwrap();
            assert_eq!(result.status(), 200);
            let output = result.text().await.unwrap();
            assert!(output.contains("Codex reply"));
            assert_eq!(output.contains("data: [DONE]"), stream);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn routes_xai_and_meta_responses_with_scoped_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/responses", axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(body["input"][0]["role"], "developer");
                assert_eq!(body["input"][1]["content"][1]["image_url"], "data:image/png;base64,AA==");
                assert_eq!(body["store"], false);
                if body["model"] == "grok-4.5" {
                    assert_eq!(headers["authorization"], "Bearer xai-fixture");
                    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
                    assert!(body.get("reasoning").is_none());
                } else {
                    assert_eq!(body["model"], "muse-spark-1.3");
                    assert_eq!(headers["authorization"], "Bearer meta-fixture");
                    assert_eq!(body["reasoning"], json!({"effort":"max","summary":"auto"}));
                }
                let frames = [
                    json!({"type":"response.output_text.delta","delta":"answer"}),
                    json!({"type":"response.completed","response":{"status":"completed","output":[],
                        "usage":{"input_tokens":2,"output_tokens":1}}}),
                ];
                let output: String = frames.iter().map(|frame| format!("data: {frame}\n\n")).collect();
                ([("content-type", "text/event-stream")], output)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        for (provider, model, env_key, token, effort) in [
            ("xai", "grok-4.5", "XAI_API_KEY", "xai-fixture", "off"),
            (
                "meta",
                "muse-spark-1.3",
                "META_API_KEY",
                "meta-fixture",
                "max",
            ),
        ] {
            let upstream = Upstream {
                provider: provider.into(),
                base_url: base.clone(),
                provider_credentials: json!({"type":"api_key","env":{(env_key):token}}),
                ..Default::default()
            };
            let models = super::super::response(&gateway, &upstream, "models", Value::Null)
                .await
                .unwrap();
            let catalog: Value = models.json().await.unwrap();
            let models = catalog["models"].as_array().unwrap();
            assert!(models.iter().any(|item| item["id"] == model));
            assert!(!models.iter().any(|item| item["id"] == "gpt-5.4"));
            for stream in [false, true] {
                let response = super::super::response(&gateway,&upstream,"chat",json!({
                    "model":model,"stream":stream,"reasoning_effort":effort,
                    "messages":[{"role":"system","content":"Instruction"},{"role":"user","content":[{"type":"text","text":"Question"},
                        {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]}],
                })).await.unwrap();
                assert_eq!(response.status(), 200);
                let text = response.text().await.unwrap();
                assert!(text.contains("answer"));
                if stream {
                    assert!(text.ends_with("data: [DONE]\n\n"));
                }
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn runs_responses_with_image_reasoning_and_function_calls() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/responses", axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer sk-fixture");
                assert_eq!(body["input"][0]["role"], "developer");
                assert_eq!(body["input"][1]["content"][1]["image_url"], "data:image/png;base64,AA==");
                assert_eq!(body["input"][2]["id"], "fc_old");
                assert_eq!(body["input"][3]["call_id"], "call_old");
                assert_eq!(body["tools"][0]["name"], "weather");
                assert_eq!(body["max_output_tokens"], 16);
                assert_eq!(body["reasoning"], json!({"effort":"low","summary":"auto"}));
                let frames = [
                    json!({"type":"response.reasoning_summary_text.delta","delta":"plan"}),
                    json!({"type":"response.output_text.delta","delta":"Checking"}),
                    json!({"type":"response.output_item.added","output_index":2,"item":{"type":"function_call","call_id":"call_new","id":"fc_new","name":"weather"}}),
                    json!({"type":"response.function_call_arguments.delta","output_index":2,"delta":"{\"city\":"}),
                    json!({"type":"response.function_call_arguments.done","output_index":2,"arguments":"{\"city\":\"Oslo\"}"}),
                    json!({"type":"response.output_item.done","output_index":2,"item":{"type":"function_call","call_id":"call_new","arguments":"{\"city\":\"Oslo\"}"}}),
                    json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"function_call"}],
                        "usage":{"input_tokens":9,"output_tokens":3,"input_tokens_details":{"cached_tokens":2}}}}),
                ];
                let output: String = frames.iter().map(|frame| format!("data: {frame}\n\n")).collect();
                ([( "content-type", "text/event-stream")], output)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: PROVIDER.into(),
            base_url: base,
            api_key: "sk-fixture".into(),
            ..Default::default()
        };
        let mut body = json!({"model":"gpt-5.4","max_tokens":8,"reasoning_effort":"minimal",
        "stream_options":{"include_usage":true},"tools":[{"type":"function","function":{"name":"weather"}}],
        "messages":[{"role":"system","content":"System"},{"role":"user","content":[{"type":"text","text":"Describe"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]},
            {"role":"assistant","reasoning_content":"unsigned summary","tool_calls":[{"type":"function","id":"call_old|fc_old","function":{"name":"weather","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"call_old|fc_old","content":"Sunny"}
        ]});
        for stream in [false, true] {
            body["stream"] = json!(stream);
            let result = super::super::response(&gateway, &upstream, "chat", body.clone())
                .await
                .unwrap();
            assert_eq!(result.status(), 200);
            let result = result.text().await.unwrap();
            assert!(
                result.contains("plan")
                    && result.contains("Checking")
                    && result.contains("Oslo")
                    && result.contains("\"total_tokens\":12")
            );
            assert!(!result.contains("sk-fixture"));
            if stream {
                assert!(result.ends_with("data: [DONE]\n\n"));
            } else {
                let result: Value = serde_json::from_str(&result).unwrap();
                assert_eq!(result["choices"][0]["finish_reason"], "tool_calls");
                assert_eq!(
                    result["choices"][0]["message"]["tool_calls"][0]["id"],
                    "call_new|fc_new"
                );
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
