use super::*;
use crate::provider_adapter::{context, options};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum ThinkingFormat {
    #[default]
    Openai,
    Deepseek,
    Together,
    Baseten,
    Qwen,
    Openrouter,
    AntLing,
    Zai,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    context: u64,
    max: u64,
    #[serde(default)]
    vision: bool,
    #[serde(default)]
    effort: Vec<String>,
    #[serde(default)]
    thinking: bool,
    #[serde(default)]
    thinking_format: ThinkingFormat,
    #[serde(default)]
    no_reasoning_effort: bool,
    #[serde(default)]
    requires_reasoning_content: bool,
    #[serde(default)]
    omit_disabled_thinking: bool,
    developer: Option<bool>,
    #[serde(default)]
    anthropic_cache: bool,
    #[serde(default)]
    mid_conversation_system: bool,
}

#[derive(Deserialize)]
pub(super) struct Provider {
    id: String,
    base: String,
    env_key: String,
    store: bool,
    developer: bool,
    strict_tools: bool,
    #[serde(default)]
    max_tokens: bool,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    tool_stream: bool,
    models: Vec<Model>,
}

fn catalog() -> &'static [Provider] {
    static CATALOG: OnceLock<Vec<Provider>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("openai-compatible-catalog.json")).unwrap()
    })
}

pub(super) fn provider(
    upstream: &Upstream,
    operation: &str,
    body: &Value,
) -> Option<&'static Provider> {
    let provider = catalog()
        .iter()
        .find(|provider| provider.id == upstream.provider)?;
    let keys = [provider.env_key.as_str()];
    let azure = upstream.provider == azure::ID;
    let env = if azure {
        azure::ENV
    } else {
        cloudflare::env(&upstream.provider).unwrap_or(&keys)
    };
    if upstream.provider_credentials["type"] == "oauth"
        && !matches!(provider.id.as_str(), "openrouter" | copilot::ID)
        || !credential_environment_supported(upstream, env)
    {
        return None;
    }
    if operation == "models" {
        return (!azure).then_some(provider);
    }
    provider
        .models
        .iter()
        .any(|model| body["model"] == model.id)
        .then_some(provider)
}

fn text_parts(content: &[Value]) -> impl Iterator<Item = &str> {
    content
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
}

fn cache_text(message: &mut Value) -> bool {
    let content = &mut message["content"];
    let cache = json!({"type":"ephemeral"});
    if let Some(text) = content.as_str().filter(|text| !text.is_empty()) {
        *content = json!([{"type":"text","text":text,"cache_control":cache}]);
        return true;
    }
    let Some(part) = content
        .as_array_mut()
        .and_then(|parts| parts.iter_mut().rev().find(|part| part["type"] == "text"))
    else {
        return false;
    };
    part["cache_control"] = cache;
    true
}

