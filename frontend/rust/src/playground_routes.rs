use crate::field;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(crate) const ENDPOINTS: &[(&str, &str, &str, bool)] = &[
    ("chat", "/chat/completions", "Chat Completions", true),
    ("responses", "/responses", "Responses", true),
    ("messages", "/messages", "Anthropic Messages", true),
    ("completions", "/completions", "Text Completions", true),
    ("embeddings", "/embeddings", "Embeddings", false),
    ("images", "/images/generations", "Image Generations", false),
    ("edits", "/images/edits", "Image Edits", false),
    ("videos", "/videos/generations", "Video Generations", false),
    ("decisions", "/decisions", "OpenAI Decisions", false),
    ("systemone", "/systemone", "System One (Jev)", false),
];
const COMPLETION: &[&str] = &[
    "chat",
    "completion",
    "completions",
    "generate",
    "generation",
    "tools",
    "thinking",
];
const EMBEDDING: &[&str] = &["embedding", "embeddings"];
const OTHER: &[&str] = &[
    "image",
    "images",
    "image_generation",
    "image_edit",
    "image_variation",
    "video",
    "videos",
    "video_generation",
    "asr",
    "tts",
    "speech",
    "translation",
    "moderation",
    "rerank",
];

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn normalize(endpoint: &str) -> String {
    let endpoint = endpoint.trim().to_lowercase();
    let endpoint = endpoint.strip_prefix("/v1/").unwrap_or(&endpoint);
    let endpoint = endpoint
        .strip_prefix('/')
        .unwrap_or(endpoint)
        .replace(['-', '/'], "_");
    match endpoint.as_str() {
        "chat" | "chat_completions" => "chat_completions".into(),
        "response" | "responses" => "responses".into(),
        "message" | "messages" | "anthropic_messages" => "messages".into(),
        "completion" | "completions" => "completions".into(),
        "embedding" | "embeddings" => "embeddings".into(),
        _ => endpoint.replace('_', "/"),
    }
}

pub(crate) fn supports(upstream: &Value, model: &Value, path: &str) -> bool {
    let protocol = field(&upstream["protocol"]);
    if path == "/decisions" || protocol == "openai_decisions" {
        return protocol == "openai_decisions" && matches!(path, "/decisions" | "/systemone");
    }
    if protocol == "typesafe" && path != "/systemone" {
        return false;
    }
    let source = upstream["source"]
        .as_str()
        .filter(|source| !source.is_empty())
        .unwrap_or(if upstream["kind"] == "local" {
            "model-hub"
        } else {
            ""
        });
    let local = matches!(source, "model-hub" | "v-scheduler");
    let role = field(&upstream["role"]).to_lowercase();
    let embedding_role = matches!(role.as_str(), "embed" | "embedding");
    if local
        && ((role == "rerank" && path != "/rerank")
            || (path == "/rerank" && (role == "generate" || embedding_role)))
    {
        return false;
    }
    let chat_only = matches!(protocol, "chat_completions" | "ollama" | "pi")
        || (protocol.is_empty() && source == "model-hub");
    if (path == "/messages" && !chat_only && protocol != "anthropic")
        || (path != "/messages" && protocol == "anthropic")
    {
        return false;
    }
    let endpoints = items(&model["endpoints"]);
    if !endpoints.is_empty() {
        let wanted = normalize(path);
        return endpoints.iter().any(|endpoint| {
            let declared = normalize(field(endpoint));
            declared == wanted
                || (declared == "chat_completions"
                    && chat_only
                    && matches!(path, "/responses" | "/messages"))
        });
    }
    let capabilities: Vec<_> = items(&model["capabilities"])
        .iter()
        .map(|capability| field(capability).trim().to_lowercase())
        .collect();
    let has = |wanted: &[&str]| {
        capabilities
            .iter()
            .any(|capability| wanted.contains(&capability.as_str()))
    };
    let known = has(COMPLETION) || has(EMBEDDING) || has(OTHER);
    match path {
        "/chat/completions" | "/responses" | "/messages" | "/completions" => {
            !(local && embedding_role)
                && if known {
                    has(COMPLETION)
                } else {
                    model["kind"] != "embedding"
                }
        }
        "/embeddings" => {
            !(local && role == "generate")
                && if known {
                    has(EMBEDDING)
                } else {
                    model["kind"] != "chat"
                }
        }
        _ => !chat_only,
    }
}

