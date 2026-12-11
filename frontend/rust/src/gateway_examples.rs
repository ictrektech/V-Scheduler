use crate::{field, playground_routes};
use serde_json::{Value, json};

fn shell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) fn render(input: &Value) -> Value {
    let model = &input["model"];
    let upstream = &input["upstream"];
    let placement = &input["placement"];
    let upstream_id = field(&model["upstream_id"]);
    let protocol = field(&upstream["protocol"]);
    let deployment = !field(&model["execution_placement"]["deployment_id"]).is_empty();
    let virtual_model = model["virtual"] == true;
    let pinned =
        upstream.is_object() && !virtual_model && model["kind"] != "service" && !deployment;
    let voice = placement.is_object() && upstream_id == "app-v-voice";
    let model_id = field(&model[if pinned { "id" } else { "qualified" }]);
    let endpoints = model["endpoints"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let declared: Vec<_> = endpoints
        .iter()
        .map(|value| playground_routes::normalize(field(value)))
        .collect();
    let base = input["base"]
        .as_str()
        .unwrap_or("http://v-scheduler:8080/v1")
        .trim_end_matches('/');
    let voice_route = "/api/v1/voice/compute/transcriptions";
    let voice_url = format!("{}{voice_route}", field(&input["api"]));
    let chat = json!([{"role":"user","content":"Hello"}]);
    let mut examples = Vec::new();
    let json_requests = [
        ("/chat/completions", json!({"messages":chat})),
        ("/messages", json!({"messages":chat,"max_tokens":128})),
        ("/responses", json!({"input":"Hello","store":false})),
        ("/completions", json!({"prompt":"Hello","max_tokens":128})),
        ("/embeddings", json!({"input":"Example text"})),
        (
            "/rerank",
            json!({"query":"Example query","documents":["First document","Second document"],"top_n":1}),
        ),
        (
            "/images/generations",
            json!({"prompt":"A mountain at sunrise"}),
        ),
        (
            "/videos/generations",
            json!({"prompt":"A mountain at sunrise"}),
        ),
        ("/audio/speech", json!({"input":"Hello","voice":"alloy"})),
        ("/moderations", json!({"input":"Example text"})),
        (
            "/systemone",
            if protocol == "openai_decisions" {
                json!({"state":"Example request","questions":{"category":{"type":"choice","instructions":"Classify the request","criteria":{"general":"General request","technical":"Technical request"}}}})
            } else {
                json!({"state":"Example request","questions":{"general":{"type":"noul","instructions":"Is the request general?"}}})
            },
        ),
        (
            "/decisions",
            json!({"input":"Example request","questions":[{"name":"category","type":"choice","choices":[{"value":"general","description":"General request"},{"value":"technical","description":"Technical request"}],"instructions":"Classify the request"}]}),
        ),
    ];
    let multipart_requests: &[(&str, &[&str])] = &[
        ("/ocr", &["image=@image.png"]),
        ("/audio/transcriptions", &["file=@audio.wav"]),
        ("/audio/translations", &["file=@audio.wav"]),
        (
            "/images/edits",
            &["image=@image.png", "prompt=A watercolor painting"],
        ),
        ("/images/variations", &["image=@image.png"]),
    ];
    let exposed = |path: &str| {
        if voice {
            return path == "/audio/transcriptions";
        }
        if placement.is_object() && path != "/images/generations" {
            return false;
        }
        if deployment
            || virtual_model
            || upstream.is_null()
            || !playground_routes::ENDPOINTS
                .iter()
                .any(|endpoint| endpoint.1 == path)
        {
            return declared.contains(&playground_routes::normalize(path));
        }
        let route = match (protocol, path, pinned) {
            ("anthropic", "/chat/completions", _) => "/messages",
            ("openai", "/messages", false) => "/chat/completions",
            _ => path,
        };
        playground_routes::supports(upstream, model, route)
    };
    let mut add_example = |path: &str, fields: Vec<String>| {
        let (url, title) = if voice {
            (voice_url.clone(), format!("POST {voice_route}"))
        } else {
            (format!("{base}{path}"), format!("POST /v1{path}"))
        };
        let mut command = vec![format!("curl -fsS {}", shell(&url))];
        if path == "/messages" {
            command.extend([
                r#"-H "x-api-key: $ACCESS_TOKEN""#.to_owned(),
                "-H 'anthropic-version: 2023-06-01'".into(),
            ]);
        } else {
            command.push(r#"-H "Authorization: Bearer $ACCESS_TOKEN""#.into());
        }
        if pinned && !voice {
            command.push(format!(
                "-H {}",
                shell(&format!("X-VRouter-Upstream: {upstream_id}"))
            ));
        }
        command.extend(fields);
        examples.push(json!({"title":title,"command":command.join(" \\\n  ")}));
    };
    for (path, mut body) in json_requests {
        if exposed(path) {
            body["model"] = json!(model_id);
            if placement.is_object() {
                body["compute_deployment_id"] = placement["deployment_id"].clone();
            }
            add_example(
                path,
                vec![
                    "-H 'Content-Type: application/json'".into(),
                    format!("-d {}", shell(&body.to_string())),
                ],
            );
        }
    }
    for &(path, fields) in multipart_requests {
        if exposed(path) {
            let fields = if voice {
                vec![
                    "file=@audio.wav".to_owned(),
                    format!("deployment_id={}", field(&placement["deployment_id"])),
                    format!("executor_id={}", field(&placement["executor_id"])),
                ]
            } else {
                let mut parts = vec![format!("model={model_id}")];
                parts.extend(fields.iter().map(|part| (*part).into()));
                parts
            };
            add_example(
                path,
                fields
                    .iter()
                    .map(|part| format!("-F {}", shell(part)))
                    .collect(),
            );
        }
    }
    json!({
        "examples": examples,
        "deployment": deployment,
        "voice": voice,
        "pinned": pinned,
        "declared": if examples.is_empty() { endpoints.iter().map(field).collect::<Vec<_>>().join(" · ") } else { String::new() },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_examples_pin_shell_quoted_target_and_native_model() {
        let result = render(&json!({
            "model":{"id":"chat","qualified":"team/chat","upstream_id":"node's","endpoints":["chat"]},
            "upstream":{"protocol":"openai"},
        }));
        let examples = result["examples"].as_array().unwrap();
        assert_eq!(examples.len(), 1);
        let command = field(&examples[0]["command"]);
        assert!(command.contains(r"X-VRouter-Upstream: node'\''s"));
        assert!(command.contains(r#""model":"chat""#));
    }

    #[test]
    fn voice_placement_uses_compute_endpoint_and_vos_auth() {
        let result = render(&json!({
            "api":"http://vos/app/scheduler",
            "model":{"qualified":"speech","upstream_id":"app-v-voice"},
            "placement":{"deployment_id":"deployed","executor_id":"worker"},
        }));
        let examples = result["examples"].as_array().unwrap();
        assert_eq!(examples.len(), 1);
        let command = field(&examples[0]["command"]);
        assert!(command.contains("http://vos/app/scheduler/api/v1/voice/compute/transcriptions"));
        assert!(command.contains("deployment_id=deployed"));
        assert!(command.contains("executor_id=worker"));
        assert!(!command.contains("X-VRouter-Upstream"));
    }
}