fn apply_cache(wire: &mut Value) {
    if let Some(messages) = wire["messages"].as_array_mut() {
        if let Some(system) = messages
            .iter_mut()
            .find(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
        {
            cache_text(system);
        }
        for message in messages.iter_mut().rev().filter(|message| {
            matches!(
                message["role"].as_str(),
                Some("assistant" | "user" | "tool")
            )
        }) {
            if cache_text(message) {
                break;
            }
        }
    }
    if let Some(tool) = wire["tools"]
        .as_array_mut()
        .and_then(|tools| tools.last_mut())
    {
        tool["cache_control"] = json!({"type":"ephemeral"});
    }
}

fn messages(
    context: &Value,
    developer: bool,
    needs_reasoning: bool,
    mid_conversation: bool,
) -> Vec<Value> {
    let mut instructions = Vec::new();
    let mut messages = Vec::new();
    let mut tool_images = Vec::new();
    let instruction_role = if developer { "developer" } else { "system" };
    for message in context["messages"].as_array().unwrap() {
        let role = message["role"].as_str().unwrap_or_default();
        if role != "toolResult" {
            flush_tool_images(&mut messages, &mut tool_images);
        }
        if role == "system" {
            let text = message["content"].as_str().unwrap_or_default();
            if !text.is_empty() {
                if mid_conversation {
                    messages.push(json!({"role":instruction_role,"content":text}));
                } else {
                    instructions.push(text);
                }
            }
            continue;
        }
        let content = message["content"].as_array().unwrap();
        match role {
            "user" => {
                let parts: Vec<_> = content.iter().filter(|block| block["type"] != "text" || block["text"] != "")
                    .map(|block| {
                        if block["type"] == "image" {
                            json!({"type":"image_url","image_url":{"url":format!("data:{};base64,{}",
                                block["mimeType"].as_str().unwrap(), block["data"].as_str().unwrap())}})
                        } else {
                            block.clone()
                        }
                    }).collect();
                if !parts.is_empty() {
                    messages.push(json!({"role":"user","content":parts}));
                }
            }
            "assistant" => {
                let text: String = text_parts(content)
                    .filter(|text| !text.trim().is_empty())
                    .collect();
                let calls: Vec<_> = content
                    .iter()
                    .filter(|part| part["type"] == "toolCall")
                    .map(|part| {
                        json!({"type":"function","id":tool_id::chat(&part["id"]),
                        "function":{"name":part["name"],"arguments":part["arguments"].to_string()}})
                    })
                    .collect();
                if !text.is_empty() || !calls.is_empty() {
                    let mut message =
                        json!({"role":"assistant","content":(!text.is_empty()).then_some(text)});
                    if !calls.is_empty() {
                        message["tool_calls"] = json!(calls);
                    }
                    if needs_reasoning {
                        message["reasoning_content"] = json!("");
                    }
                    messages.push(message);
                }
            }
            "toolResult" => {
                let text = text_parts(content).collect::<Vec<_>>().join("\n");
                let images = content.iter().filter(|block| block["type"] == "image");
                let previous = tool_images.len();
                tool_images.extend(images.map(|block| {
                    json!({"type":"image_url","image_url":{"url":format!("data:{};base64,{}",
                        block["mimeType"].as_str().unwrap(), block["data"].as_str().unwrap())}})
                }));
                messages.push(
                    json!({"role":"tool","tool_call_id":tool_id::chat(&message["toolCallId"]),
                    "content":if !text.is_empty() { &text }
                      else if tool_images.len() > previous { "(see attached image)" } else {"(no tool output)"}}),
                );
            }
            _ => {}
        }
    }
    flush_tool_images(&mut messages, &mut tool_images);
    if !instructions.is_empty() {
        messages.insert(
            0,
            json!({"role":instruction_role,
            "content":instructions.join("\n\n")}),
        );
    }
    messages
}

fn flush_tool_images(messages: &mut Vec<Value>, images: &mut Vec<Value>) {
    if !images.is_empty() {
        let mut content = Vec::with_capacity(images.len() + 1);
        content.push(json!({"type":"text","text":"Attached image(s) from tool result:"}));
        content.append(images);
        messages.push(json!({"role":"user","content":content}));
    }
}

fn reasoning<'a>(model: &'a Model, requested: Option<&str>) -> Option<&'a str> {
    let position = |level: &str| {
        ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
            .iter()
            .position(|item| *item == level)
    };
    let Some(requested) = requested.and_then(position) else {
        return model
            .effort
            .first()
            .and_then(|value| value.strip_prefix("off:"));
    };
    model
        .effort
        .iter()
        .filter_map(|entry| {
            let (effort, mapped) = entry.split_once(':')?;
            let index = position(effort)?;
            (index != 0).then_some((index, mapped))
        })
        .min_by_key(|(index, _)| (*index < requested, index.abs_diff(requested)))
        .map(|(_, mapped)| mapped)
}

impl Model {
    fn supports_thinking(&self) -> bool {
        self.thinking || !self.effort.is_empty()
    }
}

