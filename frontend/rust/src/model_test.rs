use crate::field;
use serde_json::{Value, json};

const RESULT_LABELS: &[(&str, &str)] = &[
    ("passed", "测试通过"),
    ("network", "网络不可达"),
    ("auth", "鉴权失败"),
    ("unloaded", "模型未加载"),
    ("timeout", "请求超时"),
    ("failed", "测试未通过"),
];
const REACHABILITY_LABELS: &[(&str, &str)] = &[
    ("reachable", "可达"),
    ("unreachable", "不可达"),
    ("unknown", "未确认"),
];

fn result(outcome: &str, reachability: &str) -> Value {
    json!({"outcome":outcome,"reachability":reachability})
}

fn model_not_loaded(message: &str) -> bool {
    let words = |character: char| character.is_ascii_alphanumeric() || character == '_';
    message.match_indices("model").any(|(start, _)| {
        let before = message[..start].chars().next_back();
        let after = &message[start + 5..];
        if before.is_some_and(words) || after.chars().next().is_some_and(words) {
            return false;
        }
        let line = after.lines().next().unwrap_or_default();
        line.char_indices().take(101).any(|(index, _)| {
            if line[..index].chars().next_back().is_some_and(words) {
                return false;
            }
            ["not loaded", "not running", "unloaded"]
                .iter()
                .any(|label| {
                    line[index..]
                        .strip_prefix(label)
                        .is_some_and(|tail| !tail.chars().next().is_some_and(words))
                })
        })
    })
}

fn classify(input: &Value) -> Value {
    let code = field(&input["code"]).to_ascii_lowercase();
    let status = input["status"].as_u64().unwrap_or_default();
    let responded = input["responded"] == true;
    let reach = if responded { "reachable" } else { "unknown" };
    if code == "upstream_network_unreachable" {
        return result("network", "unreachable");
    }
    if code == "upstream_auth_failed" {
        return result("auth", "reachable");
    }
    if code == "upstream_request_timeout" || (responded && matches!(status, 408 | 504)) {
        return result("timeout", reach);
    }
    if responded && matches!(status, 401 | 403) {
        return result("auth", "reachable");
    }
    if responded
        && (matches!(code.as_str(), "model_not_loaded" | "model_not_running")
            || model_not_loaded(&field(&input["message"]).to_ascii_lowercase()))
    {
        return result("unloaded", "reachable");
    }
    result("failed", reach)
}

pub(crate) fn run(bytes: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(bytes).unwrap_or_default();
    match field(&input["operation"]) {
        "scope" => {
            let sub = field(&input["identity"]["sub"]);
            let method = field(&input["method"]);
            if sub.is_empty() || method.is_empty() || method == "anonymous" {
                Value::Null
            } else {
                json!(format!(
                    "vscheduler:model-tests:v1:{}",
                    json!([input["api"], method, sub])
                ))
            }
        }
        "classify" => classify(&input),
        "labels" => json!({
            "result":RESULT_LABELS.iter().map(|(key,label)|(key.to_string(),json!(label))).collect::<serde_json::Map<String,Value>>(),
            "reachability":REACHABILITY_LABELS.iter().map(|(key,label)|(key.to_string(),json!(label))).collect::<serde_json::Map<String,Value>>(),
        }),
        "location" => {
            let upstream = &input["upstream"];
            let host = field(&input["host"]);
            if upstream["source"] == "v-scheduler"
                && matches!(
                    field(&upstream["id"]),
                    "v-scheduler/ollama-qa"
                        | "v-scheduler/ollama-embedding"
                        | "v-scheduler/ollama-rerank"
                )
            {
                json!({"label":"本机 VOS","host":input["vos"]})
            } else {
                json!({"label":if host.is_empty() {"执行位置未确认"} else {"上游主机"},"host":host})
            }
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_error_text_requires_word_boundaries_and_provider_response() {
        let input = json!({"message":"Model chat-v1 has not loaded","responded":true});
        assert_eq!(classify(&input)["outcome"], "unloaded");
        let input = json!({"message":"somemodel is not loaded","responded":true});
        assert_eq!(classify(&input)["outcome"], "failed");
        let input = json!({"message":"Model chat-v1 has not loaded","responded":false});
        assert_eq!(classify(&input)["reachability"], "unknown");
    }
}
