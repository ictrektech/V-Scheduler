use super::*;
use anyhow::{Context, Result};
use aws_sdk_bedrockruntime::{
    Client as BedrockClient,
    config::{Credentials, Region, Token, retry::RetryConfig},
    primitives::Blob,
    types::*,
};
use aws_smithy_runtime_api::client::{
    auth::http::HTTP_BEARER_AUTH_SCHEME_ID,
    http::{
        HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector, http_client_fn,
    },
    orchestrator::HttpRequest,
    result::ConnectorError,
};
use aws_smithy_types::{Document, Number, body::SdkBody};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

const ID: &str = "amazon-bedrock";
const PROTOCOL: &str = "bedrock-converse-stream";
const BEARER: &str = "AWS_BEARER_TOKEN_BEDROCK";
const ENV: &[&str] = &[
    BEARER,
    "AWS_PROFILE",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "AWS_BEDROCK_SKIP_AUTH",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AWS_CONFIG_FILE",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_ARN",
    "AWS_ROLE_SESSION_NAME",
    "AWS_EC2_METADATA_DISABLED",
    "AWS_USE_FIPS_ENDPOINT",
    "AWS_USE_DUALSTACK_ENDPOINT",
    "AWS_BEDROCK_FORCE_HTTP1",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    id: String,
    base_url: String,
    max_tokens: u64,
    reasoning: bool,
    input: Vec<String>,
    #[serde(default)]
    thinking_level_map: Value,
}

fn catalog() -> &'static [Model] {
    static CATALOG: OnceLock<Vec<Model>> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("bedrock-catalog.json")).unwrap())
}

fn model_for(id: &Value) -> Option<&'static Model> {
    catalog()
        .iter()
        .find(|model| id.as_str() == Some(model.id.as_str()))
}

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == ID
        && upstream.provider_credentials["type"] != "oauth"
        && credential_environment_supported(upstream, ENV)
}

fn bearer(upstream: &Upstream) -> Option<&str> {
    provider_key_from_env(upstream, &[BEARER]).ok()
}

fn configured(upstream: &Upstream) -> bool {
    let configured_env = |key| environment_value(upstream, key).is_some();
    bearer(upstream).is_some()
        || [
            "AWS_PROFILE",
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "AWS_WEB_IDENTITY_TOKEN_FILE",
            "AWS_BEDROCK_SKIP_AUTH",
        ]
        .iter()
        .any(|key| configured_env(key))
        || configured_env("AWS_ACCESS_KEY_ID") && configured_env("AWS_SECRET_ACCESS_KEY")
}

