//! OpenAI request and response translation at the native SDK boundary.
//! The SDK handles upstream transports and authentication. Its normalized
//! events are translated here so provider protocol rules live in Rust.
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
};

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn content(value: &Value) -> Result<Vec<Value>, String> {
    if let Some(text) = value.as_str() {
        return Ok(vec![json!({"type":"text","text":text})]);
    }
    value.as_array().ok_or("message content must be text or an array")?.iter().map(|block| {
        if block["type"] == "text" {
            if let Some(text) = block["text"].as_str() {
                return Ok(json!({"type":"text","text":text}));
            }
        }
        if block["type"] == "image_url" {
            let url = block["image_url"]["url"].as_str().unwrap_or_default();
            if let Some((mime, data)) = url.strip_prefix("data:image/").and_then(|url| url.split_once(";base64,")) {
                if !mime.is_empty() && mime.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
                    && !data.is_empty() && data.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=\r\n".contains(&b)) {
                    return Ok(json!({"type":"image","mimeType":format!("image/{mime}"),"data":data}));
                }
            }
            return Err("native provider images require a base64 data URL; use a transparent upstream for remote image URLs".into());
        }
        Err("unsupported content block".into())
    }).collect()
}

fn function(tool: &Value) -> Result<&str, String> {
    if tool["type"] == "function" {
        if let Some(name) = nonempty(&tool["function"]["name"]) {
            return Ok(name);
        }
    }
    Err("only function tools are supported".into())
}

fn values<'a>(value: &'a Value, error: &str) -> Result<&'a [Value], String> {
    if value.is_null() {
        return Ok(&[]);
    }
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| error.to_owned())
}

