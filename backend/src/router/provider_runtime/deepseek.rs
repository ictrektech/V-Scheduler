use super::*;
use crate::provider_adapter::{Adapter, context, options};
use futures_util::StreamExt;
use std::collections::BTreeMap;

const PROVIDER: &str = "deepseek";
const DEFAULT_BASE: &str = "https://api.deepseek.com";
const MAX_OUTPUT: usize = 32 << 20;

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == PROVIDER
        && upstream.provider_credentials["type"] != "oauth"
        && upstream.provider_credentials["env"]
            .as_object()
            .is_none_or(|env| env.is_empty())
}

fn provider_key(upstream: &Upstream) -> Api<&str> {
    upstream.provider_credentials["key"]
        .as_str()
        .or(Some(&upstream.api_key))
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            super::upstream_failure(401, "native provider credentials are missing or incomplete")
        })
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
    let model = json!({"api":"openai-completions","provider":PROVIDER,"id":id});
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

fn response(status: u16, content_type: &str, body: impl Into<reqwest::Body>) -> reqwest::Response {
    reqwest::Response::from(
        axum::http::Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(body.into())
            .unwrap(),
    )
}

fn failure_message() -> Value {
    json!({"error":{"code":"PROVIDER_ERROR","type":"api_error","message":
        "native provider request failed; check credentials, model access and provider status"}})
}

pub(super) async fn call(
    gateway: &Gateway,
    upstream: &Upstream,
    operation: &str,
    body: Value,
) -> Api<reqwest::Response> {
    let key = provider_key(upstream)?;
    if operation == "models" {
        return Ok(response(200, "application/json", models().to_string()));
    }
    let base = if upstream.base_url.is_empty() {
        DEFAULT_BASE
    } else {
        upstream.base_url.trim_end_matches('/')
    };
    let request = chat_request(&body)?;
    let model = body["model"].as_str().unwrap().to_owned();
    let streaming = body["stream"] == true;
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
    let status = result.status().as_u16();
    if !result.status().is_success() {
        let mut failure = failure_message();
        if status == 401 {
            failure["error"]["code"] = json!("PROVIDER_AUTH_REQUIRED");
        }
        return Ok(response(status, "application/json", failure.to_string()));
    }
    let content_type = if streaming {
        "text/event-stream"
    } else {
        "application/json"
    };
    let inner = Box::pin(result.bytes_stream());
    let state = Events::new(body, model, streaming);
    let mut output = Box::pin(futures_util::stream::unfold(
        (inner, state),
        |(mut upstream, mut events)| async move {
            if events.ended {
                return None;
            }
            loop {
                let bytes = upstream.next().await;
                let result = match bytes {
                    Some(Ok(bytes)) => events.feed(&bytes),
                    _ => events.eof(),
                };
                match result {
                    Ok(output) if !output.is_empty() => {
                        return Some((Ok::<_, std::io::Error>(output), (upstream, events)));
                    }
                    Ok(_) if !events.ended => {}
                    Ok(_) => return None,
                    Err(()) => {
                        events.ended = true;
                        return Some((
                            Err(std::io::Error::other("native provider stream failed")),
                            (upstream, events),
                        ));
                    }
                }
            }
        },
    ));
    let Some(Ok(first)) = output.next().await else {
        return Ok(response(
            502,
            "application/json",
            failure_message().to_string(),
        ));
    };
    let output =
        futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) }).chain(output);
    Ok(response(
        200,
        content_type,
        reqwest::Body::wrap_stream(output),
    ))
}

#[derive(Default)]
struct Tool {
    id: String,
    name: String,
    arguments: String,
}

struct Events {
    adapter: Adapter,
    bytes: Vec<u8>,
    frame: String,
    model: String,
    streaming: bool,
    text: String,
    reasoning: String,
    tools: BTreeMap<u64, Tool>,
    finish: String,
    usage: Value,
    output_size: usize,
    ended: bool,
}

impl Events {
    fn new(body: Value, model: String, streaming: bool) -> Self {
        Self {
            adapter: Adapter::new(body),
            bytes: Vec::new(),
            frame: String::new(),
            model,
            streaming,
            text: String::new(),
            reasoning: String::new(),
            tools: BTreeMap::new(),
            finish: String::new(),
            usage: Value::Null,
            output_size: 0,
            ended: false,
        }
    }

    fn emit(&mut self, event: Value, output: &mut String) {
        if let Some(event) = self.adapter.event(&event) {
            output.push_str(&event);
        }
    }