pub(super) async fn call(
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    if !configured(upstream) {
        return Err(upstream_failure(
            401,
            "native provider credentials are missing or incomplete",
        ));
    }
    if operation == "models" {
        let models: Vec<_> = catalog().iter().map(|model| {
            let mut capabilities=vec!["chat","completion","tools"];
            if model.input.iter().any(|input|input=="image") {capabilities.push("vision");}
            if model.reasoning {capabilities.push("thinking");}
            json!({"id":model.id,"kind":"chat","capabilities":capabilities,"endpoints":["chat_completions"]})
        }).collect();
        return Ok(native_stream::response(
            200,
            "application/json",
            json!({"models":models,"catalog":true}).to_string(),
        ));
    }
    let model = model_for(&body["model"])
        .ok_or_else(|| Failure::new(404, "model is absent from native provider catalog"))?;
    let metadata = json!({"api":PROTOCOL,"id":model.id,"provider":ID});
    let context = crate::provider_adapter::context(&body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    let options = crate::provider_adapter::options(&body, &metadata)
        .map_err(|error| Failure::new(400, &error))?;
    if !model.input.iter().any(|input| input == "image")
        && context["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|message| {
                message["content"]
                    .as_array()
                    .is_some_and(|content| content.iter().any(|part| part["type"] == "image"))
            })
    {
        return Err(Failure::new(
            400,
            "native model does not accept image input",
        ));
    }

    let executable = std::env::var_os("V_SCHEDULER_ADAPTER_BINARY")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| Failure::new(503, "Rust provider adapter executable unavailable"))?;
    let mut process = tokio::process::Command::new(executable);
    process
        .arg("bedrock-provider")
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let profile = environment_value(upstream, "AWS_PROFILE").is_some();
    for &key in ENV {
        if profile
            && matches!(
                key,
                "AWS_ACCESS_KEY_ID" | "AWS_SECRET_ACCESS_KEY" | "AWS_SESSION_TOKEN"
            )
        {
            continue;
        }
        if let Some(value) = environment_value(upstream, key) {
            process.env(key, value);
        }
    }
    let mut child = process
        .spawn()
        .map_err(|_| Failure::new(503, "native provider runtime unavailable"))?;
    let input = json!({"model":model.id,"base_url":upstream.base_url,"bearer":bearer(upstream),
        "context":context,"options":options});
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(input.to_string().as_bytes())
        .await
        .map_err(|_| Failure::new(502, "native provider input failed"))?;
    drop(stdin);
    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut lines = reader.lines();
    let code = tokio::time::timeout(Duration::from_secs(120), lines.next_line())
        .await
        .map_err(|_| Failure::new(504, "native provider response timed out"))?
        .ok()
        .flatten()
        .and_then(|line| line.parse::<u16>().ok())
        .ok_or_else(|| Failure::new(502, "native provider response failed"))?;
    if code != 200 {
        return Err(upstream_failure(code, "native provider request failed"));
    }
    let stream =
        futures_util::stream::unfold((lines, child), |(mut lines, mut child)| async move {
            match lines.next_line().await {
                Ok(Some(line)) => Some((
                    Ok::<_, std::io::Error>(format!("data: {line}\n\n")),
                    (lines, child),
                )),
                Ok(None) => {
                    let _ = child.wait().await;
                    None
                }
                Err(error) => Some((Err(error), (lines, child))),
            }
        });
    let result =
        native_stream::response(200, "text/event-stream", reqwest::Body::wrap_stream(stream));
    native_stream::translate(result, body, Ok).await
}