pub(crate) fn context(body: &Value, model: &Value) -> Result<Value, String> {
    let messages = body["messages"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or("messages must be a nonempty array")?;
    for key in [
        "audio",
        "prediction",
        "logprobs",
        "top_logprobs",
        "logit_bias",
        "modalities",
        "functions",
        "function_call",
    ] {
        if body.get(key).is_some() {
            return Err(format!(
                "{key} is not supported by the native provider adapter; use a transparent upstream"
            ));
        }
    }
    if body.get("n").is_some_and(|n| n.as_f64() != Some(1.0)) {
        return Err("native providers support n=1".into());
    }
    let mut names = HashMap::new();
    let mut translated = Vec::with_capacity(messages.len());
    for message in messages {
        if !message.is_object() {
            return Err("invalid message".into());
        }
        let timestamp = chrono::Utc::now().timestamp_millis();
        let item = match message["role"].as_str() {
            Some("system" | "developer") => {
                let blocks = content(&message["content"])?;
                let parts = blocks
                    .iter()
                    .map(|block| block["text"].as_str().ok_or("system messages require text"))
                    .collect::<Result<Vec<_>, _>>()?;
                json!({"role":"system","content":parts.join("\n"),"timestamp":timestamp})
            }
            Some("user") => {
                json!({"role":"user","content":content(&message["content"])?,"timestamp":timestamp})
            }
            Some("tool") => {
                let id = message["tool_call_id"].as_str().unwrap_or_default();
                let name = names
                    .get(id)
                    .copied()
                    .or_else(|| nonempty(&message["name"]))
                    .unwrap_or("tool");
                json!({"role":"toolResult","toolCallId":message["tool_call_id"],"toolName":name,
                       "content":content(&message["content"])?,"isError":false,"timestamp":timestamp})
            }
            Some("assistant") => {
                let mut blocks = if message["content"].is_null() {
                    Vec::new()
                } else {
                    content(&message["content"])?
                };
                if let Some(thinking) = message["reasoning_content"].as_str() {
                    blocks.insert(0, json!({"type":"thinking","thinking":thinking}));
                }
                let calls = values(&message["tool_calls"], "tool_calls must be an array")?;
                for tool in calls {
                    let name = function(tool)?;
                    let arguments = serde_json::from_str::<Value>(
                        nonempty(&tool["function"]["arguments"]).unwrap_or("{}"),
                    )
                    .map_err(|_| "invalid tool arguments")?;
                    blocks.push(json!({"type":"toolCall","id":tool["id"],"name":name,"arguments":arguments}));
                    if let Some(id) = tool["id"].as_str() {
                        names.insert(id, name);
                    }
                }
                json!({"role":"assistant","content":blocks,"api":model["api"],"provider":model["provider"],
                       "model":model["id"],"usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,
                       "cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},
                       "stopReason":if calls.is_empty() {"stop"} else {"toolUse"},"timestamp":timestamp})
            }
            _ => return Err("unsupported message role".into()),
        };
        translated.push(item);
    }
    let tools = values(&body["tools"], "tools must be an array")?.iter().map(|tool| {
        let name = function(tool)?;
        let f = &tool["function"];
        let parameters = if f["parameters"].is_null() { json!({"type":"object","properties":{}}) } else { f["parameters"].clone() };
        Ok::<_, String>(json!({"name":name,"description":f["description"].as_str().unwrap_or_default(),"parameters":parameters}))
    }).collect::<Result<Vec<_>, _>>()?;
    if tools.is_empty() {
        Ok(json!({"messages":translated}))
    } else {
        Ok(json!({"messages":translated,"tools":tools}))
    }
}

const OPENAI: [&str; 4] = [
    "openai-completions",
    "openai-responses",
    "azure-openai-responses",
    "openai-codex-responses",
];

pub(crate) fn options(body: &Value, model: &Value) -> Result<Value, String> {
    let mut options = json!({"maxRetries":0,"timeoutMs":120000,"transport":"sse"});
    if let Some(value) = body.get("temperature") {
        options["temperature"] = value.clone();
    }
    if let Some(value) = body
        .get("max_completion_tokens")
        .filter(|v| !v.is_null())
        .or_else(|| body.get("max_tokens"))
    {
        options["maxTokens"] = value.clone();
    }
    if let Some(value) = body.get("reasoning_effort") {
        match value.as_str() {
            Some("off") => {}
            Some("minimal" | "low" | "medium" | "high" | "xhigh" | "max") => {
                options["reasoning"] = value.clone()
            }
            _ => return Err("unsupported reasoning_effort".into()),
        }
    }
    let api = model["api"].as_str().unwrap_or_default();
    let mut sampling = Map::new();
    for key in [
        "top_p",
        "stop",
        "frequency_penalty",
        "presence_penalty",
        "seed",
        "response_format",
        "parallel_tool_calls",
        "tool_choice",
    ] {
        if let Some(value) = body.get(key) {
            if !OPENAI.contains(&api) {
                return Err(format!(
                    "{key} requires an OpenAI-compatible native provider or transparent upstream"
                ));
            }
            if matches!(key, "response_format" | "tool_choice") && api != "openai-completions" {
                return Err(format!(
                    "{key} requires the Chat Completions native API or a transparent upstream"
                ));
            }
            sampling.insert(key.to_owned(), value.clone());
        }
    }
    if !sampling.is_empty() {
        options["samplingParams"] = Value::Object(sampling);
    }
    Ok(options)
}

fn usage(value: &Value) -> Value {
    let n = |key: &str| value[key].as_u64().unwrap_or(0);
    let input = n("input")
        .saturating_add(n("cacheRead"))
        .saturating_add(n("cacheWrite"));
    json!({"prompt_tokens":input,"completion_tokens":n("output"),"total_tokens":input.saturating_add(n("output")),
           "prompt_tokens_details":{"cached_tokens":n("cacheRead")}})
}

fn finish_reason(reason: &Value) -> &'static str {
    match reason.as_str() {
        Some("toolUse") => "tool_calls",
        Some("length") => "length",
        _ => "stop",
    }
}

