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
    // The remote Ollama prefix already identifies both the node and the role.
    let remote = upstream_id.starts_with("ollama-node-")
        && field(&model["qualified"]).strip_prefix(upstream_id)
            .is_some_and(|suffix| suffix.strip_prefix('/') == Some(field(&model["id"])));
    let pinned =
        !remote && upstream.is_object() && !virtual_model && model["kind"] != "service" && !deployment;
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
    let mode = field(&input["mode"]);
    let vos = mode == "vos";
    let token = match mode {
        "vos" => "VOS_TOKEN",
        "key" => "API_KEY",
        _ => "ACCESS_TOKEN",
    };
    let login = |interactive: bool| {
        if !vos {
            return String::new();
        }
        let url = shell(&format!(
            "{}/v1000/user/login",
            field(&input["origin"]).trim_end_matches('/')
        ));
        let credentials = if interactive {
            r#"IFS= read -r -p 'VOS username: ' user || exit 1
  IFS= read -rs -p 'VOS password: ' pass || exit 1
  printf '\n' >&2
  printf '%s' "$pass" | jq -Rs --arg user "$user" '{username:$user,password:.,application:"nas"}'"#
        } else {
            r#"jq -en 'if (env.VOS_USERNAME // "") != "" and (env.VOS_PASSWORD // "") != ""
    then {username:env.VOS_USERNAME,password:env.VOS_PASSWORD,application:"nas"}
    else error("Set VOS_USERNAME and VOS_PASSWORD") end'"#
        };
        format!(
            r#"unset VOS_TOKEN
VOS_TOKEN=$(
  set -o pipefail
  payload=$({credentials}) || exit 1
  printf '%s' "$payload" |
    curl --fail-with-body -sS "${{VOS_TLS[@]}}" {url} -H 'Content-Type: application/json' --data-binary @- |
    jq -er '.data.access_token | strings | select(length > 0)'
) && printf 'VOS login OK\n' || {{ unset VOS_TOKEN; printf 'Login failed. Check jq, TLS and credentials.\n' >&2; false; }}"#
        )
    };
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
        (
            "/ml/video/structure",
            json!({"asset_id":"example","video_path":"/data/example.mp4"}),
        ),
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
        (
            "/audio/speech",
            json!({"input":"Hello","voice":if upstream_id == "app-v-voice" { "default" } else { "alloy" }}),
        ),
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
        ("/ml/predictions", &["image=@image.png"]),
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
        let header = if path == "/messages" && !vos {
            "x-api-key:"
        } else {
            "Authorization: Bearer"
        };
        let mut command = vec![
            if vos {
                format!(r#"curl --fail-with-body -sS "${{VOS_TLS[@]}}" {}"#, shell(&url))
            } else {
                format!("curl --fail-with-body -sS {}", shell(&url))
            },
            format!(r#"-H "{header} ${{{token}:?set {token}}}""#),
        ];
        if path == "/messages" {
            command.push("-H 'anthropic-version: 2023-06-01'".into());
        }
        if pinned && !voice {
            command.push(format!(
                "-H {}",
                shell(&format!("X-VRouter-Upstream: {upstream_id}"))
            ));
        }
        if path == "/audio/speech" {
            command.push("--output speech.mp3".into());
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
        "login": login(true),
        "scriptLogin": login(false),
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
    fn remote_ollama_uses_qualified_model_without_routing_header() {
        for mode in ["vos", "key", "internal"] {
            let result = render(&json!({
                "mode":mode,
                "model":{"id":"qwen3.5:2b","qualified":"ollama-node-abc-qa/qwen3.5:2b",
                         "upstream_id":"ollama-node-abc-qa","endpoints":["chat"]},
                "upstream":{"protocol":"openai"}
            }));
            assert_eq!(result["pinned"], false);
            let cmd = field(&result["examples"][0]["command"]);
            assert!(cmd.contains(r#""model":"ollama-node-abc-qa/qwen3.5:2b""#));
            assert!(!cmd.contains("X-VRouter-Upstream"));
        }
    }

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
    fn lan_examples_preserve_routes_and_separate_credentials() {
        for (mode, base, token) in [
            (
                "vos",
                "https://vos:1180/api/com.ictrek.v-scheduler/v1",
                "VOS_TOKEN",
            ),
            ("key", "http://host:24567/v1", "API_KEY"),
        ] {
            let result = render(&json!({
                "mode":mode,"base":base,"origin":"https://vos:1180",
                "model":{"id":"native","qualified":"ml/native","upstream_id":"app-ml-server",
                         "endpoints":["embeddings","ml/predictions","ml/video/structure"]},
                "upstream":{"protocol":"ml_server"},
            }));
            let script = field(&result["login"]);
            let unattended = field(&result["scriptLogin"]);
            assert!(!unattended.contains("read "));
            assert_eq!(unattended.contains("env.VOS_PASSWORD"), mode == "vos");
            if mode == "vos" {
                assert!(script.contains("read -rs") && script.contains("jq -Rs"));
                assert!(script.contains("unset VOS_TOKEN") && script.contains("VOS_TLS[@]"));
                assert!(!script.contains("env.VOS_PASSWORD"));
            }
            assert_eq!(
                field(&result["login"]).contains("https://vos:1180/v1000/user/login"),
                mode == "vos"
            );
            let rows = result["examples"].as_array().unwrap();
            assert_eq!(rows.len(), 3);
            for row in rows {
                let cmd = field(&row["command"]);
                assert!(
                    cmd.contains(base)
                        && cmd.contains(token)
                        && cmd.contains("X-VRouter-Upstream: app-ml-server")
                );
                assert!(cmd.contains("native") && !cmd.contains("ml/native"));
            }
        }
    }

    #[test]
    fn local_speech_uses_provider_default_without_prompting_apps() {
        for mode in ["key", "vos", "internal"] {
            let result = render(&json!({
                "mode":mode,
                "model":{"id":"tts","qualified":"v-voice/tts","upstream_id":"app-v-voice","endpoints":["audio/speech"]},
                "upstream":{"protocol":"openai"}
            }));
            let cmd = field(&result["examples"][0]["command"]);
            assert!(cmd.contains(r#""voice":"default""#) && cmd.contains("--output speech.mp3"));
            assert!(!cmd.contains("read ") && !cmd.contains("alloy"));
        }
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
