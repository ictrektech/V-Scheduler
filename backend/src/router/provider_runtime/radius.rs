use super::*;
use crate::provider_adapter::{CredentialFile, context, options};

const ID: &str = "radius";
const KEY: &str = "RADIUS_API_KEY";
const CACHE: &str = "PI_CACHE_RETENTION";
const ORIGIN: &str = "https://radius.pi.dev";
const BASE: &str = "https://radius.pi.dev/v1";
const CATALOG_LIMIT: usize = 4 << 20;

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == ID && credential_environment_supported(upstream, &[KEY, CACHE])
}

async fn access(gateway: &Gateway, upstream: &Upstream, origin: &str) -> Api<String> {
    if upstream.provider_credentials["type"] != "oauth" {
        return provider_key_from_env(upstream, &[KEY]).map(str::to_owned);
    }
    let lock = auth_lock(scope(upstream));
    let _guard = lock.lock().await;
    let file = CredentialFile::new(credential_path(gateway, upstream));
    let store_unavailable = || Failure::new(503, "provider credential store unavailable");
    let stored = file.read().map_err(|_| store_unavailable())?;
    let credential = if stored.is_null() {
        &upstream.provider_credentials
    } else {
        &stored
    };
    let missing = || upstream_failure(401, "native provider credentials are missing or incomplete");
    let access = credential["access"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(missing)?;
    let now = chrono::Utc::now().timestamp_millis();
    if credential["expires"]
        .as_i64()
        .is_some_and(|expires| expires > now)
    {
        return Ok(access.to_owned());
    }
    let refresh = credential["refresh"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(missing)?;
    let response = gateway
        .client
        .post(format!("{origin}/v1/oauth/token"))
        .timeout(Duration::from_secs(30))
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", "pi-gateway"),
            ("refresh_token", refresh),
        ])
        .send()
        .await
        .map_err(transport)?;
    if !response.status().is_success() {
        return Err(upstream_failure(
            401,
            "native provider authorization requires renewal",
        ));
    }
    let value = read_json(response, 64 << 10).await?;
    let access = value["access_token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(missing)?;
    let refresh = value["refresh_token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(missing)?;
    let expiration = value["expires_in"]
        .as_i64()
        .filter(|value| *value > 0)
        .ok_or_else(missing)?;
    let expires = now
        .saturating_add(expiration.saturating_mul(1000))
        .saturating_sub(60_000);
    let stored = json!({"type":"oauth","access":access,"refresh":refresh,"expires":expires,"scope":value["scope"]});
    file.write(&stored).map_err(|_| store_unavailable())?;
    Ok(access.to_owned())
}

fn transport(error: reqwest::Error) -> Failure {
    Failure::new(
        if error.is_timeout() { 504 } else { 502 },
        "native provider request failed",
    )
}

fn valid_model(model: &Value) -> bool {
    model["id"].is_string()
        && model["name"].is_string()
        && model["reasoning"].is_boolean()
        && model["input"].is_array()
        && model["cost"].is_object()
        && model["contextWindow"].is_number()
        && model["maxTokens"].is_number()
}

async fn discover(gateway: &Gateway, origin: &str, key: &str) -> Api<(String, Vec<Value>)> {
    let response = gateway
        .client
        .get(format!("{origin}/v1/config"))
        .bearer_auth(key)
        .header("accept", "application/json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(transport)?;
    if !response.status().is_success() {
        return Err(upstream_failure(
            response.status().as_u16(),
            "native provider model discovery failed",
        ));
    }
    let config = read_json(response, CATALOG_LIMIT).await?;
    let invalid = || Failure::new(502, "invalid native provider catalog");
    let base = reqwest::Url::parse(config["baseUrl"].as_str().ok_or_else(invalid)?)
        .map_err(|_| invalid())?;
    if !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.host_str().is_none()
    {
        return Err(invalid());
    }
    let models = config["models"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .filter(|model| valid_model(model))
        .cloned()
        .collect();
    Ok((base.to_string(), models))
}

fn models(entries: &[Value]) -> Value {
    let rows: Vec<_> = entries.iter().map(|model| {
        let mut capabilities = vec!["chat","completion","tools"];
        if model["input"].as_array().is_some_and(|input|input.iter().any(|media|media=="image")) { capabilities.push("vision"); }
        if model["reasoning"] == true { capabilities.push("thinking"); }
        json!({"id":model["id"],"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
    }).collect();
    json!({"models":rows,"catalog":true})
}

fn baseline_has(model: &Value) -> bool {
    static MODELS: OnceLock<Vec<String>> = OnceLock::new();
    MODELS
        .get_or_init(|| serde_json::from_str(include_str!("radius-catalog.json")).unwrap())
        .iter()
        .any(|id| model == id.as_str())
}

fn usage(event: &Value) -> Value {
    let input = event["input"].as_u64().unwrap_or(0);
    let cached = event["cacheRead"].as_u64().unwrap_or(0);
    let write = event["cacheWrite"].as_u64().unwrap_or(0);
    json!({"prompt_tokens":input.saturating_add(cached).saturating_add(write),
        "completion_tokens":event["output"].as_u64().unwrap_or(0),
        "prompt_tokens_details":{"cached_tokens":cached,"cache_write_tokens":write}})
}

#[derive(Default)]
struct Events {
    content: std::collections::BTreeMap<u64, String>,
    reasoning: std::collections::BTreeMap<u64, String>,
    len: usize,
}

impl Events {
    fn decode(&mut self, value: Value) -> Result<Value, ()> {
        let index = value["contentIndex"].as_u64();
        let delta = match value["type"].as_str() {
            Some("text_delta" | "text_end" | "thinking_delta" | "thinking_end") => {
                let kind = value["type"].as_str().unwrap();
                let reasoning = kind.starts_with("thinking");
                let history = if reasoning {
                    &mut self.reasoning
                } else {
                    &mut self.content
                };
                let part = history.entry(index.ok_or(())?).or_default();
                if kind.ends_with("_end") {
                    let content = value["content"].as_str().ok_or(())?;
                    self.len = self
                        .len
                        .saturating_sub(part.len())
                        .saturating_add(content.len());
                    if self.len > native_stream::MAX_OUTPUT {
                        return Err(());
                    }
                    *part = content.to_owned();
                    return Ok(json!({}));
                }
                let delta = value["delta"].as_str().ok_or(())?;
                self.len = self.len.saturating_add(delta.len());
                if self.len > native_stream::MAX_OUTPUT {
                    return Err(());
                }
                part.push_str(delta);
                let field = if reasoning {
                    "reasoning_content"
                } else {
                    "content"
                };
                json!({(field):delta})
            }
            Some("toolcall_start") => {
                json!({"tool_calls":[{"index":index.ok_or(())?,"id":value["id"],
                "function":{"name":value["toolName"]}}]})
            }
            Some("toolcall_delta") => json!({"tool_calls":[{"index":index.ok_or(())?,
                "function":{"arguments":value["delta"]}}]}),
            Some("toolcall_end") => {
                let arguments = value["toolCall"]["arguments"].clone();
                if !arguments.is_object() {
                    return Err(());
                }
                json!({"tool_calls":[{"index":index.ok_or(())?,"confirmed":true,"function":{
                    "complete_arguments":arguments}}]})
            }
            Some("done") => {
                let reason = match value["reason"].as_str() {
                    Some("stop") => "stop",
                    Some("length") => "length",
                    Some("toolUse") => "tool_calls",
                    _ => return Err(()),
                };
                return Ok(
                    json!({"choices":[{"finish_reason":reason}],"usage":usage(&value["usage"]),
                    "complete_text":self.content.values().cloned().collect::<String>(),
                    "complete_reasoning":self.reasoning.values().cloned().collect::<String>(),
                    "done":true,"confirm_tools":true}),
                );
            }
            Some("error") => return Err(()),
            _ => return Ok(json!({})),
        };
        Ok(json!({"choices":[{"delta":delta}]}))
    }
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    call_at(gateway, upstream, operation, body, ORIGIN).await
}

async fn call_at(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
    origin: &str,
) -> Api<reqwest::Response> {
    let key = access(gateway, upstream, origin).await?;
    if operation == "models" {
        let (_, meta) = discover(gateway, origin, &key).await?;
        return Ok(native_stream::response(
            200,
            "application/json",
            models(&meta).to_string(),
        ));
    }
    let model = &body["model"];
    let base = if baseline_has(model) {
        BASE.to_owned()
    } else {
        let (base, meta) = discover(gateway, origin, &key).await?;
        if !meta.iter().any(|entry| entry["id"] == *model) {
            return Err(Failure::new(
                404,
                "model is absent from native provider catalog",
            ));
        }
        base
    };
    let base = if upstream.base_url.is_empty() || upstream.base_url == BASE {
        &base
    } else {
        &upstream.base_url
    };
    let info = json!({"api":"pi-messages","provider":ID,"id":model});
    let context = context(&body, &info).map_err(|error| Failure::new(400, &error))?;
    let options = options(&body, &info).map_err(|error| Failure::new(400, &error))?;
    let mut parameters = json!({});
    for field in ["temperature", "maxTokens", "reasoning"] {
        if let Some(value) = options.get(field) {
            parameters[field] = value.clone();
        }
    }
    if environment_value(upstream, CACHE) == Some("long") {
        parameters["cacheRetention"] = json!("long");
    }
    let response = gateway
        .client
        .post(format!("{}/messages", base.trim_end_matches('/')))
        .bearer_auth(key)
        .header("accept", "text/event-stream")
        .timeout(Duration::from_secs(120))
        .json(&json!({"model":model,"context":context,"options":parameters}))
        .send()
        .await
        .map_err(transport)?;
    let mut events = Events::default();
    native_stream::translate(response, body, move |value| events.decode(value)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Form, Json, Router,
        routing::{get, post},
    };
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    #[tokio::test]
    async fn refreshes_radius_oauth_once_and_preserves_final_events() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let refreshes = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route("/v1/oauth/token",post({
                let refreshes=refreshes.clone();
                move |Form(fields): Form<HashMap<String,String>>| {
                    let refreshes=refreshes.clone();
                    async move {
                        assert_eq!(fields["grant_type"],"refresh_token");
                        assert_eq!(fields["client_id"],"pi-gateway");
                        assert_eq!(fields["refresh_token"],"first-refresh");
                        refreshes.fetch_add(1,Relaxed);
                        Json(json!({"access_token":"new-fixture","refresh_token":"next-refresh","expires_in":3600}))
                    }
                }
            }))
            .route("/v1/config",get({
                let origin=origin.clone();
                move |headers: HeaderMap| {
                    let origin=origin.clone();
                    async move {
                        assert_eq!(headers["authorization"],"Bearer new-fixture");
                        Json(json!({"baseUrl":format!("{origin}/v1"),"models":[{"id":"fixture-model","name":"Fixture",
                            "reasoning":true,"input":["text","image"],"cost":{},"contextWindow":4096,"maxTokens":128}]}))
                    }
                }
            }))
            .route("/v1/messages",post(|headers: HeaderMap,Json(body): Json<Value>|async move {
                assert_eq!(headers["authorization"],"Bearer new-fixture");
                assert_eq!(body["model"],"fixture-model");
                assert_eq!(body["options"],json!({"maxTokens":32,"reasoning":"low","cacheRetention":"long"}));
                assert_eq!(body["context"]["messages"][0]["role"],"user");
                let frames=[
                    json!({"type":"thinking_delta","contentIndex":0,"delta":"plan"}),
                    json!({"type":"thinking_end","contentIndex":0,"content":"final plan"}),
                    json!({"type":"text_delta","contentIndex":1,"delta":"answer"}),
                    json!({"type":"text_end","contentIndex":1,"content":"final answer"}),
                    json!({"type":"toolcall_start","contentIndex":2,"id":"tool-1","toolName":"query"}),
                    json!({"type":"toolcall_delta","contentIndex":2,"delta":"{\"raw\":1}"}),
                    json!({"type":"toolcall_end","contentIndex":2,"toolCall":{"id":"tool-1","name":"query","arguments":{"confirmed":1}}}),
                    json!({"type":"done","reason":"toolUse","usage":{"input":3,"output":4,"cacheRead":1,"cacheWrite":2}}),
                ];
                ([("content-type","text/event-stream")],frames.iter().map(|frame|format!("data: {frame}\n\n")).collect::<String>())
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: ID.into(),
            provider_credentials: json!({"type":"oauth","access":"old-fixture","refresh":"first-refresh","expires":1,"env":{(CACHE):"long"}}),
            ..Default::default()
        };
        let input = json!({"model":"fixture-model","max_tokens":32,"reasoning_effort":"low","stream":true,
            "messages":[{"role":"user","content":"Question"}]});
        let (catalog, stream) = tokio::join!(
            call_at(&gateway, &upstream, "models", Value::Null, &origin),
            call_at(&gateway, &upstream, "chat", input.clone(), &origin)
        );
        let catalog: Value = catalog.unwrap().json().await.unwrap();
        assert_eq!(catalog["models"][0]["id"], "fixture-model");
        let text = stream.unwrap().text().await.unwrap();
        assert!(text.contains("answer") && text.ends_with("data: [DONE]\n\n"));
        let mut input = input;
        input["stream"] = json!(false);
        let response: Value = call_at(&gateway, &upstream, "chat", input, &origin)
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let message = &response["choices"][0]["message"];
        assert_eq!(message["content"], "final answer");
        assert_eq!(message["reasoning_content"], "final plan");
        assert_eq!(
            message["tool_calls"][0]["function"]["arguments"],
            r#"{"confirmed":1}"#
        );
        assert_eq!(response["usage"]["total_tokens"], 10);
        assert_eq!(refreshes.load(Relaxed), 1);
        assert_eq!(
            std::fs::metadata(credential_path(&gateway, &upstream))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