pub(crate) struct Adapter {
    id: String,
    body: Value,
    started: bool,
    tools: HashMap<u64, usize>,
}

impl Adapter {
    pub(crate) fn new(body: Value) -> Self {
        Self {
            id: format!("chatcmpl-{}", uuid::Uuid::new_v4()),
            body,
            started: false,
            tools: HashMap::new(),
        }
    }

    fn chunk(&self, delta: Value, reason: Value) -> Value {
        json!({"id":self.id,"object":"chat.completion.chunk","created":chrono::Utc::now().timestamp(),
               "model":self.body["model"],"choices":[{"index":0,"delta":delta,"finish_reason":reason}]})
    }

    fn sse(value: &Value) -> String {
        format!("data: {value}\n\n")
    }

    fn completion(&self, message: &Value) -> Value {
        let blocks = message["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let join = |kind: &str, key: &str| {
            blocks
                .iter()
                .filter(|block| block["type"] == kind)
                .filter_map(|block| block[key].as_str())
                .collect::<String>()
        };
        let text = join("text", "text");
        let thinking = join("thinking", "thinking");
        let calls: Vec<Value> = blocks
            .iter()
            .filter(|block| block["type"] == "toolCall")
            .map(|block| {
                json!({"id":block["id"],"type":"function",
                "function":{"name":block["name"],"arguments":block["arguments"].to_string()}})
            })
            .collect();
        let mut reply = json!({"role":"assistant","content":if text.is_empty() {Value::Null} else {json!(text)}});
        if !thinking.is_empty() {
            reply["reasoning_content"] = json!(thinking);
        }
        if !calls.is_empty() {
            reply["tool_calls"] = json!(calls);
        }
        json!({"id":self.id,"object":"chat.completion","created":chrono::Utc::now().timestamp(),"model":message["model"],
               "choices":[{"index":0,"message":reply,"finish_reason":finish_reason(&message["stopReason"])}],"usage":usage(&message["usage"])})
    }

    pub(crate) fn event(&mut self, event: &Value) -> Option<String> {
        let kind = event["type"].as_str()?;
        if self.body["stream"] != true {
            return (kind == "done").then(|| self.completion(&event["message"]).to_string());
        }
        let terminal = kind == "done";
        let delta = match kind {
            "text_delta" => json!({"content":event["delta"]}),
            "thinking_delta" => json!({"reasoning_content":event["delta"]}),
            "toolcall_start" => {
                let source = event["contentIndex"].as_u64()?;
                let index = self.tools.len();
                self.tools.insert(source, index);
                let call = event.get("call")?;
                json!({"tool_calls":[{"index":index,"id":call["id"],"type":"function",
                    "function":{"name":call["name"],"arguments":""}}]})
            }
            "toolcall_delta" => {
                let source = event["contentIndex"].as_u64()?;
                let index = self.tools.get(&source)?;
                json!({"tool_calls":[{"index":index,"function":{"arguments":event["delta"]}}]})
            }
            "done" => json!({}),
            _ => return None,
        };
        let mut output = String::new();
        if !self.started {
            output +=
                &Self::sse(&self.chunk(json!({"role":"assistant","content":""}), Value::Null));
            self.started = true;
        }
        let reason = if terminal {
            json!(finish_reason(&event["reason"]))
        } else {
            Value::Null
        };
        output += &Self::sse(&self.chunk(delta, reason));
        if terminal {
            if self.body["stream_options"]["include_usage"] == true {
                let mut chunk = self.chunk(json!({}), Value::Null);
                chunk["choices"] = json!([]);
                chunk["usage"] = usage(&event["message"]["usage"]);
                output += &Self::sse(&chunk);
            }
            output += "data: [DONE]\n\n";
        }
        Some(output)
    }
}

pub(crate) struct CredentialFile {
    path: std::path::PathBuf,
}

impl CredentialFile {
    pub(crate) fn new(path: std::path::PathBuf) -> Self {
        Self { path }
    }

