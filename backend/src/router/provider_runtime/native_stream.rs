use super::*;
use crate::provider_adapter::Adapter;
use futures_util::StreamExt;
use std::collections::BTreeMap;

pub(super) const MAX_OUTPUT: usize = 32 << 20;

pub(super) fn response(
    status: u16,
    content_type: &str,
    body: impl Into<reqwest::Body>,
) -> reqwest::Response {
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

pub(super) async fn translate(
    result: reqwest::Response,
    body: Value,
    decode: impl FnMut(Value) -> Result<Value, ()> + Send + 'static,
) -> Api<reqwest::Response> {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let streaming = body["stream"] == true;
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
    let mut state = Events::new(body, model, streaming);
    state.decode = Box::new(decode);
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
                    Some(Err(_)) => Err(()),
                    None => events.eof(),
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
    confirmed: bool,
}

struct Events {
    adapter: Adapter,
    decode: Box<dyn FnMut(Value) -> Result<Value, ()> + Send>,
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
            decode: Box::new(Ok),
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
        if let Some(usage) = value["usage"].as_object() {
            if self.usage.is_null() {
                self.usage = json!({});
            }
            self.usage.as_object_mut().unwrap().extend(usage.clone());
        }
        let choice = &value["choices"][0];
        if !self.streaming {
            if let Some(text) = value["complete_text"].as_str() {
                self.text = text.to_owned();
            }
            if let Some(reasoning) = value["complete_reasoning"].as_str() {
                self.reasoning = reasoning.to_owned();
            }
        }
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
                    Tool { id, name, ..Default::default() }
                });
                let complete = entry["function"]["complete_arguments"].as_object();
                let arguments = if complete.is_some() {
                    ""
                } else if let Some(final_arguments) = entry["function"]["final_arguments"].as_str()
                {
                    final_arguments.strip_prefix(&tool.arguments).ok_or(())?
                } else {
                    entry["function"]["arguments"].as_str().unwrap_or_default()
                };
                self.output_size += arguments.len();
                tool.arguments.push_str(arguments);
                if let Some(complete) = complete {
                    let arguments = serde_json::to_string(complete).map_err(|_| ())?;
                    self.output_size = self
                        .output_size
                        .saturating_sub(tool.arguments.len())
                        .saturating_add(arguments.len());
                    tool.arguments = arguments;
                }
                tool.confirmed |= entry["confirmed"] == true;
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
        let cache_write = self.usage["prompt_tokens_details"]["cache_write_tokens"]
            .as_u64()
            .unwrap_or(0)
            .min(prompt - cache);
        let usage = json!({"input":prompt-cache-cache_write,"output":self.usage["completion_tokens"],
            "cacheRead":cache,"cacheWrite":cache_write});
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
                let value = (self.decode)(serde_json::from_str(&frame).map_err(|_| ())?)?;
                self.read(&value, &mut output)?;
                if value["done"] == true {
                    if value["confirm_tools"] == true
                        && self.tools.values().any(|call| {
                            !call.confirmed || call.id.is_empty() || call.name.is_empty()
                        })
                    {
                        return Err(());
                    }
                    self.finish(&mut output)?;
                    return Ok(output);
                }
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
