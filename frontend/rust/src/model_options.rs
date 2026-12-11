use crate::field;
use serde_json::{Value, json};

const CHAT_ENDPOINTS: &[&str] = &[
    "chat_completions",
    "chat/completions",
    "messages",
    "responses",
    "completions",
];

fn unique(values: &Value) -> Vec<&str> {
    let mut result = Vec::new();
    for item in values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !result.contains(&item) {
            result.push(item);
        }
    }
    result
}

fn capabilities_endpoint(capability: &str) -> Option<&'static str> {
    Some(match capability {
        "embedding" | "embeddings" => "embeddings",
        "rerank" | "reranking" => "rerank",
        "image_generation" => "images/generations",
        "image_edit" => "images/edits",
        "image_variation" => "images/variations",
        "video_generation" => "videos/generations",
        "asr" => "audio/transcriptions",
        "tts" => "audio/speech",
        "translation" => "audio/translations",
        "moderation" => "moderations",
        "decision" => "systemone",
        "image_embedding" | "face_recognition" | "person_reid" | "ocr" => "ml/predictions",
        "video_structure" => "ml/video/structure",
        _ => return None,
    })
}

fn endpoint_capability(endpoint: &str) -> Option<&'static str> {
    if CHAT_ENDPOINTS.contains(&endpoint) {
        return Some("completion");
    }
    Some(match endpoint {
        "embeddings" => "embedding",
        "rerank" => "rerank",
        "images/generations" => "image_generation",
        "images/edits" => "image_edit",
        "images/variations" => "image_variation",
        "videos/generations" => "video_generation",
        "audio/transcriptions" => "asr",
        "audio/speech" => "tts",
        "audio/translations" => "translation",
        "moderations" => "moderation",
        "systemone" | "decisions" => "decision",
        _ => return None,
    })
}

pub(crate) fn metadata(model: &Value, protocol: &str) -> Value {
    match protocol {
        "openai_decisions" => {
            return json!({"kind":"unknown","capabilities":["decision"],"endpoints":["decisions","systemone"]});
        }
        "paddleocr" => {
            return json!({"kind":"unknown","capabilities":["ocr","vision"],"endpoints":["ocr"]});
        }
        "typesafe" => {
            return json!({"kind":"unknown","capabilities":["decision"],"endpoints":["systemone"]});
        }
        _ => {}
    }
    let mut kind = field(&model["kind"]);
    let mut capabilities = unique(&model["capabilities"]);
    let mut endpoints = unique(&model["endpoints"]);
    if endpoints.is_empty() {
        for endpoint in capabilities
            .iter()
            .filter_map(|capability| capabilities_endpoint(capability))
        {
            if !endpoints.contains(&endpoint) {
                endpoints.push(endpoint);
            }
        }
        if endpoints.is_empty() && kind == "embedding" {
            endpoints.push("embeddings");
        }
        let chat_capabilities = [
            "chat",
            "completion",
            "completions",
            "generate",
            "generation",
            "tools",
            "thinking",
            "vision",
        ];
        if endpoints.is_empty()
            && matches!(
                protocol,
                "openai" | "chat_completions" | "anthropic" | "ollama" | "pi"
            )
            && (capabilities.is_empty()
                || capabilities
                    .iter()
                    .any(|capability| chat_capabilities.contains(capability)))
        {
            endpoints.push(if protocol == "anthropic" {
                "messages"
            } else {
                "chat_completions"
            });
        }
    }
    let chat_ocr_endpoint = endpoints.iter().any(|endpoint| {
        matches!(*endpoint, "chat_completions" | "chat/completions")
            || (*endpoint == "responses" && protocol == "openai")
    });
    if capabilities.contains(&"ocr")
        && !endpoints.contains(&"ocr")
        && (protocol == "ml_server"
            || matches!(protocol, "openai" | "chat_completions") && chat_ocr_endpoint)
    {
        endpoints.push("ocr");
    }
    for capability in endpoints
        .iter()
        .filter_map(|endpoint| endpoint_capability(endpoint))
    {
        if !capabilities.contains(&capability) {
            capabilities.push(capability);
        }
    }
    if endpoints
        .iter()
        .any(|endpoint| CHAT_ENDPOINTS.contains(endpoint))
    {
        if !capabilities.contains(&"chat") {
            capabilities.push("chat");
        }
        if matches!(kind, "" | "unknown") {
            kind = "chat";
        }
    } else if matches!(kind, "" | "unknown") && endpoints.contains(&"embeddings") {
        kind = "embedding";
    }
    json!({"kind":kind,"capabilities":capabilities,"endpoints":endpoints})
}

pub(crate) fn address(value: &str) -> Value {
    if value.trim().is_empty() {
        return json!({"error":"请填写模型服务或兼容网关地址"});
    }
    let placeholder = [('{', '}'), ('<', '>')].iter().any(|(open, close)| {
        value.split_inclusive(*close).any(|part| {
            part.strip_suffix(*close)
                .and_then(|part| part.split_once(*open))
                .is_some_and(|(_, content)| !content.is_empty())
        })
    });
    if placeholder || value.contains("YOUR-RESOURCE-NAME") || value.contains("ACCOUNT_ID") {
        return json!({"error":"请先替换地址中的资源名或 Account ID"});
    }
    Value::Null
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Number(number) => number.as_f64() != Some(0.0),
        _ => true,
    }
}