fn document(value: &Value) -> Document {
    match value {
        Value::Null => Document::Null,
        Value::Bool(flag) => Document::Bool(*flag),
        Value::Number(number) => Document::Number(if let Some(value) = number.as_u64() {
            Number::PosInt(value)
        } else if let Some(value) = number.as_i64() {
            Number::NegInt(value)
        } else {
            Number::Float(number.as_f64().unwrap_or_default())
        }),
        Value::String(text) => Document::String(text.clone()),
        Value::Array(values) => Document::Array(values.iter().map(document).collect()),
        Value::Object(fields) => Document::Object(
            fields
                .iter()
                .filter(|(key, _)| !key.is_empty())
                .map(|(key, value)| (key.clone(), document(value)))
                .collect(),
        ),
    }
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn image(value: &Value) -> Result<ImageBlock> {
    let format = match string(&value["mimeType"]) {
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/png" => ImageFormat::Png,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        _ => anyhow::bail!("unsupported image format"),
    };
    let data = STANDARD.decode(string(&value["data"]))?;
    Ok(ImageBlock::builder()
        .format(format)
        .source(ImageSource::Bytes(Blob::new(data)))
        .build()?)
}

fn normalized_tool_id(value: &Value) -> String {
    string(value)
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

fn tool_result(value: &Value) -> Result<ContentBlock> {
    let items = value["content"].as_array().context("invalid tool result")?;
    let mut content = Vec::new();
    for item in items {
        if item["type"] == "image" {
            content.push(ToolResultContentBlock::Image(image(item)?));
        } else if let Some(text) = item["text"].as_str().filter(|text| !text.is_empty()) {
            content.push(ToolResultContentBlock::Text(text.to_owned()));
        }
    }
    if content.is_empty() {
        content.push(ToolResultContentBlock::Text("(no tool output)".into()));
    }
    let detected = if value["isError"] == true {
        ToolResultStatus::Error
    } else {
        ToolResultStatus::Success
    };
    Ok(ContentBlock::ToolResult(
        ToolResultBlock::builder()
            .tool_use_id(normalized_tool_id(&value["toolCallId"]))
            .set_content(Some(content))
            .status(detected)
            .build()?,
    ))
}

fn messages(context: &Value) -> Result<(Vec<SystemContentBlock>, Vec<Message>)> {
    let mut system = Vec::new();
    let mut turns: Vec<(ConversationRole, Vec<ContentBlock>)> = Vec::new();
    for entry in context["messages"]
        .as_array()
        .context("invalid conversation history")?
    {
        let role = string(&entry["role"]);
        if role == "system" {
            if let Some(text) = entry["content"].as_str().filter(|text| !text.is_empty()) {
                system.push(SystemContentBlock::Text(text.to_owned()));
            }
            continue;
        }
        let mut blocks = Vec::new();
        if role == "toolResult" {
            blocks.push(tool_result(entry)?);
        } else {
            for block in entry["content"]
                .as_array()
                .context("invalid conversation turn")?
            {
                match string(&block["type"]) {
                    "text" => {
                        if let Some(text) = block["text"]
                            .as_str()
                            .filter(|text| !text.trim().is_empty())
                        {
                            blocks.push(ContentBlock::Text(text.to_owned()));
                        }
                    }
                    "image" => blocks.push(ContentBlock::Image(image(block)?)),
                    "toolCall" => blocks.push(ContentBlock::ToolUse(
                        ToolUseBlock::builder()
                            .tool_use_id(normalized_tool_id(&block["id"]))
                            .name(string(&block["name"]))
                            .input(document(&block["arguments"]))
                            .build()?,
                    )),
                    _ => {}
                }
            }
        }
        if blocks.is_empty() {
            continue;
        }
        let role = if role == "assistant" {
            ConversationRole::Assistant
        } else {
            ConversationRole::User
        };
        if let Some((_, content)) = turns.last_mut().filter(|(prior, _)| *prior == role) {
            content.extend(blocks);
        } else {
            turns.push((role, blocks));
        }
    }
    let turns = turns
        .into_iter()
        .map(|(role, content)| {
            Message::builder()
                .role(role)
                .set_content(Some(content))
                .build()
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok((system, turns))
}

fn tools(context: &Value) -> Result<Option<ToolConfiguration>> {
    let mut declared = Vec::new();
    for tool in context["tools"].as_array().into_iter().flatten() {
        declared.push(Tool::ToolSpec(
            ToolSpecification::builder()
                .name(string(&tool["name"]))
                .set_description(
                    tool["description"]
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned),
                )
                .input_schema(ToolInputSchema::Json(document(&tool["parameters"])))
                .build()?,
        ));
    }
    if declared.is_empty() {
        Ok(None)
    } else {
        Ok(Some(
            ToolConfiguration::builder()
                .set_tools(Some(declared))
                .build()?,
        ))
    }
}

fn additional(model: &Model, options: &Value, region: &str) -> Option<Document> {
    let level = options["reasoning"].as_str().filter(|_| model.reasoning)?;
    let mapped = model.thinking_level_map[level]
        .as_str()
        .unwrap_or(if level == "minimal" { "low" } else { level });
    let id = model.id.as_str();
    let wire = if id.contains("gpt-oss") {
        json!({"reasoning_effort":if matches!(mapped,"xhigh"|"max") {"high"} else {mapped}})
    } else if id.contains("gpt-") {
        json!({"reasoning":{"effort":mapped}})
    } else if id.contains("anthropic.claude") {
        let adaptive = [
            "claude-opus-4-6",
            "claude-opus-4-7",
            "claude-opus-4-8",
            "claude-opus-5",
            "claude-sonnet-4-6",
            "claude-sonnet-5",
            "claude-fable",
            "claude-haiku-5",
        ]
        .iter()
        .any(|name| id.contains(name));
        let mut response = if adaptive {
            json!({"thinking":{"type":"adaptive"},"output_config":{"effort":mapped}})
        } else {
            let budget = match level {
                "minimal" => 1024,
                "low" => 2048,
                "medium" => 8192,
                _ => 16384,
            };
            json!({"thinking":{"type":"enabled","budget_tokens":budget},"anthropic_beta":["interleaved-thinking-2025-05-14"]})
        };
        if !region.starts_with("us-gov-")
            && !id.starts_with("us-gov.")
            && !id.starts_with("arn:aws-us-gov:")
        {
            response["thinking"]["display"] = json!("summarized");
        }
        response
    } else {
        return None;
    };
    Some(document(&wire))
}

fn region_for(base: &str) -> Option<String> {
    let url = reqwest::Url::parse(base).ok()?;
    let host = url.host_str()?;
    let name = host
        .strip_prefix("bedrock-runtime.")
        .or_else(|| host.strip_prefix("bedrock-runtime-fips."))?;
    name.strip_suffix(".amazonaws.com")
        .or_else(|| name.strip_suffix(".amazonaws.com.cn"))
        .map(str::to_owned)
}

fn selection(model: &Model, base: &str) -> (Option<String>, Option<String>) {
    let explicit_region = std::env::var("AWS_REGION")
        .ok()
        .or_else(|| std::env::var("AWS_DEFAULT_REGION").ok());
    let profile = std::env::var_os("AWS_PROFILE").is_some();
    let base = if base.is_empty() {
        model.base_url.as_str()
    } else {
        base
    };
    let endpoint_region = region_for(base);
    let endpoint = (endpoint_region.is_none() || explicit_region.is_none() && !profile)
        .then_some(base.to_owned());
    let arn = if model.id.starts_with("arn:aws") {
        let mut fields = model.id.split(':');
        fields
            .nth(2)
            .filter(|service| *service == "bedrock")
            .and_then(|_| fields.next())
            .map(str::to_owned)
    } else {
        None
    };
    let region = arn
        .or(explicit_region)
        .or(endpoint_region.filter(|_| endpoint.is_some()))
        .or_else(|| (!profile).then_some("us-east-1".into()));
    (region, endpoint)
}

#[derive(Debug)]
struct Http1Transport(reqwest::Client);

impl HttpConnector for Http1Transport {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let client = self.0.clone();
        HttpConnectorFuture::new(async move {
            let request = request
                .try_into_http1x()
                .map_err(|error| ConnectorError::user(Box::new(error)))?;
            let (parts, body) = request.into_parts();
            let body = body.bytes().ok_or_else(|| {
                ConnectorError::user("Bedrock request payload is not buffered".into())
            })?;
            let reply = client
                .request(parts.method, parts.uri.to_string())
                .headers(parts.headers)
                .body(body.to_vec())
                .send()
                .await
                .map_err(|error| {
                    if error.is_timeout() {
                        ConnectorError::timeout(Box::new(error.without_url()))
                    } else {
                        ConnectorError::io(Box::new(error.without_url()))
                    }
                })?;
            let response: axum::http::Response<reqwest::Body> = reply.into();
            response
                .map(SdkBody::from_body_1_x)
                .try_into()
                .map_err(|error| ConnectorError::other(Box::new(error), None))
        })
    }
}

fn proxy_env(key: &str) -> Option<String> {
    [key.to_owned(), key.to_ascii_uppercase()]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
}

fn proxy_bypassed(target: &reqwest::Url, rules: &str) -> bool {
    let host = target
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']']);
    let port = target.port_or_known_default();
    if rules == "*" {
        return true;
    }
    rules
        .split(|c: char| c == ',' || c.is_whitespace())
        .any(|rule| {
            let (domain, rule_port) = if let Some((domain, suffix)) = rule.split_once(']') {
                (
                    domain.trim_start_matches('['),
                    suffix.strip_prefix(':').and_then(|p| p.parse::<u16>().ok()),
                )
            } else if let Some((domain, suffix)) = rule
                .rsplit_once(':')
                .filter(|(host, _)| !host.contains(':'))
            {
                (domain, suffix.parse::<u16>().ok())
            } else {
                (rule, None)
            };
            let domain = domain
                .trim_start_matches('*')
                .trim_start_matches('.')
                .to_ascii_lowercase();
            !domain.is_empty()
                && (rule_port.is_none() || rule_port == port)
                && (host == domain
                    || host
                        .strip_suffix(&domain)
                        .is_some_and(|prefix| prefix.ends_with('.')))
        })
}

