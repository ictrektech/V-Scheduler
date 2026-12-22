use crate::{field, model_options, parse};
use serde_json::{Value, json};

fn request(input: &Value) -> Value {
    let endpoint = field(&input["endpoint"]);
    let model = &input["model"];
    let text = &input["text"];
    let stream = input["stream"] == true;
    let messages = json!([{"role":"user","content":text}]);
    let mut body = match endpoint {
        "decisions" => {
            let Ok(Value::Object(mut body)) = serde_json::from_str(field(text)) else {
                return json!({"error":"OpenAI Decisions requires input and questions"});
            };
            if body.get("input").is_none_or(Value::is_null)
                || !body.get("questions").is_some_and(Value::is_array)
            {
                return json!({"error":"OpenAI Decisions requires input and questions"});
            }
            body.insert("model".into(), model.clone());
            Value::Object(body)
        }
        "systemone" => {
            let result = model_options::system_one(input);
            if result.get("error").is_some() {
                return result;
            }
            result["body"].clone()
        }
        "responses" => json!({"model":model,"stream":stream,"input":text,"store":false}),
        "messages" => json!({"model":model,"stream":stream,"max_tokens":1024,"messages":messages}),
        "completions" => json!({"model":model,"stream":stream,"prompt":text,"max_tokens":1024}),
        "embeddings" => json!({"model":model,"input":text}),
        "images" | "edits" | "videos" => json!({"model":model,"prompt":text}),
        _ => json!({"model":model,"stream":stream,"messages":messages}),
    };
    if let Some(deployment) = input["deployment"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        body["compute_deployment_id"] = json!(deployment);
    }
    if stream && endpoint == "chat" && input["local_ollama"] == true {
        body["stream_options"] = json!({"include_usage":true});
    }
    let mut headers = json!({
        "Content-Type":"application/json",
        "X-VScheduler-Queue-Wait-Seconds":"120",
        "X-VScheduler-Priority":input["priority"],
        "X-VScheduler-Request-ID":input["queue_id"],
    });
    for (key, header) in [
        ("preemptible", "X-VScheduler-Preemptible"),
        ("allow_preemption", "X-VScheduler-Allow-Preemption"),
        ("force", "X-VScheduler-Force-Admission"),
    ] {
        headers[header] = json!((input[key] == true).to_string());
    }
    if input["qualified"] != "auto" {
        headers["X-VRouter-Upstream"] = input["upstream"].clone();
    }
    json!({"body":body,"headers":headers})
}