pub(crate) fn system_one(request: &Value) -> Value {
    let Ok(mut body) = serde_json::from_str::<Value>(field(&request["text"])) else {
        return json!({"error":"Jev 需要包含 state 和 questions 的 JSON 请求"});
    };
    if body.get("state").is_none()
        || !body["questions"]
            .as_object()
            .is_some_and(|items| !items.is_empty())
    {
        return json!({"error":"Jev 需要包含 state 和 questions 的 JSON 请求"});
    }
    if is_truthy(&body["stream"]) {
        return json!({"error":"Jev System One 不支持流式输出"});
    }
    body["model"] = request["model"].clone();
    json!({"body":body})
}

fn provider_presets(request: &Value) -> Value {
    use std::collections::{HashMap, HashSet};
    let mut order = Vec::new();
    let mut unique = HashMap::new();
    for provider in request["providers"].as_array().into_iter().flatten() {
        let (Some(id), Some(_)) = (provider["id"].as_str(), provider["name"].as_str()) else {
            continue;
        };
        if unique.insert(id, provider).is_none() {
            order.push(id);
        }
    }
    let native: HashMap<_, _> = request["native"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|provider| (field(&provider["id"]), provider))
        .collect();
    let mut used = HashSet::new();
    let mut result = Vec::new();
    for id in order {
        let provider = unique[id];
        let candidate = match id {
            "fireworks-ai" => "fireworks",
            "togetherai" => "together",
            "vercel" => "vercel-ai-gateway",
            "alibaba-token-plan" => "qwen-token-plan",
            "alibaba-token-plan-cn" => "qwen-token-plan-cn",
            "kimi-code-plan-global" => "kimi-coding",
            "zai-coding-plan" => "zai",
            "zhipuai-coding-plan" => "zai-coding-cn",
            "zai" => "",
            other => other,
        };
        let mut merged = provider.clone();
        merged["catalogId"] = json!(id);
        let implementation = native.get(candidate);
        let protocol = match implementation {
            Some(_) => "pi",
            None if id == "ollama-cloud" => "ollama",
            None => field(&provider["registrationProtocol"]),
        };
        if let Some(implementation) = implementation {
            used.insert(candidate);
            if let Some(base) = implementation.get("base") {
                merged["base"] = base.clone();
            } else {
                merged.as_object_mut().unwrap().remove("base");
            }
            merged["dshIds"] = json!([candidate]);
        } else {
            merged["base"] = json!(field(&provider["registrationBase"]));
            merged["dshIds"] = json!([]);
        }
        merged["nativeOnly"] = json!(implementation.is_some());
        merged["requiresGateway"] = json!(protocol.is_empty());
        merged["protocol"] = json!(if protocol.is_empty() {
            "openai"
        } else {
            protocol
        });
        if protocol.is_empty() {
            merged["hint"] = json!("已授权的兼容网关地址");
        } else {
            merged.as_object_mut().unwrap().remove("hint");
        }
        result.push(merged);
    }
    for provider in request["native"].as_array().into_iter().flatten() {
        let id = field(&provider["id"]);
        if used.contains(id)
            || matches!(id, "typesafe" | "qwen-token-plan-individual")
            || (id == "ant-ling" && unique.contains_key("bailing"))
        {
            continue;
        }
        let mut provider = provider.clone();
        provider["catalogId"] = json!("");
        provider["protocol"] = json!("pi");
        provider["nativeOnly"] = json!(true);
        provider["dshIds"] = json!([id]);
        result.push(provider);
    }
    result.extend([
        json!({"id":"openai-decisions","name":"OpenAI Decisions","base":"https://api.openai.com/v1","protocol":"openai_decisions","model":"gpt-6-luna"}),
        json!({"id":"typesafe","name":"TypeSafe / Jev","base":"https://api.typesafe.ai/v1","protocol":"typesafe","model":"jev-latest"}),
    ]);
    json!(result)
}

pub(crate) fn execute(bytes: &[u8]) -> Value {
    let Ok(request) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    match field(&request["operation"]) {
        "metadata" => metadata(
            &request["model"],
            request["protocol"].as_str().unwrap_or("openai"),
        ),
        "provider_presets" => provider_presets(&request),
        "provider_address" => address(field(&request["address"])),
        "system_one" => system_one(&request),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_explicit_ocr_routes_and_unknown_provider_capabilities() {
        assert_eq!(
            metadata(
                &json!({"endpoints":["responses"],"capabilities":["ocr","ocr"]}),
                "openai"
            ),
            json!({"kind":"chat","endpoints":["responses","ocr"],"capabilities":["ocr","completion","chat"]})
        );
        assert_eq!(
            metadata(&json!({"capabilities":["vendor-extension"]}), "openai"),
            json!({"kind":"","endpoints":[],"capabilities":["vendor-extension"]})
        );
    }

    #[test]
    fn validates_address_templates_and_decision_requests() {
        assert!(execute(br#"{"operation":"provider_address","address":"https://{name}.example"}"#)["error"].is_string());
        assert!(
            execute(br#"{"operation":"provider_address","address":"http://[::1]:13133/v1"}"#)
                .is_null()
        );
        let payload = json!({"operation":"system_one","model":"jev","text":r#"{"state":null,"questions":{"q":{}}, "stream":false}"#});
        assert_eq!(
            execute(payload.to_string().as_bytes())["body"]["model"],
            "jev"
        );
    }
}