fn http1_client_from_env() -> Result<Option<SharedHttpClient>> {
    let all_proxy = proxy_env("all_proxy");
    let http = proxy_env("http_proxy").or_else(|| all_proxy.clone());
    let https = proxy_env("https_proxy").or(all_proxy);
    let force = std::env::var("AWS_BEDROCK_FORCE_HTTP1").as_deref() == Ok("1");
    if http.is_none() && https.is_none() && !force {
        return Ok(None);
    }
    http1_client(http, https, proxy_env("no_proxy").unwrap_or_default()).map(Some)
}

fn http1_client(
    http: Option<String>,
    https: Option<String>,
    bypass: String,
) -> Result<SharedHttpClient> {
    let parse = |scheme: &str, value: String| {
        let url = if value.contains("://") {
            value
        } else {
            format!("{scheme}://{value}")
        };
        reqwest::Url::parse(&url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
            .context("invalid Bedrock HTTP proxy configuration")
    };
    let http = http.map(|value| parse("http", value)).transpose()?;
    let https = https.map(|value| parse("https", value)).transpose()?;
    let proxy = reqwest::Proxy::custom(move |target| {
        if !proxy_bypassed(target, &bypass) {
            return match target.scheme() {
                "http" => http.clone(),
                "https" => https.clone(),
                _ => None,
            };
        }
        None
    });
    let client = reqwest::Client::builder()
        .http1_only()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .proxy(proxy)
        .build()?;
    let connector = SharedHttpConnector::new(Http1Transport(client));
    Ok(http_client_fn(move |_, _| connector.clone()))
}

async fn session(
    model: &Model,
    request: &Value,
    transport: Option<SharedHttpClient>,
) -> (BedrockClient, String) {
    let (region, endpoint) = selection(model, string(&request["base_url"]));
    let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .retry_config(RetryConfig::disabled());
    if let Some(region) = region {
        loader = loader.region(Region::new(region));
    }
    let config = loader.load().await;
    let region = config
        .region()
        .map_or("us-east-1", Region::as_ref)
        .to_owned();
    let mut config = aws_sdk_bedrockruntime::config::Builder::from(&config);
    if let Some(client) = transport {
        config = config.http_client(client);
    }
    if let Some(endpoint) = endpoint {
        config = config.endpoint_url(endpoint);
    }
    if std::env::var("AWS_BEDROCK_SKIP_AUTH").as_deref() == Ok("1") {
        config = config.credentials_provider(Credentials::new(
            "dummy-access-key",
            "dummy-secret-key",
            None,
            None,
            "scheduler-proxy",
        ));
    } else if let Some(token) = request["bearer"].as_str() {
        config = config
            .bearer_token(Token::new(token, None))
            .auth_scheme_preference([HTTP_BEARER_AUTH_SCHEME_ID]);
    }
    (BedrockClient::from_conf(config.build()), region)
}

async fn send_frame(output: &mut (impl AsyncWriteExt + Unpin), frame: Value) -> Result<()> {
    output.write_all(format!("{frame}\n").as_bytes()).await?;
    output.flush().await?;
    Ok(())
}

fn stop(reason: &StopReason) -> Option<&'static str> {
    match reason {
        StopReason::EndTurn | StopReason::StopSequence => Some("stop"),
        StopReason::MaxTokens | StopReason::ModelContextWindowExceeded => Some("length"),
        StopReason::ToolUse => Some("tool_calls"),
        _ => None,
    }
}