    pub(crate) fn read(&self) -> anyhow::Result<Value> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn write(&self, value: &Value) -> anyhow::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let parent = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing credential directory"))?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        let temporary = parent.join(format!(".provider-auth-{}", uuid::Uuid::new_v4()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        let result = (|| -> anyhow::Result<()> {
            serde_json::to_writer(&mut file, value)?;
            file.sync_all()?;
            std::fs::rename(&temporary, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }
}

#[derive(Default)]
struct Session {
    credential: Option<CredentialFile>,
    adapter: Option<Adapter>,
}

fn vault_error() -> Value {
    json!({"status":503,"error":"provider credential store unavailable"})
}

fn scoped_sdk_environment(value: &Value) -> Option<Map<String, Value>> {
    let mut env = if value.is_null() {
        Map::new()
    } else {
        value.as_object()?.clone()
    };
    env.insert("AWS_MAX_ATTEMPTS".into(), json!("1"));
    let allowed = [
        "AWS_",
        "AZURE_",
        "GOOGLE_",
        "GCLOUD_",
        "CLOUDFLARE_",
        "OPENAI_",
        "GITHUB_",
        "COPILOT_",
        "RADIUS_",
    ];
    let denied = [
        "FILE",
        "PROFILE",
        "PROXY",
        "ENDPOINT",
        "SKIP_AUTH",
        "CREDENTIAL_PROCESS",
    ];
    env.iter()
        .all(|(key, value)| {
            value.is_string()
                && allowed.iter().any(|prefix| {
                    key.strip_prefix(prefix).is_some_and(|suffix| {
                        !suffix.is_empty()
                            && suffix.bytes().all(|byte| {
                                byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                            })
                    })
                })
                && denied.iter().all(|part| !key.contains(part))
        })
        .then_some(env)
}

impl Session {
    fn exchange(&mut self, request: &Value) -> Value {
        match request["action"].as_str() {
            Some("initialize") => {
                let incoming = &request["credential"];
                let Some(env) = scoped_sdk_environment(&incoming["env"]) else {
                    return json!({"status":400,"error":"unsupported provider environment key"});
                };
                let mut credential = incoming.clone();
                if incoming["type"] != "oauth" {
                    let mut fields = incoming.as_object().cloned().unwrap_or_default();
                    fields.insert("type".into(), json!("api_key"));
                    let key = incoming["key"]
                        .as_str()
                        .or(request["api_key"].as_str())
                        .unwrap_or("");
                    fields.insert("key".into(), json!(key));
                    fields.entry("env").or_insert_with(|| json!({}));
                    credential = Value::Object(fields);
                }
                if let Some(path) = nonempty(&request["path"]) {
                    let file = CredentialFile::new(path.into());
                    let Ok(stored) = file.read() else {
                        return vault_error();
                    };
                    self.credential = Some(file);
                    if !stored.is_null() {
                        credential = stored;
                    }
                }
                json!({"credential":credential,"env":env})
            }
            Some("save_credential") => {
                if self
                    .credential
                    .as_ref()
                    .is_none_or(|file| file.write(&request["credential"]).is_err())
                {
                    return vault_error();
                }
                json!({})
            }
            Some("configure") => {
                let body = &request["body"];
                let model = &request["model"];
                match (|| {
                    Ok::<_, String>(
                        json!({"context":context(body,model)?,"options":options(body,model)?}),
                    )
                })() {
                    Ok(value) => {
                        self.adapter = Some(Adapter::new(body.clone()));
                        value
                    }
                    Err(error) => json!({"status":400,"error":error}),
                }
            }
            Some("event") => self
                .adapter
                .as_mut()
                .map(|adapter| json!({"output":adapter.event(&request["event"])}))
                .unwrap_or_else(
                    || json!({"status":502,"error":"Rust provider adapter was not configured"}),
                ),
            _ => json!({"status":502,"error":"Unknown Rust provider adapter request"}),
        }
    }
}

