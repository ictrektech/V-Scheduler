use super::*;
use crate::provider_adapter::{context, options};
use serde::Deserialize;

const PROVIDER: &str = "anthropic";
const DEFAULT_BASE: &str = "https://api.anthropic.com";
const AUTH_TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const ENV_KEYS: [&str; 2] = ["ANTHROPIC_OAUTH_TOKEN", "ANTHROPIC_API_KEY"];
pub(super) const OPENROUTER: &str = "openrouter";
const OPENROUTER_KEY: &str = "OPENROUTER_API_KEY";

enum Auth<'a> {
    Key(&'a str),
    Bearer(&'a str),
    Cloudflare(cloudflare::Access<'a>),
    Copilot(copilot::Access),
    Kimi(String),
    Federated(String),
    OAuth(String),
}

fn endpoint(provider: &str) -> Option<(&'static str, &'static str)> {
    match provider {
        PROVIDER => Some((DEFAULT_BASE, ENV_KEYS[1])),
        OPENROUTER => Some(("https://openrouter.ai/api", OPENROUTER_KEY)),
        kimi::ID => Some(("https://api.kimi.com/coding", kimi::ENV[0])),
        "minimax" => Some(("https://api.minimax.io/anthropic", "MINIMAX_API_KEY")),
        "minimax-cn" => Some(("https://api.minimaxi.com/anthropic", "MINIMAX_CN_API_KEY")),
        cloudflare::GATEWAY => Some(("", cloudflare::KEY)),
        "fireworks" => Some(("https://api.fireworks.ai/inference", "FIREWORKS_API_KEY")),
        "vercel-ai-gateway" => Some(("https://ai-gateway.vercel.sh", "AI_GATEWAY_API_KEY")),
        copilot::ID => Some((copilot::BASE, copilot::KEY)),
        _ => opencode::origin(provider).map(|origin| (origin, opencode::KEY)),
    }
}

fn auth(upstream: &Upstream) -> Api<Auth<'_>> {
    if upstream.provider == cloudflare::GATEWAY {
        return cloudflare::credentials(upstream).map(Auth::Cloudflare);
    }
    if upstream.provider == OPENROUTER {
        return openrouter_key(upstream).map(Auth::Key);
    }
    if upstream.provider != PROVIDER {
        let (_, key) = endpoint(&upstream.provider)
            .ok_or_else(|| Failure::new(400, "unknown native provider"))?;
        return provider_key_from_env(upstream, &[key]).map(Auth::Key);
    }
    if let Ok(key) = provider_key(upstream) {
        return Ok(Auth::Key(key));
    }
    if let Some(token) = environment_value(upstream, AUTH_TOKEN) {
        return Ok(Auth::Bearer(token));
    }
    provider_key_from_env(upstream, &ENV_KEYS).map(Auth::Key)
}

pub(super) fn openrouter_key(upstream: &Upstream) -> Api<&str> {
    if upstream.provider_credentials["type"] == "oauth" {
        return upstream.provider_credentials["access"]
            .as_str()
            .filter(|access| !access.is_empty())
            .ok_or_else(|| {
                upstream_failure(401, "native provider credentials are missing or incomplete")
            });
    }
    provider_key_from_env(upstream, &[OPENROUTER_KEY])
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    id: String,
    max_tokens: u64,
    #[serde(default)]
    temperature_unsupported: bool,
    #[serde(default)]
    adaptive: bool,
    #[serde(default)]
    extended_effort: bool,
    #[serde(default)]
    small_context: bool,
    provider: Option<String>,
    context: Option<u64>,
    #[serde(default)]
    text_only: bool,
    #[serde(default)]
    omit_disabled: bool,
    #[serde(default)]
    effort: Value,
    #[serde(default)]
    no_eager_input: bool,
    #[serde(default)]
    no_tool_cache: bool,
    #[serde(default)]
    no_thinking: bool,
    #[serde(default)]
    managed_effort: bool,
    #[serde(default)]
    mid_conversation_system: bool,
    #[serde(default)]
    fallback_models: Vec<String>,
}

impl Model {
    fn provider(&self) -> &str {
        self.provider.as_deref().unwrap_or(PROVIDER)
    }
}

fn catalog() -> &'static [Model] {
    static CATALOG: OnceLock<Vec<Model>> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("anthropic-catalog.json")).unwrap())
}

fn model_for(provider: &str, body: &Value) -> Option<&'static Model> {
    catalog()
        .iter()
        .find(|model| body["model"] == model.id && model.provider() == provider)
}