async fn inference(
    request: Value,
    mut output: impl AsyncWriteExt + Unpin,
    transport: Option<SharedHttpClient>,
) -> Result<()> {
    let model = model_for(&request["model"]).context("unknown model")?;
    let (system, messages) = match messages(&request["context"]) {
        Ok(value) => value,
        Err(_) => {
            output.write_all(b"400\n").await?;
            return Ok(());
        }
    };
    let tools = match tools(&request["context"]) {
        Ok(value) => value,
        Err(_) => {
            output.write_all(b"400\n").await?;
            return Ok(());
        }
    };
    let (client, region) = session(model, &request, transport).await;
    let max_tokens = request["options"]["maxTokens"]
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
        .or_else(|| {
            model
                .id
                .contains("anthropic.claude")
                .then_some(model.max_tokens as i32)
        });
    let inference = InferenceConfiguration::builder()
        .set_temperature(
            request["options"]["temperature"]
                .as_f64()
                .map(|value| value as f32),
        )
        .set_max_tokens(max_tokens)
        .build();
    let result = client
        .converse_stream()
        .model_id(&model.id)
        .set_messages(Some(messages))
        .set_system((!system.is_empty()).then_some(system))
        .set_tool_config(tools)
        .inference_config(inference)
        .set_additional_model_request_fields(additional(model, &request["options"], &region))
        .send()
        .await;
    let mut stream = match result {
        Ok(result) => result.stream,
        Err(error) => {
            let status = error
                .raw_response()
                .map_or(502, |response| response.status().as_u16());
            output.write_all(format!("{status}\n").as_bytes()).await?;
            return Ok(());
        }
    };
    output.write_all(b"200\n").await?;
    output.flush().await?;
    let mut finish = None;
    let mut usage = Value::Null;
    loop {
        let event = match stream.recv().await {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(_) => {
                send_frame(&mut output, json!({"error":true})).await?;
                return Ok(());
            }
        };
        match event {
            ConverseStreamOutput::ContentBlockDelta(event) => {
                let index = event.content_block_index();
                let delta = match event.delta() {
                    Some(ContentBlockDelta::Text(text)) => json!({"content":text}),
                    Some(ContentBlockDelta::ReasoningContent(
                        ReasoningContentBlockDelta::Text(text),
                    )) => json!({"reasoning_content":text}),
                    Some(ContentBlockDelta::ToolUse(tool)) => {
                        json!({"tool_calls":[{"index":index,"function":{"arguments":tool.input()}}]})
                    }
                    _ => continue,
                };
                send_frame(&mut output, json!({"choices":[{"delta":delta}]})).await?;
            }
            ConverseStreamOutput::ContentBlockStart(event) => {
                if let Some(ContentBlockStart::ToolUse(tool)) = event.start() {
                    send_frame(&mut output,json!({"choices":[{"delta":{"tool_calls":[{"index":event.content_block_index(),
                        "id":tool.tool_use_id(),"function":{"name":tool.name()}}]}}]})).await?;
                }
            }
            ConverseStreamOutput::MessageStop(event) => finish = stop(event.stop_reason()),
            ConverseStreamOutput::Metadata(event) => {
                if let Some(tokens) = event.usage() {
                    let cached = tokens.cache_read_input_tokens().unwrap_or_default();
                    let written = tokens.cache_write_input_tokens().unwrap_or_default();
                    usage = json!({"prompt_tokens":tokens.input_tokens().saturating_add(cached).saturating_add(written),
                        "completion_tokens":tokens.output_tokens(),"prompt_tokens_details":{"cached_tokens":cached}});
                }
            }
            _ => {}
        }
    }
    let frame = if let Some(finish) = finish {
        json!({"choices":[{"finish_reason":finish}],"usage":usage,"done":true,"confirm_tools":true})
    } else {
        json!({"error":true})
    };
    send_frame(&mut output, frame).await
}