fn catalog(models: &[Value], upstreams: &[Value]) -> Value {
    let virtual_models: HashSet<_> = models
        .iter()
        .filter(|model| model["short"] != true && model["virtual"] == true)
        .map(|model| field(&model["qualified"]))
        .collect();
    let mut rows = Map::new();
    for model in models.iter().filter(|model| model["short"] != true) {
        let qualified = field(&model["qualified"]);
        if qualified.is_empty() {
            continue;
        }
        let virtual_model = model["virtual"] == true;
        if !virtual_model && virtual_models.contains(qualified) {
            continue;
        }
        let entry = rows.entry(qualified).or_insert_with(|| json!({}));
        let native = model["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or(qualified);
        let available: Vec<_> = if virtual_model {
            Vec::new()
        } else {
            upstreams
                .iter()
                .filter(|upstream| {
                    upstream["routing"]["disabled"] != true
                        && items(&upstream["model_ids"]).iter().any(|id| id == native)
                })
                .collect()
        };
        for (id, path, _, _) in ENDPOINTS {
            let existing = entry.get(*id).and_then(Value::as_array);
            let mut candidates = existing.cloned().unwrap_or_default();
            if *id=="edits" && virtual_model {continue;}
            if virtual_model {
                let wanted = normalize(path);
                if items(&model["endpoints"])
                    .iter()
                    .any(|declared| normalize(field(declared)) == wanted)
                {
                    entry[*id] = json!(["auto"]);
                }
                continue;
            }
            let mut seen: HashSet<String> = candidates
                .iter()
                .map(|candidate| field(candidate).to_owned())
                .collect();
            if seen.contains("auto") {
                continue;
            }
            for upstream in &available {
                if *id == "edits" && upstream["provider"]!="qwen-token-plan-cn"
                    && !field(&upstream["base_url"]).starts_with("https://token-plan.cn-beijing.maas.aliyuncs.com/") {continue;}
                let key = field(&upstream["id"]);
                if !key.is_empty() && !seen.contains(key) && supports(upstream, model, path) {
                    seen.insert(key.to_owned());
                    candidates.push(json!(key));
                }
            }
            if !candidates.is_empty() {
                entry[*id] = json!(candidates);
            }
        }
    }
    Value::Object(rows)
}

pub(crate) fn execute(input: &Value) -> Value {
    match field(&input["operation"]) {
        "endpoints" => json!(ENDPOINTS.iter().map(|(id,path,label,stream)| json!({"id":id,"path":path,"label":label,"stream":stream})).collect::<Vec<_>>()),
        "catalog" => catalog(items(&input["models"]), items(&input["upstreams"])),
        "normalize" => json!(normalize(field(&input["path"]))),
        "supports" => json!(supports(&input["upstream"], &input["model"], field(&input["path"]))),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_protocol_routing_and_model_duplicates() {
        let models = json!([
            {"qualified":"model","id":"native","endpoints":["openai-unsupported"]},
            {"qualified":"model","id":"other","endpoints":["chat"]},
            {"qualified":"model","id":"native","endpoints":["/v1/chat/completions"]},
            {"qualified":"auto","id":"auto","virtual":true,"endpoints":["responses"]},
            {"qualified":"alias","short":true,"id":"native"}
        ]);
        let upstreams = json!([
            {"id":"first","model_ids":["native"],"protocol":"ollama"},
            {"id":"second","model_ids":["other"],"protocol":"chat_completions"},
            {"id":"disabled","model_ids":["native"],"routing":{"disabled":true}},
            {"id":"embedding","model_ids":["native"],"protocol":"ollama","role":"embed","source":"v-scheduler"},
            {"id":"anthropic","model_ids":["native"],"protocol":"anthropic"}
        ]);
        let routes = catalog(items(&models), items(&upstreams));
        assert_eq!(
            routes["model"]["responses"],
            json!(["second", "first", "embedding"])
        );
        assert_eq!(
            routes["model"]["chat"],
            json!(["second", "first", "embedding"])
        );
        assert_eq!(routes["auto"], json!({"responses":["auto"]}));
        assert!(routes.get("alias").is_none());
        assert!(!supports(
            &upstreams[3],
            &json!({"capabilities":["chat"]}),
            "/chat/completions"
        ));
        assert!(!supports(&upstreams[4], &json!({}), "/responses"));
        assert!(supports(&upstreams[4], &json!({}), "/messages"));
    }
}