pub(super) fn supports(upstream: &Upstream, operation: &str, body: &Value) -> bool {
    let Some((_, env_key)) = endpoint(&upstream.provider) else {
        return false;
    };
    let anthropic = upstream.provider == PROVIDER;
    let keys = [env_key];
    let allowed = if anthropic {
        &[
            AUTH_TOKEN,
            ENV_KEYS[0],
            ENV_KEYS[1],
            anthropic_federation::ENV[0],
            anthropic_federation::ENV[1],
            anthropic_federation::ENV[2],
            anthropic_federation::ENV[3],
            anthropic_federation::ENV[4],
        ][..]
    } else {
        cloudflare::env(&upstream.provider).unwrap_or(&keys)
    };
    let credentials = match upstream.provider.as_str() {
        copilot::ID => copilot::supports(upstream),
        kimi::ID => credential_environment_supported(upstream, kimi::ENV),
        PROVIDER | OPENROUTER => credential_environment_supported(upstream, allowed),
        _ => {
            upstream.provider_credentials["type"] != "oauth"
                && credential_environment_supported(upstream, allowed)
        }
    };
    if !credentials {
        return false;
    }
    if operation == "models" {
        return !matches!(
            upstream.provider.as_str(),
            cloudflare::GATEWAY
                | "fireworks"
                | opencode::ZEN
                | opencode::GO
                | copilot::ID
                | OPENROUTER
        );
    }
    model_for(&upstream.provider, body).is_some()
}

pub(super) fn model_rows(provider: &str) -> Vec<Value> {
    catalog().iter().filter(|model| model.provider() == provider).map(|model| {
        let mut capabilities = vec!["chat", "completion", "tools"];
        if !model.text_only { capabilities.push("vision"); }
        if !model.no_thinking { capabilities.push("thinking"); }
        json!({"id":model.id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
    }).collect()
}

fn tool_id(value: &Value) -> String {
    value
        .as_str()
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

fn wire_block(block: &Value) -> Value {
    match block["type"].as_str() {
        Some("image") => json!({"type":"image","source":{
            "type":"base64","media_type":block["mimeType"],"data":block["data"]
        }}),
        Some("toolCall") => json!({"type":"tool_use","id":tool_id(&block["id"]),
            "name":block["name"],"input":block["arguments"]}),
        Some("thinking") => json!({"type":"text","text":block["thinking"]}),
        _ => block.clone(),
    }
}

struct Thinking<'a> {
    tokens: u64,
    mode: Value,
    effort: Option<&'a str>,
    interleaved: bool,
}

fn thinking<'a>(context: &Value, options: &Value, model: &'a Model) -> Thinking<'a> {
    let window: u64 = model.context.unwrap_or(if model.small_context {
        200_000
    } else {
        1_000_000
    });
    let available = window
        .saturating_sub(estimated_tokens(context) + 4_096)
        .max(1);
    let tokens = options["maxTokens"]
        .as_u64()
        .unwrap_or(model.max_tokens)
        .clamp(1, available);
    if model.no_thinking {
        return Thinking {
            tokens,
            mode: Value::Null,
            effort: None,
            interleaved: false,
        };
    }
    match options["reasoning"].as_str() {
        None => Thinking {
            tokens,
            mode: if model.omit_disabled {
                Value::Null
            } else {
                json!({"type":"disabled"})
            },
            effort: None,
            interleaved: false,
        },
        Some(level) if model.adaptive => {
            let effort = model.effort[level].as_str().unwrap_or(match level {
                "minimal" | "low" => "low",
                "medium" => "medium",
                "xhigh" if model.extended_effort => "xhigh",
                "max" if model.provider() == PROVIDER => "max",
                _ => "high",
            });
            Thinking {
                tokens,
                mode: json!({"type":"adaptive","display":"summarized"}),
                effort: Some(effort),
                interleaved: false,
            }
        }
        Some(level) => {
            let budget = match level {
                "minimal" => 1024,
                "low" => 2048,
                "medium" => 8192,
                _ => 16384,
            };
            let tokens = (tokens + budget).min(model.max_tokens).min(available);
            let budget = budget.min(tokens.saturating_sub(1024));
            Thinking {
                tokens,
                mode: json!({"type":"enabled","budget_tokens":if budget > 0 { budget } else { 1024 },
                "display":"summarized"}),
                effort: None,
                interleaved: true,
            }
        }
    }
}