    fn read(&mut self, value: &Value, output: &mut String) -> Result<(), ()> {
        if !value["error"].is_null() {
            return Err(());
        }
        if value["usage"].is_object() {
            self.usage = value["usage"].clone();
        }
        let choice = &value["choices"][0];
        if let Some(finish) = choice["finish_reason"].as_str() {
            self.finish = finish.to_owned();
        }
        let delta = &choice["delta"];
        if let Some(text) = delta["content"].as_str() {
            self.output_size += text.len();
            if !self.streaming {
                self.text.push_str(text);
            }
            self.emit(json!({"type":"text_delta","delta":text}), output);
        }
        if let Some(text) = delta["reasoning_content"].as_str() {
            self.output_size += text.len();
            if !self.streaming {
                self.reasoning.push_str(text);
            }
            self.emit(json!({"type":"thinking_delta","delta":text}), output);
        }
        if let Some(tools) = delta["tool_calls"].as_array() {
            for entry in tools {
                let index = entry["index"].as_u64().ok_or(())?;
                let mut start = None;
                let tool = self.tools.entry(index).or_insert_with(|| {
                    let id = entry["id"].as_str().unwrap_or_default().to_owned();
                    let name = entry["function"]["name"].as_str().unwrap_or_default().to_owned();
                    start = Some(json!({"type":"toolcall_start","contentIndex":index,"call":{"id":id,"name":name}}));
                    Tool { id, name, arguments:String::new() }
                });
                let arguments = entry["function"]["arguments"].as_str().unwrap_or_default();
                self.output_size += arguments.len();
                tool.arguments.push_str(arguments);
                if let Some(start) = start {
                    self.emit(start, output);
                }
                if !arguments.is_empty() {
                    self.emit(
                        json!({"type":"toolcall_delta","contentIndex":index,"delta":arguments}),
                        output,
                    );
                }
            }
        }
        if self.output_size > MAX_OUTPUT {
            return Err(());
        }
        Ok(())
    }

    fn finish(&mut self, output: &mut String) -> Result<(), ()> {
        if self.ended {
            return Ok(());
        }
        let reason = match self.finish.as_str() {
            "tool_calls" => "toolUse",
            "stop" => "stop",
            "length" => "length",
            _ => return Err(()),
        };
        let mut content = Vec::new();
        if !self.text.is_empty() {
            content.push(json!({"type":"text","text":self.text}));
        }
        if !self.reasoning.is_empty() {
            content.push(json!({"type":"thinking","thinking":self.reasoning}));
        }
        for call in self.tools.values() {
            let arguments: Value = if call.arguments.is_empty() {
                json!({})
            } else {
                serde_json::from_str(&call.arguments).map_err(|_| ())?
            };
            content.push(
                json!({"type":"toolCall","id":call.id,"name":call.name,"arguments":arguments}),
            );
        }
        let prompt = self.usage["prompt_tokens"].as_u64().unwrap_or(0);
        let cache = self.usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or_else(|| self.usage["prompt_cache_hit_tokens"].as_u64())
            .unwrap_or(0)
            .min(prompt);
        let usage = json!({"input":prompt-cache,"output":self.usage["completion_tokens"],"cacheRead":cache});
        self.emit(json!({"type":"done","reason":reason,"message":{"model":self.model,"content":content,"usage":usage,"stopReason":reason}}),output);
        self.ended = true;
        Ok(())
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<String, ()> {
        self.bytes.extend_from_slice(bytes);
        if self.bytes.len() > MAX_OUTPUT {
            return Err(());
        }
        let mut output = String::new();
        let mut consumed = 0;
        let bytes = std::mem::take(&mut self.bytes);
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            consumed += line.len();
            let line = std::str::from_utf8(line)
                .map_err(|_| ())?
                .trim_end_matches(['\r', '\n']);
            if let Some(data) = line.strip_prefix("data:") {
                if !self.frame.is_empty() {
                    self.frame.push('\n');
                }
                self.frame.push_str(data.strip_prefix(' ').unwrap_or(data));
                if self.frame.len() > MAX_OUTPUT {
                    return Err(());
                }
            } else if line.is_empty() && !self.frame.is_empty() {
                let frame = std::mem::take(&mut self.frame);
                if frame.trim() == "[DONE]" {
                    self.finish(&mut output)?;
                    return Ok(output);
                }
                self.read(&serde_json::from_str(&frame).map_err(|_| ())?, &mut output)?;
            }
        }
        self.bytes.extend_from_slice(&bytes[consumed..]);
        Ok(output)
    }

    fn eof(&mut self) -> Result<String, ()> {
        let mut output = if self.bytes.is_empty() && self.frame.is_empty() {
            String::new()
        } else {
            self.feed(b"\n\n")?
        };
        self.finish(&mut output)?;
        Ok(output)
    }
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

    #[test]
    fn split_sse_preserves_reasoning_tools_usage_and_done() {
        let mut stream = Events::new(
            json!({"model":"deepseek-flash","stream":true,
            "stream_options":{"include_usage":true}}),
            "deepseek-flash".into(),
            true,
        );
        assert!(stream.feed(b"data: {\"cho").unwrap().is_empty());
        let output = stream.feed(b"ices\":[{\"delta\":{\"reasoning_content\":\"consider\",\"tool_calls\":[{\"index\":0,\"id\":\"call\",\"function\":{\"name\":\"weather\",\"arguments\":\"{}\"}}]}}]}\n\ndata: {\"choices\":[{\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n").unwrap();
        assert!(output.contains("consider"));
        assert!(output.contains("weather"));
        assert!(output.contains("\"total_tokens\":5"));
        assert!(output.ends_with("data: [DONE]\n\n"));
    }
}