impl Provider {
    fn model_rows(&self) -> Vec<Value> {
        self.models.iter().map(|model| {
            let mut capabilities = vec!["chat","completion","tools"];
            if model.vision { capabilities.push("vision"); }
            if model.supports_thinking() { capabilities.push("thinking"); }
            json!({"id":model.id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
        }).collect()
    }

    fn request(&self, body: &Value, model: &Model) -> Api<Value> {
        let metadata = json!({"api":"openai-completions","provider":self.id,"id":model.id,"vision":model.vision});
        let context = context(body, &metadata).map_err(|error| Failure::new(400, &error))?;
        let options = options(body, &metadata).map_err(|error| Failure::new(400, &error))?;
        let messages = messages(
            &context,
            model.developer.unwrap_or(self.developer) && model.supports_thinking(),
            model.requires_reasoning_content,
            model.mid_conversation_system,
        );
        let available = model
            .context
            .saturating_sub(estimated_tokens(&context) + 4096)
            .max(1);
        let tokens = options["maxTokens"]
            .as_u64()
            .unwrap_or(model.max)
            .clamp(1, available);
        let mut wire = json!({"model":model.id,"messages":messages,"stream":true,
            "stream_options":{"include_usage":true}});
        let token_field = if self.max_tokens {
            "max_tokens"
        } else {
            "max_completion_tokens"
        };
        wire[token_field] = json!(tokens);
        if self.store {
            wire["store"] = json!(false);
        }
        if let Some(temperature) = options.get("temperature") {
            wire["temperature"] = temperature.clone();
        }
        if model.supports_thinking() {
            let requested = options["reasoning"].as_str();
            let effort = reasoning(model, requested);
            let enabled = requested.is_some() && effort != Some("none");
            match model.thinking_format {
                ThinkingFormat::Deepseek => {
                    if enabled || !model.omit_disabled_thinking {
                        wire["thinking"] = json!({"type":if enabled {"enabled"} else {"disabled"}});
                    }
                }
                ThinkingFormat::Together => {
                    wire["reasoning"] = json!({"enabled":enabled});
                }
                ThinkingFormat::Baseten => {
                    wire["chat_template_args"] = json!({"enable_thinking":enabled});
                }
                ThinkingFormat::Qwen => {
                    wire["enable_thinking"] = json!(enabled);
                }
                ThinkingFormat::Openrouter => {
                    if let Some(level) = requested {
                        wire["reasoning"] = json!({"effort":effort.unwrap_or(level)});
                    } else if !model.omit_disabled_thinking {
                        wire["reasoning"] = json!({"effort":effort.unwrap_or("none")});
                    }
                }
                ThinkingFormat::Openai => {}
                ThinkingFormat::AntLing => {
                    if let Some(effort) = effort.filter(|_| enabled) {
                        wire["reasoning"] = json!({"effort":effort});
                    }
                }
                ThinkingFormat::Zai => {
                    wire["thinking"] = if enabled {
                        json!({"type":"enabled","clear_thinking":false})
                    } else {
                        json!({"type":"disabled"})
                    };
                }
            }
            let effort = if model.effort.is_empty() {
                requested
            } else {
                effort
            };
            if let Some(effort) = effort.filter(|_| {
                !model.no_reasoning_effort
                    && model.thinking_format != ThinkingFormat::Openrouter
                    && (enabled
                        || matches!(
                            model.thinking_format,
                            ThinkingFormat::Openai | ThinkingFormat::Baseten
                        ))
            }) {
                wire["reasoning_effort"] = json!(effort);
            }
        }
        if let Some(tools) = context["tools"].as_array() {
            wire["tools"] = json!(tools.iter().map(|tool| {
                let mut function = json!({"name":tool["name"],"description":tool["description"],"parameters":tool["parameters"]});
                if self.strict_tools { function["strict"] = json!(false); }
                json!({"type":"function","function":function})
            }).collect::<Vec<_>>());
            if self.tool_stream {
                wire["tool_stream"] = json!(true);
            }
        } else if messages
            .iter()
            .any(|message| message["role"] == "tool" || !message["tool_calls"].is_null())
        {
            wire["tools"] = json!([]);
        }
        if let Some(parameters) = options["samplingParams"].as_object() {
            wire.as_object_mut().unwrap().extend(parameters.clone());
        }
        if model.anthropic_cache {
            apply_cache(&mut wire);
        }
        Ok(wire)
    }

    pub(super) async fn call(
        &self,
        gateway: &Gateway,
        upstream: &Upstream,
        operation: &str,
        body: Value,
    ) -> Api<reqwest::Response> {
        let cloud = cloudflare::env(&self.id)
            .map(|_| cloudflare::credentials(upstream))
            .transpose()?;
        let copilot = if self.id == copilot::ID {
            Some(copilot::access(gateway, upstream).await?)
        } else {
            None
        };
        let key = if copilot.is_some() {
            ""
        } else if let Some(cloud) = &cloud {
            cloud.key
        } else if self.id == anthropic::OPENROUTER {
            anthropic::openrouter_key(upstream)?
        } else {
            provider_key_from_env(upstream, &[&self.env_key])?
        };
        if operation == "models" {
            let mut models = self.model_rows();
            let opencode = opencode::origin(&self.id).is_some();
            if matches!(self.id.as_str(), cloudflare::GATEWAY | copilot::ID) || opencode {
                models.extend(openai_responses::model_rows(&self.id));
            }
            if matches!(
                self.id.as_str(),
                cloudflare::GATEWAY | "fireworks" | copilot::ID | anthropic::OPENROUTER
            ) || opencode
            {
                models.extend(anthropic::model_rows(&self.id));
            }
            if self.id == opencode::ZEN {
                models.extend(google::model_rows(&self.id));
            }
            if let Some(access) = &copilot {
                models.retain(|model| access.allows(&model["id"]));
            }
            return Ok(native_stream::response(
                200,
                "application/json",
                json!({"models": models, "catalog":true}).to_string(),
            ));
        }
        let model = self
            .models
            .iter()
            .find(|model| body["model"] == model.id)
            .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
        let base = if upstream.base_url.is_empty()
            || opencode::uses_preset(upstream)
            || self.id == "fireworks"
                && upstream.base_url.trim_end_matches('/') == "https://api.fireworks.ai/inference"
        {
            &self.base
        } else {
            &upstream.base_url
        };
        let mut wire = self.request(&body, model)?;
        let request = if let Some(cloud) = &cloud {
            gateway.client.post(format!(
                "{}/chat/completions",
                cloud.base(upstream, "compat")
            ))
        } else if let Some(access) = &copilot {
            if !access.allows(&body["model"]) {
                return Err(Failure::new(
                    404,
                    "model is absent from native provider catalog",
                ));
            }
            gateway
                .client
                .post(format!("{}/chat/completions", access.base))
        } else if self.id == azure::ID {
            wire["model"] = json!(azure::deployment(upstream, &model.id));
            gateway.client.post(azure::url(upstream, false)?)
        } else {
            gateway
                .client
                .post(format!("{}/chat/completions", base.trim_end_matches('/')))
        }
        .timeout(Duration::from_secs(120));
        let mut request = if let Some(cloud) = cloud {
            cloud.authenticate(request)
        } else if let Some(access) = copilot {
            access.authenticate(request, &body)
        } else {
            request.bearer_auth(key)
        };
        for (name, value) in &self.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let response = request.json(&wire).send().await.map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider request failed",
            )
        })?;
        native_stream::translate(response, body, decode).await
    }
}