fn request(body: &Value, model: &Model) -> Api<Value> {
    let metadata = json!({"api":"anthropic-messages","provider":model.provider(),"id":model.id,"vision":!model.text_only});
    let context = context(body, &metadata).map_err(|error| Failure::new(400, &error))?;
    let options = options(body, &metadata).map_err(|error| Failure::new(400, &error))?;
    let cache = json!({"type":"ephemeral"});
    let mut system = Vec::new();
    let mut pending_system = Vec::new();
    let mut conversation_started = false;
    let mut messages: Vec<Value> = Vec::new();
    for message in context["messages"].as_array().unwrap() {
        let role = message["role"].as_str().unwrap();
        if role == "system" {
            let text = message["content"].as_str().unwrap();
            if !text.is_empty() {
                if model.mid_conversation_system && conversation_started {
                    pending_system.push(json!({
                        "role":"system","content":[{"type":"text","text":text}]
                    }));
                } else {
                    system.push(text);
                }
            }
            continue;
        }
        conversation_started = true;
        let mut blocks: Vec<_> = message["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(wire_block)
            .filter(|block| {
                block["type"] != "text"
                    || !block["text"].as_str().unwrap_or_default().trim().is_empty()
            })
            .collect();
        let role = if role == "toolResult" {
            blocks = vec![
                json!({"type":"tool_result","tool_use_id":tool_id(&message["toolCallId"]),
                "content":blocks,"is_error":message["isError"]}),
            ];
            "user"
        } else {
            role
        };
        if blocks.is_empty() {
            continue;
        }
        if role == "assistant" {
            // Keep tool results adjacent to the preceding tool call.
            messages.append(&mut pending_system);
        }
        if let Some(last) = messages.last_mut().filter(|last| last["role"] == role) {
            last["content"].as_array_mut().unwrap().extend(blocks);
        } else {
            messages.push(json!({"role":role,"content":blocks}));
        }
    }
    messages.append(&mut pending_system);
    if let Some(last) = messages
        .last_mut()
        .filter(|last| last["role"] == "user" || last["role"] == "system")
    {
        last["content"].as_array_mut().unwrap().last_mut().unwrap()["cache_control"] =
            cache.clone();
    }
    let thinking = thinking(&context, &options, model);
    let mut request =
        json!({"model":model.id,"messages":messages,"stream":true,"max_tokens":thinking.tokens});
    if !thinking.mode.is_null() {
        request["thinking"] = thinking.mode;
    }
    if let Some(effort) = thinking.effort {
        request["output_config"] = json!({"effort":effort});
    }
    let mut betas = Vec::new();
    if thinking.interleaved {
        betas.push("interleaved-thinking-2025-05-14");
    }
    if model.managed_effort {
        request["thinking"] = json!({"type":"adaptive","display":"summarized",
            "block_binding":{"prefix_mismatch_behavior":"drop_block"}});
        request["output_config"] = json!({"effort":"high"});
        request["messages"].as_array_mut().unwrap().push(json!({
            "role":"system","content":[],"output_config":{"effort":thinking.effort.unwrap_or("high")}
        }));
        betas.extend([
            "mid-conversation-output-config-2026-07-01",
            "thinking-binding-controls-2026-08-01",
        ]);
    }
    if !model.fallback_models.is_empty() {
        request["fallbacks"] = Value::Array(
            model
                .fallback_models
                .iter()
                .map(|model| json!({"model":model}))
                .collect(),
        );
        betas.push("server-side-fallback-2026-07-01");
    }
    if !system.is_empty() {
        request["system"] =
            json!([{"type":"text","text":system.join("\n\n"),"cache_control":cache}]);
    }
    if let Some(temperature) = options.get("temperature").filter(|_| {
        !model.temperature_unsupported
            && !model.managed_effort
            && (model.no_thinking || options["reasoning"].is_null())
    }) {
        request["temperature"] = temperature.clone();
    }
    if let Some(tools) = context["tools"].as_array() {
        let mut wire: Vec<_> = tools.iter().map(|tool| {
            let schema = &tool["parameters"];
            let mut wire = json!({"name":tool["name"],"description":tool["description"],
                "input_schema":{"type":"object","properties":schema.get("properties").cloned().unwrap_or_else(|| json!({})),
                    "required":schema.get("required").cloned().unwrap_or_else(|| json!([]))}});
            if !model.no_eager_input { wire["eager_input_streaming"] = json!(true); }
            wire
        }).collect();
        if let Some(last) = wire.last_mut().filter(|_| !model.no_tool_cache) {
            last["cache_control"] = cache;
        }
        if model.no_eager_input && !wire.is_empty() {
            betas.insert(0, "fine-grained-tool-streaming-2025-05-14");
        }
        request["tools"] = json!(wire);
    }
    if !betas.is_empty() {
        request["betas"] = json!(betas);
    }
    Ok(request)
}

fn usage(value: &Value) -> Value {
    let mut usage = json!({});
    if let Some(output) = value["output_tokens"].as_u64() {
        usage["completion_tokens"] = json!(output);
    }
    if let Some(input) = value["input_tokens"].as_u64() {
        let cached = value["cache_read_input_tokens"].as_u64().unwrap_or(0);
        let written = value["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        usage["prompt_tokens"] = json!(input.saturating_add(cached).saturating_add(written));
        usage["prompt_tokens_details"] =
            json!({"cached_tokens":cached,"cache_write_tokens":written});
    }
    usage
}

fn translate(value: Value) -> Result<Value, ()> {
    let block = &value["content_block"];
    let delta = &value["delta"];
    let index = &value["index"];
    let output = match value["type"].as_str() {
        Some("message_start") => json!({"usage":usage(&value["message"]["usage"])}),
        Some("content_block_start") if block["type"] == "tool_use" => {
            let arguments = block["input"]
                .as_object()
                .filter(|input| !input.is_empty())
                .map(|_| block["input"].to_string())
                .unwrap_or_default();
            json!({"choices":[{"delta":{"tool_calls":[{"index":index,"id":block["id"],
                "function":{"name":block["name"],"arguments":arguments}}]}}]})
        }
        Some("content_block_start") if block["type"] == "text" && block["text"] != "" => {
            json!({"choices":[{"delta":{"content":block["text"]}}]})
        }
        Some("content_block_delta") => {
            let converted = match delta["type"].as_str() {
                Some("text_delta") => json!({"content":delta["text"]}),
                Some("thinking_delta") => json!({"reasoning_content":delta["thinking"]}),
                Some("input_json_delta") => json!({"tool_calls":[{"index":index,
                    "function":{"arguments":delta["partial_json"]}}]}),
                _ => json!({}),
            };
            json!({"choices":[{"delta":converted}]})
        }
        Some("message_delta") => {
            let finish = match delta["stop_reason"].as_str() {
                None => Value::Null,
                Some("end_turn" | "pause_turn" | "stop_sequence") => json!("stop"),
                Some("max_tokens") => json!("length"),
                Some("tool_use") => json!("tool_calls"),
                _ => return Err(()),
            };
            json!({"choices":[{"finish_reason":finish}],"usage":usage(&value["usage"])})
        }
        Some("message_stop") => json!({"done":true}),
        Some("error") => return Err(()),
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
    let auth = match upstream.provider.as_str() {
        copilot::ID => Auth::Copilot(copilot::access(gateway, upstream).await?),
        kimi::ID if upstream.provider_credentials["type"] == "oauth" => {
            Auth::Kimi(kimi::access(gateway, upstream).await?)
        }
        PROVIDER if upstream.provider_credentials["type"] == "oauth" => {
            Auth::OAuth(anthropic_oauth::access(gateway, upstream).await?)
        }
        _ => match auth(upstream) {
            Ok(auth) => auth,
            Err(error) if upstream.provider == PROVIDER => {
                let federation =
                    anthropic_federation::Federation::configured(upstream).ok_or(error)?;
                let base = if upstream.base_url.is_empty() {
                    DEFAULT_BASE
                } else {
                    &upstream.base_url
                };
                Auth::Federated(federation.access(gateway, upstream, base).await?)
            }
            Err(error) => return Err(error),
        },
    };
    if operation == "models" {
        return Ok(native_stream::response(
            200,
            "application/json",
            json!({"models":model_rows(&upstream.provider),"catalog":true}).to_string(),
        ));
    }
    let model = model_for(&upstream.provider, &body)
        .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let base = if let Auth::Copilot(access) = &auth {
        if !access.allows(&body["model"]) {
            return Err(Failure::new(
                404,
                "model is absent from native provider catalog",
            ));
        }
        access.base.clone()
    } else if let Auth::Cloudflare(cloud) = &auth {
        cloud.base(upstream, "anthropic")
    } else if upstream.base_url.is_empty() {
        endpoint(&upstream.provider)
            .ok_or_else(|| Failure::new(400, "unknown native provider"))?
            .0
            .to_owned()
    } else {
        upstream.base_url.clone()
    };
    let base = base.trim_end_matches('/');
    let base = if upstream.provider == OPENROUTER {
        base.strip_suffix("/v1").unwrap_or(base)
    } else {
        base
    };
    let mut body_wire = request(&body, model)?;
    let oauth = matches!(auth, Auth::Federated(_) | Auth::OAuth(_));
    let subscription = match &auth {
        Auth::OAuth(token) => anthropic_oauth::subscription_token(token),
        Auth::Key(key) if upstream.provider == PROVIDER => anthropic_oauth::subscription_token(key),
        _ => false,
    };
    let mut tool_names = Vec::new();
    if subscription {
        anthropic_oauth::wire_body(&mut body_wire);
        tool_names.extend(
            body["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned)),
        );
    }
    let mut request = gateway
        .client
        .post(format!("{base}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .timeout(Duration::from_secs(120));
    request = match auth {
        Auth::Key(key) if subscription => request.bearer_auth(key),
        Auth::Key(key) => request.header("x-api-key", key),
        Auth::Bearer(token) => request.bearer_auth(token),
        Auth::Cloudflare(access) => access.authenticate(request),
        Auth::Copilot(access) => access.authenticate(request, &body),
        Auth::Kimi(token) => request.header("x-api-key", token),
        Auth::Federated(token) | Auth::OAuth(token) => request.bearer_auth(token),
    };
    let mut betas: Vec<_> = body_wire["betas"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if subscription {
        request = request
            .header("user-agent", "claude-cli/2.1.280")
            .header("x-app", "cli")
            .header("anthropic-dangerous-direct-browser-access", "true");
        betas.splice(0..0, ["claude-code-20250219", "oauth-2025-04-20"]);
    } else if oauth {
        betas.push("oauth-2025-04-20");
    }
    if !betas.is_empty() {
        request = request.header("anthropic-beta", betas.join(","));
    }
    body_wire.as_object_mut().unwrap().remove("betas");
    let response = request.json(&body_wire).send().await.map_err(|error| {
        Failure::new(
            if error.is_timeout() { 504 } else { 502 },
            "native provider request failed",
        )
    })?;
    let mut received_content = false;
    native_stream::translate(response, body, move |mut event| {
        if event["type"] == "content_block_start" {
            if event["content_block"]["type"] == "fallback" {
                return if received_content {
                    Err(())
                } else {
                    Ok(json!({}))
                };
            }
            received_content = true;
            if subscription {
                anthropic_oauth::restore_tool_name(&mut event, &tool_names);
            }
        }
        translate(event)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn uses_saved_subscription_credentials_on_the_messages_transport() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/v1/messages", axum::routing::post(
            |headers: HeaderMap, axum::Json(wire): axum::Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer sk-ant-oat-fixture");
                assert!(!headers.contains_key("x-api-key"));
                assert_eq!(headers["x-app"], "cli");
                assert!(headers["anthropic-beta"].to_str().unwrap().contains("oauth-2025-04-20"));
                assert_eq!(wire["system"][1]["text"], "Project instruction");
                assert_eq!(wire["tools"][0]["name"], "Read");
                let frames = [
                    json!({"type":"content_block_start","index":0,
                        "content_block":{"type":"tool_use","id":"call_fixture","name":"Read","input":{"file":"fixture"}}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
                    json!({"type":"message_stop"}),
                ];
                ([("content-type", "text/event-stream")],frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>())
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: PROVIDER.into(),
            base_url: base,
            provider_credentials: json!({"type":"oauth","access":"sk-ant-oat-fixture",
                "refresh":"fixture-refresh","expires":4_102_444_800_000i64}),
            ..Default::default()
        };
        let body = json!({"model":"claude-haiku-4-5","messages":[
            {"role":"system","content":"Project instruction"},{"role":"user","content":"Read the fixture"}],
            "tools":[{"type":"function","function":{"name":"read","parameters":{"type":"object"}}}]});
        let result = super::super::response(&gateway, &upstream, "chat", body)
            .await
            .unwrap();
        assert_eq!(result.status(), 200);
        let output: Value = result.json().await.unwrap();
        assert_eq!(
            output["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
            "read"
        );
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn direct_claude_models_preserve_tool_adjacency_and_honor_catalog_features() {
        let body = json!({"model":"claude-fable-5-1","reasoning_effort":"xhigh","messages":[
            {"role":"system","content":"Initial instruction"},
            {"role":"user","content":"Look it up"},
            {"role":"assistant","tool_calls":[{"type":"function","id":"call_1",
                "function":{"name":"lookup","arguments":"{}"}}]},
            {"role":"developer","content":"New instruction"},
            {"role":"tool","tool_call_id":"call_1","content":"Found"},
            {"role":"assistant","reasoning_content":"Prior reasoning","content":"Done"}
        ]});
        let wire = request(&body, model_for(PROVIDER, &body).unwrap()).unwrap();
        assert_eq!(wire["system"][0]["text"], "Initial instruction");
        assert_eq!(wire["messages"][1]["content"][0]["id"], "call_1");
        assert_eq!(wire["messages"][2]["content"][0]["tool_use_id"], "call_1");
        assert_eq!(wire["messages"][3]["content"][0]["text"], "New instruction");
        assert_eq!(
            wire["messages"][4]["content"][0],
            json!({"type":"text","text":"Prior reasoning"})
        );
        assert_eq!(wire["messages"][5]["output_config"]["effort"], "xhigh");
        let mut older = body.clone();
        older["model"] = json!("claude-haiku-4-5");
        let wire = request(&older, model_for(PROVIDER, &older).unwrap()).unwrap();
        assert_eq!(
            wire["system"][0]["text"],
            "Initial instruction\n\nNew instruction"
        );
        let mut fable = body;
        fable["model"] = json!("claude-fable-5");
        let wire = request(&fable, model_for(PROVIDER, &fable).unwrap()).unwrap();
        assert_eq!(
            wire["fallbacks"],
            json!([{"model":"claude-opus-4-8"},{"model":"claude-opus-5"}])
        );
        assert_eq!(wire["betas"], json!(["server-side-fallback-2026-07-01"]));
    }

    #[tokio::test]
    async fn openrouter_discovers_both_catalogs_and_sends_messages_with_stored_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/v1/", listener.local_addr().unwrap());
        let fixture = Router::new().route("/api/v1/messages", axum::routing::post(
            |headers: HeaderMap, axum::Json(wire): axum::Json<Value>| async move {
                assert_eq!(headers["x-api-key"], "openrouter-fixture");
                assert_eq!(wire["model"], "anthropic/claude-fable-5.1");
                assert_eq!(wire["system"][0]["text"], "First\n\nSecond");
                assert_eq!(wire["thinking"]["block_binding"]["prefix_mismatch_behavior"], "drop_block");
                assert_eq!(wire["output_config"]["effort"], "high");
                assert_eq!(wire["messages"][1]["output_config"]["effort"], "low");
                assert!(wire.get("temperature").is_none());
                assert!(headers["anthropic-beta"].to_str().unwrap().contains("thinking-binding-controls"));
                let frames = [
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"OpenRouter reply"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ];
                ([("content-type", "text/event-stream")], frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>())
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let mut upstream = Upstream {
            provider: OPENROUTER.into(),
            base_url: base,
            provider_credentials: json!({"env":{"OPENROUTER_API_KEY":"openrouter-fixture"}}),
            ..Default::default()
        };
        let catalog: Value = super::super::response(&gateway, &upstream, "models", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rows = catalog["models"].as_array().unwrap();
        assert_eq!(rows.len(), 401);
        assert_eq!(
            rows.iter()
                .filter(|row| row["id"] == "anthropic/claude-fable-5.1")
                .count(),
            1
        );
        for stream in [false, true] {
            if stream {
                upstream.provider_credentials = json!({"type":"oauth","access":"openrouter-fixture",
                    "refresh":"fixture-refresh","expires":4_102_444_800_000i64});
            }
            let body = json!({"model":"anthropic/claude-fable-5.1","messages":[
                {"role":"system","content":"First"},{"role":"user","content":"Hi"},
                {"role":"developer","content":"Second"}],
                "temperature":0.5,"max_tokens":64,"reasoning_effort":"low","stream":stream});
            let result = super::super::response(&gateway, &upstream, "chat", body)
                .await
                .unwrap();
            assert_eq!(result.status(), 200);
            let output = result.text().await.unwrap();
            assert!(output.contains("OpenRouter reply"));
            assert_eq!(output.contains("data: [DONE]"), stream);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn discovers_vercel_chat_models_and_preserves_model_specific_sampling() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/v1/messages", axum::routing::post(
            |headers: HeaderMap, axum::Json(wire): axum::Json<Value>| async move {
                assert_eq!(headers["x-api-key"], "vercel-fixture");
                assert_eq!(headers["anthropic-version"], "2023-06-01");
                assert_eq!(wire["model"], "alibaba/qwen3-coder");
                assert!(wire.get("thinking").is_none());
                assert_eq!(wire["temperature"], 0.5);
                let frames = [
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Vercel reply"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                ];
                ([( "content-type", "text/event-stream")], frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>())
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: "vercel-ai-gateway".into(),
            base_url: base,
            provider_credentials: json!({"env":{"AI_GATEWAY_API_KEY":"vercel-fixture"}}),
            ..Default::default()
        };
        let catalog: Value = super::super::response(&gateway, &upstream, "models", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let models = catalog["models"].as_array().unwrap();
        assert_eq!(models.len(), 252);
        let capabilities =
            |id: &str| &models.iter().find(|row| row["id"] == id).unwrap()["capabilities"];
        assert!(
            !capabilities("alibaba/qwen3-coder")
                .as_array()
                .unwrap()
                .contains(&json!("thinking"))
        );
        assert!(
            capabilities("alibaba/qwen-3-14b")
                .as_array()
                .unwrap()
                .contains(&json!("thinking"))
        );
        for stream in [false, true] {
            let body = json!({"model":"alibaba/qwen3-coder","messages":[{"role":"user","content":"Hi"}],
                "temperature":0.5,"max_tokens":64,"reasoning_effort":"high","stream":stream});
            let result = super::super::response(&gateway, &upstream, "chat", body)
                .await
                .unwrap();
            assert_eq!(result.status(), 200);
            let output = result.text().await.unwrap();
            assert!(output.contains("Vercel reply"));
            assert_eq!(output.contains("data: [DONE]"), stream);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sends_fireworks_tool_streaming_beta_without_unsupported_tool_fields() {
        let body = json!({"model":"accounts/fireworks/models/deepseek-v4p1-flash","max_tokens":128,
            "reasoning_effort":"low","messages":[{"role":"user","content":"Question"}],
            "tools":[{"type":"function","function":{"name":"lookup"}}]});
        let model = model_for("fireworks", &body).unwrap();
        let wire = request(&body, model).unwrap();
        assert_eq!(wire["output_config"]["effort"], "low");
        assert_eq!(
            wire["betas"],
            json!(["fine-grained-tool-streaming-2025-05-14"])
        );
        assert!(wire["tools"][0].get("eager_input_streaming").is_none());
        assert!(wire["tools"][0].get("cache_control").is_none());
    }

    #[tokio::test]
    async fn routes_minimax_and_kimi_anthropic_messages_using_regional_keys() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/v1/messages", axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["anthropic-version"], "2023-06-01");
                match headers["x-api-key"].to_str().unwrap() {
                    "kimi-fixture" => {
                        assert_eq!(body["model"], "k3");
                        assert_eq!(body["messages"][0]["content"][1]["source"]["data"], "AA==");
                        if body["thinking"].is_object() {
                            assert_eq!(body["thinking"]["type"], "adaptive");
                            assert_eq!(body["output_config"]["effort"], "max");
                            assert_eq!(body["max_tokens"], 128);
                        } else {
                            assert_eq!(body["temperature"], 0.3);
                            assert!(body.get("thinking").is_none());
                        }
                    }
                    "minimax-fixture" | "minimax-cn-fixture" => {
                        assert_eq!(body["model"], "MiniMax-M2.7");
                        assert_eq!(body["thinking"]["type"], "enabled");
                        assert_eq!(headers["anthropic-beta"], "interleaved-thinking-2025-05-14");
                    }
                    _ => panic!("unexpected fixture credentials"),
                };
                let frames = [
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"answer"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ];
                let output: String = frames.iter().map(|frame| format!("data: {frame}\n\n")).collect();
                ([("content-type","text/event-stream")],output)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        for (provider, model, env_key, key, effort, stream) in [
            (
                "kimi-coding",
                "k3",
                "KIMI_API_KEY",
                "kimi-fixture",
                "off",
                false,
            ),
            (
                "kimi-coding",
                "k3",
                "KIMI_API_KEY",
                "kimi-fixture",
                "max",
                true,
            ),
            (
                "minimax",
                "MiniMax-M2.7",
                "MINIMAX_API_KEY",
                "minimax-fixture",
                "low",
                true,
            ),
            (
                "minimax-cn",
                "MiniMax-M2.7",
                "MINIMAX_CN_API_KEY",
                "minimax-cn-fixture",
                "low",
                false,
            ),
        ] {
            let upstream = Upstream {
                provider: provider.into(),
                base_url: base.clone(),
                provider_credentials: json!({"type":"api_key","env":{(env_key):key}}),
                ..Default::default()
            };
            let mut content = vec![json!({"type":"text","text":"Question"})];
            if provider == "kimi-coding" {
                content.push(
                    json!({"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}),
                );
            }
            let response = super::super::response(
                &gateway,
                &upstream,
                "chat",
                json!({
                    "model":model,"stream":stream,"reasoning_effort":effort,"max_tokens":128,
                    "temperature":0.3,"messages":[{"role":"user","content":content}],
                }),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 200);
            let text = response.text().await.unwrap();
            assert!(text.contains("answer"));
            if stream {
                assert!(text.ends_with("data: [DONE]\n\n"));
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maps_budget_and_adaptive_thinking_with_compatible_sampling() {
        let mut body = json!({
            "model":"claude-haiku-4-5","messages":[{"role":"user","content":"Question"}],
            "max_tokens":128,"reasoning_effort":"medium","temperature":0.4,
        });
        let first = request(&body, model_for(PROVIDER, &body).unwrap()).unwrap();
        assert_eq!(
            first["thinking"],
            json!({"type":"enabled","budget_tokens":7296,"display":"summarized"})
        );
        assert_eq!(first["max_tokens"], 8320);
        assert!(first.get("temperature").is_none());
        body["model"] = json!("claude-opus-4-7");
        body["reasoning_effort"] = json!("xhigh");
        let second = request(&body, model_for(PROVIDER, &body).unwrap()).unwrap();
        assert_eq!(second["thinking"]["type"], "adaptive");
        assert_eq!(second["output_config"]["effort"], "xhigh");
        assert_eq!(second["max_tokens"], 128);
        assert!(second.get("betas").is_none());
        assert!(second.get("temperature").is_none());
    }

    #[tokio::test]
    async fn preserves_messages_tools_usage_and_stream_completion() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().route("/v1/messages", axum::routing::post(
            |headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                match (headers.get("x-api-key"), headers.get("authorization")) {
                    (Some(key), None) => assert_eq!(key, "fixture-key"),
                    (None, Some(token)) => assert_eq!(token, "Bearer fixture-bearer"),
                    _ => panic!("unexpected Anthropic fixture credentials"),
                }
                assert_eq!(headers["anthropic-version"], "2023-06-01");
                assert_eq!(body["system"][0]["text"], "Instruction");
                assert_eq!(body["thinking"]["type"], "disabled");
                assert_eq!(body["messages"][0]["content"][1]["source"]["data"], "AA==");
                assert_eq!(body["tools"][0]["name"], "weather");
                assert_eq!(body["messages"][1]["content"][0]["id"], "earlier");
                assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "earlier");
                let frames = [
                    json!({"type":"message_start","message":{"usage":{"input_tokens":2,"cache_read_input_tokens":4,"cache_creation_input_tokens":8,"output_tokens":1}}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking"}}),
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"next","name":"weather","input":{}}}),
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":"}}),
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"Oslo\"}"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}),
                    json!({"type":"message_stop"}),
                ];
                let body: String = frames.iter().map(|frame| {
                    format!("event: {}\ndata: {frame}\n\n", frame["type"].as_str().unwrap())
                }).collect();
                ([( "content-type", "text/event-stream")], body)
            },
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let mut upstream = Upstream {
            provider: PROVIDER.into(),
            base_url: base,
            api_key: "fixture-key".into(),
            ..Default::default()
        };
        let mut body = json!({
            "model":"claude-sonnet-4-5","messages":[
                {"role":"system","content":"Instruction"},
                {"role":"user","content":[
                    {"type":"text","text":"Weather?"},
                    {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}
                ]},
                {"role":"assistant","tool_calls":[{"type":"function","id":"earlier","function":{"name":"weather","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"earlier","content":"sunny"}
            ],
            "tools":[{"type":"function","function":{"name":"weather"}}],
            "stream_options":{"include_usage":true}
        });
        let discovery = super::super::response(&gateway, &upstream, "models", json!({}))
            .await
            .unwrap();
        assert_eq!(discovery.status(), 200);
        assert!(
            discovery
                .text()
                .await
                .unwrap()
                .contains("claude-sonnet-4-5")
        );
        for stream in [false, true] {
            body["stream"] = json!(stream);
            if stream {
                upstream.api_key.clear();
                upstream.provider_credentials =
                    json!({"type":"api_key","env":{"ANTHROPIC_AUTH_TOKEN":"fixture-bearer"}});
            }
            let response = super::super::response(&gateway, &upstream, "chat", body.clone())
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            let result = response.text().await.unwrap();
            assert!(result.contains("Checking") && result.contains("Oslo"));
            assert!(result.contains("\"total_tokens\":17"));
            assert!(result.contains("\"cached_tokens\":4"));
            if stream {
                assert!(result.ends_with("data: [DONE]\n\n"));
            } else {
                let result: Value = serde_json::from_str(&result).unwrap();
                assert_eq!(result["choices"][0]["finish_reason"], "tool_calls");
                assert_eq!(
                    result["choices"][0]["message"]["tool_calls"][0]["id"],
                    "next"
                );
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