/// Private stream with the SDK. The adapter owns provider credential files and
/// the chat protocol. It only emits protocol data and sanitized failures.
pub fn run() -> anyhow::Result<()> {
    let mut stdout = std::io::stdout().lock();
    let mut session = Session::default();
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        writeln!(stdout, "{}", session.exchange(&request))?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdk_environment_does_not_accept_configuration_overrides() {
        let accepted = scoped_sdk_environment(&json!({
            "AWS_ACCESS_KEY_ID": "fixture", "AWS_MAX_ATTEMPTS": "9"
        }))
        .unwrap();
        assert_eq!(accepted["AWS_MAX_ATTEMPTS"], "1");
        for key in [
            "AWS_PROFILE",
            "AWS_ENDPOINT_URL",
            "GOOGLE_APPLICATION_CREDENTIALS_FILE",
            "HTTP_PROXY",
            "AWS_",
            "OPENAI_lowercase",
        ] {
            assert!(scoped_sdk_environment(&json!({(key):"fixture"})).is_none());
        }
    }

    #[test]
    fn preserves_multimodal_messages_and_tool_history() {
        let model = json!({"api":"openai-completions","provider":"openai","id":"fixture"});
        let body = json!({"messages":[
            {"role":"system","content":"be helpful"},
            {"role":"user","content":[{"type":"text","text":"look"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,YQ=="}}]},
            {"role":"assistant","content":null,"tool_calls":[{"id":"call1","type":"function",
                "function":{"name":"weather","arguments":"{\"city\":\"x\"}"}}]},
            {"role":"tool","tool_call_id":"call1","content":"sunny"}
        ]});
        let ctx = context(&body, &model).unwrap();
        assert_eq!(ctx["messages"][1]["content"][1]["data"], "YQ==");
        assert_eq!(ctx["messages"][2]["content"][0]["arguments"]["city"], "x");
        assert_eq!(ctx["messages"][3]["toolName"], "weather");
        assert!(
            context(
                &json!({"messages":[{"role":"user","content":[
                    {"type":"image_url","image_url":{"url":"http://example.invalid/image"}}
                ]}]}),
                &model
            )
            .unwrap_err()
            .contains("base64")
        );
    }

    #[test]
    fn validates_sampling_options_for_the_selected_api() {
        let model = json!({"api":"openai-completions","provider":"openai","id":"fixture"});
        assert_eq!(
            options(&json!({"max_tokens":23,"reasoning_effort":"high"}), &model).unwrap()["maxTokens"],
            23
        );
        assert!(
            options(
                &json!({"response_format":{"type":"json_object"}}),
                &json!({"api":"anthropic-messages"})
            )
            .unwrap_err()
            .contains("requires")
        );
    }

    #[test]
    fn streams_stable_tool_indices_usage_and_done() {
        let mut adapter = Adapter::new(
            json!({"model":"fixture","stream":true,"stream_options":{"include_usage":true}}),
        );
        let tool = adapter.event(&json!({"type":"toolcall_start","contentIndex":2,"call":{"id":"tool1","name":"weather"}})).unwrap();
        assert!(tool.contains("\"role\":\"assistant\"") && tool.contains("\"index\":0"));
        let delta = adapter
            .event(&json!({"type":"toolcall_delta","contentIndex":2,"delta":"{\"city\":\"x\"}"}))
            .unwrap();
        assert!(delta.contains("\"index\":0") && delta.contains("city"));
        let done = adapter.event(&json!({"type":"done","reason":"toolUse","message":{"usage":{"input":2,"cacheRead":2,"output":2}}})).unwrap();
        assert!(
            done.contains("\"finish_reason\":\"tool_calls\"")
                && done.contains("\"total_tokens\":6")
                && done.ends_with("data: [DONE]\n\n")
        );
    }
}