fn response(input: &Value) -> Value {
    let data = &input["data"];
    let fallback = || data.to_string();
    let collect = |items: &Value| {
        items
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| field(&item["text"]))
            .collect::<String>()
    };
    let text = match field(&input["endpoint"]) {
        "systemone" | "decisions" | "videos" => {
            serde_json::to_string_pretty(data).unwrap_or_default()
        }
        "responses" => {
            let text = field(&data["output_text"]);
            if !text.is_empty() {
                text.to_owned()
            } else {
                let text = data["output"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| collect(&item["content"]))
                    .collect::<String>();
                if text.is_empty() { fallback() } else { text }
            }
        }
        "messages" => {
            let text = collect(&data["content"]);
            if text.is_empty() { fallback() } else { text }
        }
        "completions" => data["choices"][0]["text"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(fallback),
        "embeddings" => {
            let labels = &input["labels"];
            format!(
                "{} {} {} · {} {}",
                field(&labels["vector"]),
                data["data"].as_array().map_or(0, Vec::len),
                field(&labels["entries"]),
                field(&labels["dimension"]),
                data["data"][0]["embedding"].as_array().map_or(0, Vec::len),
            )
        }
        _ => data["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(fallback),
    };
    json!({"text":text})
}

fn stream_chunk(input: &Value) -> Value {
    let endpoint = field(&input["endpoint"]);
    let buffer = field(&input["buffer"]);
    let (complete, pending) = if input["done"] == true {
        (buffer, "")
    } else if let Some((complete, pending)) = buffer.rsplit_once('\n') {
        (complete, pending)
    } else {
        return json!({"pending":buffer,"events":[]});
    };
    let mut events = Vec::new();
    for line in complete.lines() {
        let Some(payload) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let event = parse(format!("{endpoint}\n{payload}").as_bytes());
        if event.get("message").is_some() || event["invalid"] == true {
            return json!({"pending":"","events":events,"failure":event});
        }
        let text = field(&event["text"]);
        let reasoning = field(&event["reasoning"]).encode_utf16().count();
        if !text.is_empty() || reasoning != 0 {
            events.push(json!({"text":text,"reasoning_length":reasoning}));
        }
    }
    json!({"pending":pending,"events":events})
}

fn stream_step(input: &Value) -> Value {
    let mut chunk = stream_chunk(input);
    let mut answer = String::new();
    let mut reasoning = input["reasoning"].as_u64().unwrap_or_default();
    let mut phase = field(&input["phase"]);
    for event in chunk["events"].as_array().into_iter().flatten() {
        let added_reasoning = event["reasoning_length"].as_u64().unwrap_or_default();
        if added_reasoning > 0 {
            reasoning += added_reasoning;
            phase = "模型正在思考";
        }
        let text = field(&event["text"]);
        if !text.is_empty() {
            answer.push_str(text);
            phase = "正在接收回复";
        }
    }
    if let Some(object) = chunk.as_object_mut() {
        object.remove("events");
    }
    chunk["reasoning"] = json!(reasoning);
    chunk["phase"] = json!(phase);
    chunk["text"] = json!(answer);
    chunk
}

fn progress(input: &Value) -> Value {
    let queue = input["position"]
        .as_u64()
        .map(|position| format!(" · #{position}"))
        .unwrap_or_default();
    let seconds = input["elapsed"].as_f64().unwrap_or_default() / 1000.0;
    let mut result = format!("{}{queue} · {seconds:.1}s", field(&input["label"]));
    if let Some(count) = input["reasoning"].as_u64().filter(|&count| count > 0) {
        result.push_str(&format!(" · {count} {}", field(&input["reasoning_label"])));
    }
    json!(result)
}

fn image_job_id(value: &str) -> bool {
    let mut segments = value.split('_');
    if value.starts_with("job_") {
        segments.next();
        return [(8, false), (6, false), (8, true)]
            .into_iter()
            .all(|(length, hex)| {
                segments.next().is_some_and(|segment| {
                    segment.len() == length
                        && segment.bytes().all(|byte| {
                            byte.is_ascii_digit() || (hex && matches!(byte, b'a'..=b'f'))
                        })
                })
            })
            && segments.next().is_none();
    }
    (32..=36).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f' | b'-'))
}

pub(crate) fn execute(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    match field(&input["operation"]) {
        "request" => request(&input),
        "response" => response(&input),
        "chunk" => stream_chunk(&input),
        "stream_step" => stream_step(&input),
        "progress" => progress(&input),
        "image_job_id" => json!(image_job_id(field(&input["job_id"]))),
        _ => crate::playground_routes::execute(&input),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_requests_keep_their_wire_options() {
        let input = json!({"operation":"request","endpoint":"chat","model":"llm","text":"Hi","stream":true,"local_ollama":true});
        let chat = execute(input.to_string().as_bytes());
        assert_eq!(
            chat["body"],
            json!({"model":"llm","stream":true,"messages":[{"role":"user","content":"Hi"}],"stream_options":{"include_usage":true}})
        );
        let result =
            request(&json!({"endpoint":"responses","model":"llm","text":"Hi","stream":false}));
        assert_eq!(
            result["body"],
            json!({"model":"llm","stream":false,"input":"Hi","store":false})
        );
        assert!(request(&json!({"endpoint":"decisions","text":"[]"}))["error"].is_string());
        assert_eq!(
            request(&json!({"endpoint":"images","model":"dev","text":"Hi","deployment":"node-id"}))
                ["body"]["compute_deployment_id"],
            "node-id"
        );
    }

    #[test]
    fn extracts_structured_responses_and_reassembles_partial_sse_lines() {
        assert_eq!(
            response(
                &json!({"endpoint":"responses","data":{"output":[{"content":[{"text":"seven"}]}]}})
            )["text"],
            "seven"
        );
        let first = stream_chunk(
            &json!({"endpoint":"chat","buffer":"event: message\r\ndata: {\"choices\":[{\"delta\":{\"reasoning_content\":\"💡\"}}]}\n\ndata: {\"choices\":"}),
        );
        assert_eq!(first["events"], json!([{"reasoning_length":2,"text":""}]));
        let last = format!(
            "{}[{{\"delta\":{{\"content\":\"7\"}}}}]}}\n\ndata: [DONE]",
            field(&first["pending"])
        );
        let result = stream_chunk(&json!({"endpoint":"chat","buffer":last,"done":true}));
        assert_eq!(result["events"], json!([{"reasoning_length":0,"text":"7"}]));
        assert!(
            stream_chunk(&json!({"endpoint":"messages","buffer":"data: not JSON","done":true}))["failure"]
                ["invalid"]
                == true
        );
    }
}