pub(crate) async fn run_child() -> Result<()> {
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take((24 << 20) + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > 24 << 20 {
        anyhow::bail!("provider request too big");
    }
    let request = serde_json::from_slice(&bytes)?;
    let transport = match http1_client_from_env() {
        Ok(transport) => transport,
        Err(_) => {
            let mut output = tokio::io::stdout();
            output.write_all(b"502\n").await?;
            output.flush().await?;
            return Ok(());
        }
    };
    tokio::time::timeout(
        Duration::from_secs(120),
        inference(request, tokio::io::stdout(), transport),
    )
    .await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checksum(bytes: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    }

    fn event(name: &str, payload: Value) -> Vec<u8> {
        let mut headers = Vec::new();
        for (key, value) in [
            (":message-type", "event"),
            (":event-type", name),
            (":content-type", "application/json"),
        ] {
            headers.push(key.len() as u8);
            headers.extend_from_slice(key.as_bytes());
            headers.push(7);
            headers.extend_from_slice(&(value.len() as u16).to_be_bytes());
            headers.extend_from_slice(value.as_bytes());
        }
        let payload = payload.to_string();
        let total = 16 + headers.len() + payload.len();
        let mut frame = Vec::new();
        frame.extend_from_slice(&(total as u32).to_be_bytes());
        frame.extend_from_slice(&(headers.len() as u32).to_be_bytes());
        frame.extend_from_slice(&checksum(&frame).to_be_bytes());
        frame.extend_from_slice(&headers);
        frame.extend_from_slice(payload.as_bytes());
        frame.extend_from_slice(&checksum(&frame).to_be_bytes());
        frame
    }

    #[tokio::test]
    async fn uses_the_aws_sdk_for_bedrock_bearer_auth_and_binary_events() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture=Router::new().fallback(axum::routing::post(
            |headers:HeaderMap,uri:axum::http::Uri,version:axum::http::Version,axum::Json(body):axum::Json<Value>|async move {
                assert_eq!(headers["authorization"],"Bearer fixture-bearer");
                if uri.host() == Some("bedrock.fixture.invalid") {
                    assert_eq!(version, axum::http::Version::HTTP_11);
                    assert_eq!(headers["host"], "bedrock.fixture.invalid");
                }
                assert!(uri.path().starts_with("/model/amazon.nova-lite-v1"));
                assert!(uri.path().ends_with("/converse-stream"));
                assert_eq!(body["messages"][0]["content"][0]["text"],"Question");
                assert_eq!(body["inferenceConfig"]["maxTokens"],64);
                let frames:Vec<_>=[
                    event("messageStart",json!({"role":"assistant"})),
                    event("contentBlockDelta",json!({"contentBlockIndex":0,"delta":{"text":"Bedrock reply"}})),
                    event("messageStop",json!({"stopReason":"end_turn"})),
                    event("metadata",json!({"usage":{"inputTokens":9,"outputTokens":3,"totalTokens":12,"cacheReadInputTokens":5},
                        "metrics":{"latencyMs":15}})),
                ].into_iter().flatten().collect();
                ([( "content-type", "application/vnd.amazon.eventstream")],frames)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let cases = [
            (base.as_str(), None),
            (
                "http://bedrock.fixture.invalid",
                Some(http1_client(Some(base.clone()), None, "".into()).unwrap()),
            ),
            (
                base.as_str(),
                Some(
                    http1_client(Some("http://127.0.0.1:1".into()), None, "127.0.0.1".into())
                        .unwrap(),
                ),
            ),
        ];
        for (endpoint, transport) in cases {
            let mut output = Vec::new();
            inference(json!({
                "model":"amazon.nova-lite-v1:0","base_url":endpoint,"bearer":"fixture-bearer",
                "context":{"messages":[{"role":"user","content":[{"type":"text","text":"Question"}]}]},
                "options":{"maxTokens":64},
            }),&mut output,transport).await.unwrap();
            let output = String::from_utf8(output).unwrap();
            let mut lines = output.lines();
            assert_eq!(lines.next(), Some("200"), "{endpoint}");
            let frames: Vec<Value> = lines
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(frames[0]["choices"][0]["delta"]["content"], "Bedrock reply");
            assert_eq!(frames[1]["usage"]["prompt_tokens"], 14);
            assert_eq!(frames[1]["done"], true);
        }
        server.abort();
    }
}