pub(super) fn azure_chat_models() -> Vec<Value> {
    catalog()
        .iter()
        .find(|provider| provider.id == azure::ID)
        .map(Provider::model_rows)
        .unwrap_or_default()
}

fn decode(mut value: Value) -> Result<Value, ()> {
    if let Some(choice) = value["choices"]
        .as_array_mut()
        .and_then(|choices| choices.first_mut())
    {
        match choice["finish_reason"].as_str() {
            Some("end") => choice["finish_reason"] = json!("stop"),
            Some("function_call") => choice["finish_reason"] = json!("tool_calls"),
            _ => {}
        }
        if let Some(delta) = choice["delta"].as_object_mut() {
            if !delta.contains_key("reasoning_content") {
                if let Some(reasoning) = delta
                    .get("reasoning")
                    .or_else(|| delta.get("reasoning_text"))
                    .cloned()
                {
                    delta.insert("reasoning_content".to_owned(), reasoning);
                }
            }
        }
    }
    if value["usage"].is_null() && value["x_groq"]["usage"].is_object() {
        value["usage"] = value["x_groq"]["usage"].clone();
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_transports_use_the_catalog_instruction_placement() {
        let input = |id| {
            json!({"model":id,"messages":[
                {"role":"system","content":"Initial"},
                {"role":"user","content":"Question"},
                {"role":"developer","content":"Update"}
            ]})
        };
        for (name, id, expected) in [
            ("openrouter", "openai/gpt-5.5", true),
            ("groq", "llama-3.1-8b-instant", false),
        ] {
            let upstream = Upstream {
                provider: name.into(),
                api_key: "fixture".into(),
                ..Default::default()
            };
            let body = input(id);
            let transport = provider(&upstream, "chat", &body).unwrap();
            let model = transport
                .models
                .iter()
                .find(|model| model.id == id)
                .unwrap();
            let wire = transport.request(&body, model).unwrap();
            if expected {
                assert_eq!(wire["messages"][0]["content"], "Initial");
                assert_eq!(wire["messages"][2]["content"], "Update");
            } else {
                assert_eq!(wire["messages"][0]["content"], "Initial\n\nUpdate");
                assert_eq!(wire["messages"].as_array().unwrap().len(), 2);
            }
        }
    }

    #[tokio::test]
    async fn uses_openrouter_oauth_api_key_and_nested_cache_and_reasoning_fields() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/chat/completions",axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["authorization"],"Bearer openrouter-oauth-fixture");
                assert_eq!(body["model"],"anthropic/claude-fable-5:batch");
                assert_eq!(body["reasoning"]["effort"],"high");
                assert!(body.get("reasoning_effort").is_none());
                assert_eq!(body["messages"][0]["role"],"developer");
                for part in [&body["messages"][0]["content"][0],&body["messages"][1]["content"][0],&body["tools"][0]] {
                    assert_eq!(part["cache_control"],json!({"type":"ephemeral"}));
                }
                let frame = json!({"choices":[{"delta":{"reasoning":"plan","content":"answer"},"finish_reason":"stop"}]});
                ([("content-type","text/event-stream")],format!("data: {frame}\n\ndata: [DONE]\n\n"))
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: "openrouter".into(),
            base_url,
            provider_credentials: json!({"type":"oauth","access":"openrouter-oauth-fixture","refresh":"","expires":9007199254740991_u64}),
            ..Default::default()
        };
        let response = super::super::response(&gateway,&upstream,"chat",json!({
            "model":"anthropic/claude-fable-5:batch","reasoning_effort":"high","stream":true,
            "messages":[{"role":"system","content":"Instruction"},{"role":"user","content":"Question"}],
            "tools":[{"type":"function","function":{"name":"lookup"}}],
        })).await.unwrap();
        assert_eq!(response.status(), 200);
        let text = response.text().await.unwrap();
        assert!(
            text.contains("answer") && text.contains("plan") && text.ends_with("data: [DONE]\n\n")
        );
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn token_plans_keep_regional_credentials_and_model_specific_thinking() {
        for (id, key, setting) in [
            (
                "qwen-token-plan",
                "QWEN_TOKEN_PLAN_API_KEY",
                "enable_thinking",
            ),
            (
                "qwen-token-plan-cn",
                "QWEN_TOKEN_PLAN_CN_API_KEY",
                "enable_thinking",
            ),
            (
                "qwen-token-plan-individual",
                "QWEN_TOKEN_PLAN_API_KEY",
                "enable_thinking",
            ),
            (
                "xiaomi-token-plan-cn",
                "XIAOMI_TOKEN_PLAN_CN_API_KEY",
                "thinking",
            ),
            (
                "xiaomi-token-plan-ams",
                "XIAOMI_TOKEN_PLAN_AMS_API_KEY",
                "thinking",
            ),
            (
                "xiaomi-token-plan-sgp",
                "XIAOMI_TOKEN_PLAN_SGP_API_KEY",
                "thinking",
            ),
        ] {
            let upstream = Upstream {
                provider: id.into(),
                provider_credentials: json!({"type":"api_key","env":{(key):"fixture"}}),
                ..Default::default()
            };
            let adapter = provider(&upstream, "models", &Value::Null).unwrap();
            assert_eq!(adapter.env_key, key);
            let model = adapter
                .models
                .iter()
                .find(|model| model.supports_thinking())
                .unwrap();
            let mut body = json!({"model":model.id,"reasoning_effort":"high","max_tokens":32,
                "messages":[{"role":"user","content":"Question"}]});
            let request = adapter.request(&body, model).unwrap();
            assert_eq!(request["max_completion_tokens"], 32);
            if setting == "thinking" {
                assert_eq!(request[setting]["type"], "enabled");
            } else {
                assert_eq!(request[setting], true);
            }
            body["reasoning_effort"] = json!("off");
            let request = adapter.request(&body, model).unwrap();
            if setting == "thinking" {
                assert_eq!(request[setting]["type"], "disabled");
            } else {
                assert_eq!(request[setting], false);
            }
        }
        let global = catalog()
            .iter()
            .find(|provider| provider.id == "qwen-token-plan")
            .unwrap();
        assert!(global.models.iter().any(|model| model.id == "qwen3.8-max"));
    }

    #[test]
    fn applies_baseten_templates_and_huggingface_default_effort() {
        let baseten = catalog().iter().find(|p| p.id == "baseten").unwrap();
        let kimi = baseten
            .models
            .iter()
            .find(|m| m.id == "moonshotai/Kimi-K2.6")
            .unwrap();
        let glm = baseten
            .models
            .iter()
            .find(|m| m.id == "zai-org/GLM-5.2")
            .unwrap();
        let mut body = json!({"model":kimi.id,"max_tokens":64,"reasoning_effort":"high",
            "messages":[{"role":"system","content":"Instruction"},{"role":"user","content":"Question"}]});
        let wire = baseten.request(&body, kimi).unwrap();
        assert_eq!(wire["chat_template_args"], json!({"enable_thinking":true}));
        assert_eq!(wire["max_tokens"], 64);
        assert!(wire.get("store").is_none());
        assert!(wire.get("reasoning_effort").is_none());
        body["reasoning_effort"] = json!("off");
        let wire = baseten.request(&body, glm).unwrap();
        assert_eq!(wire["chat_template_args"], json!({"enable_thinking":false}));
        assert_eq!(wire["reasoning_effort"], "none");

        let huggingface = catalog().iter().find(|p| p.id == "huggingface").unwrap();
        let model = huggingface
            .models
            .iter()
            .find(|m| m.id == "zai-org/GLM-4.5")
            .unwrap();
        body["reasoning_effort"] = json!("medium");
        let wire = huggingface.request(&body, model).unwrap();
        assert_eq!(wire["max_completion_tokens"], 64);
        assert_eq!(wire["store"], false);
        assert_eq!(wire["messages"][0]["role"], "system");
        assert_eq!(wire["reasoning_effort"], "medium");
    }

    #[test]
    fn applies_nvidia_and_together_model_compatibility() {
        let nvidia = catalog()
            .iter()
            .find(|provider| provider.id == "nvidia")
            .unwrap();
        let model = nvidia
            .models
            .iter()
            .find(|model| model.id == "deepseek-ai/deepseek-v4.1-flash")
            .unwrap();
        let mut body = json!({"model":model.id,"max_tokens":32,"reasoning_effort":"low",
            "messages":[{"role":"system","content":"Instruction"},{"role":"user","content":"Question"},
                {"role":"assistant","content":"Prior answer"}]});
        let wire = nvidia.request(&body, model).unwrap();
        assert_eq!(wire["max_tokens"], 32);
        assert_eq!(wire["thinking"]["type"], "enabled");
        assert_eq!(wire["messages"][2]["reasoning_content"], "");
        assert!(wire.get("reasoning_effort").is_none());
        assert_eq!(nvidia.headers["NVCF-POLL-SECONDS"], "3600");

        let together = catalog()
            .iter()
            .find(|provider| provider.id == "together")
            .unwrap();
        let model = together
            .models
            .iter()
            .find(|model| model.id == "deepseek-ai/DeepSeek-V4-Pro-0813")
            .unwrap();
        body["model"] = json!(model.id);
        let wire = together.request(&body, model).unwrap();
        assert_eq!(wire["reasoning"]["enabled"], true);
        assert_eq!(wire["reasoning_effort"], "high");
        body["reasoning_effort"] = json!("off");
        let wire = together.request(&body, model).unwrap();
        assert_eq!(wire["reasoning"]["enabled"], false);
        assert!(wire.get("reasoning_effort").is_none());
    }

    #[test]
    fn keeps_zai_and_ant_ling_reasoning_fields_in_their_native_locations() {
        let zai = catalog()
            .iter()
            .find(|provider| provider.id == "zai")
            .unwrap();
        let model = zai
            .models
            .iter()
            .find(|model| model.id == "glm-5.3")
            .unwrap();
        let mut body = json!({"model":model.id,"reasoning_effort":"medium",
            "messages":[{"role":"user","content":"Question"}],
            "tools":[{"type":"function","function":{"name":"weather"}}]});
        let request = zai.request(&body, model).unwrap();
        assert_eq!(
            request["thinking"],
            json!({"type":"enabled","clear_thinking":false})
        );
        assert_eq!(request["reasoning_effort"], "high");
        assert_eq!(request["tool_stream"], true);

        let ling = catalog()
            .iter()
            .find(|provider| provider.id == "ant-ling")
            .unwrap();
        let model = ling
            .models
            .iter()
            .find(|model| model.id == "Ring-2.6-1T")
            .unwrap();
        body["model"] = json!(model.id);
        let request = ling.request(&body, model).unwrap();
        assert_eq!(request["reasoning"], json!({"effort":"high"}));
        assert!(request.get("reasoning_effort").is_none());
        assert!(request.get("tool_stream").is_none());
    }

    #[tokio::test]
    async fn routes_bearer_credentials_and_protocol_variants_in_rust() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route(
            "/chat/completions",
            axum::routing::post(
                |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                    let groq = body["model"] == "openai/gpt-oss-120b";
                    let baseten = body["model"] == "moonshotai/Kimi-K2.6";
                    let huggingface = body["model"] == "zai-org/GLM-4.5";
                    let token = match (groq, baseten, huggingface) {
                        (true, _, _) => "Bearer groq-fixture",
                        (_, true, _) => "Bearer baseten-fixture",
                        (_, _, true) => "Bearer hf-fixture",
                        _ => "Bearer cerebras-fixture",
                    };
                    assert_eq!(headers["authorization"], token);
                    assert_eq!(
                        body["messages"][0]["role"],
                        if groq { "developer" } else { "system" }
                    );
                    assert_eq!(
                        body.get("store"),
                        (groq || huggingface).then_some(&Value::Bool(false))
                    );
                    let tokens = if baseten {
                        "max_tokens"
                    } else {
                        "max_completion_tokens"
                    };
                    assert_eq!(body[tokens], 32);
                    let expected = if groq {
                        json!("high")
                    } else if baseten {
                        assert_eq!(body["chat_template_args"], json!({"enable_thinking":true}));
                        assert_eq!(
                            body["messages"][1]["content"][1]["image_url"]["url"],
                            "data:image/png;base64,AA=="
                        );
                        assert_eq!(body["messages"][2]["tool_calls"][0]["id"], "prior_fc_prior");
                        assert_eq!(body["messages"][3]["tool_call_id"], "prior_fc_prior");
                        assert!(body["messages"][2].get("reasoning_content").is_none());
                        Value::Null
                    } else if huggingface {
                        json!("xhigh")
                    } else {
                        json!("none")
                    };
                    assert_eq!(body["reasoning_effort"], expected);
                    assert_eq!(
                        body["tools"][0]["function"].get("strict"),
                        (groq || baseten || huggingface).then_some(&Value::Bool(false))
                    );
                    let mut frames = vec![
                        json!({"choices":[{"delta":{"reasoning":"analysis"}}]}),
                        json!({"choices":[{"delta":{"content":"answer"},"finish_reason":"end"}]}),
                    ];
                    let usage = json!({"prompt_tokens":4,"completion_tokens":2});
                    frames.push(if groq {
                        json!({"x_groq":{"usage":usage}})
                    } else {
                        json!({"usage":usage})
                    });
                    let body = frames
                        .iter()
                        .map(|frame| format!("data: {frame}\n\n"))
                        .collect::<String>()
                        + "data: [DONE]\n\n";
                    ([("content-type", "text/event-stream")], body)
                },
            ),
        );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        for (name, id, stream, env_key, key) in [
            (
                "groq",
                "openai/gpt-oss-120b",
                true,
                "GROQ_API_KEY",
                "groq-fixture",
            ),
            (
                "cerebras",
                "qwen-3.8-27b",
                false,
                "CEREBRAS_API_KEY",
                "cerebras-fixture",
            ),
            (
                "baseten",
                "moonshotai/Kimi-K2.6",
                true,
                "BASETEN_API_KEY",
                "baseten-fixture",
            ),
            (
                "huggingface",
                "zai-org/GLM-4.5",
                true,
                "HF_TOKEN",
                "hf-fixture",
            ),
        ] {
            let upstream = Upstream {
                provider: name.into(),
                base_url: base.clone(),
                provider_credentials: json!({"type":"api_key","env":{(env_key):key}}),
                ..Default::default()
            };
            let mut content = vec![json!({"type":"text","text":"query"})];
            if name == "baseten" {
                content.push(
                    json!({"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}),
                );
            }
            let mut body = json!({"model":id,"stream":stream,"stream_options":{"include_usage":true},
                "reasoning_effort":if stream { "xhigh" } else { "off" },"max_tokens":32,
                "messages":[{"role":"system","content":"system"},{"role":"user","content":content}],
                "tools":[{"type":"function","function":{"name":"fixture"}}]});
            if name == "baseten" {
                body["messages"].as_array_mut().unwrap().extend([
                    json!({"role":"assistant","content":"Previous answer","reasoning_content":"unsigned summary",
                        "tool_calls":[{"type":"function","id":"prior|fc_prior","function":{"name":"fixture","arguments":"{}"}}]}),
                    json!({"role":"tool","tool_call_id":"prior|fc_prior","content":"result"}),
                ]);
            }
            let result = super::super::response(&gateway, &upstream, "chat", body)
                .await
                .unwrap();
            assert_eq!(result.status(), 200);
            let result = result.text().await.unwrap();
            assert!(
                result.contains("analysis")
                    && result.contains("answer")
                    && result.contains("\"total_tokens\":6")
            );
            if stream {
                assert!(result.ends_with("data: [DONE]\n\n"));
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
