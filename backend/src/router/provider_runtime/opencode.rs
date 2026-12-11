use super::Upstream;

pub(super) const KEY: &str = "OPENCODE_API_KEY";
pub(super) const ZEN: &str = "opencode";
pub(super) const GO: &str = "opencode-go";

pub(super) fn origin(provider: &str) -> Option<&'static str> {
    match provider {
        ZEN => Some("https://opencode.ai/zen"),
        GO => Some("https://opencode.ai/zen/go"),
        _ => None,
    }
}

pub(super) fn uses_preset(upstream: &Upstream) -> bool {
    origin(&upstream.provider)
        .is_some_and(|preset| upstream.base_url.trim_end_matches('/') == preset)
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[tokio::test]
    async fn routes_zen_and_go_models_via_their_native_protocols() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fixture_address = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().fallback(axum::routing::post(
            |uri: axum::http::Uri, headers: HeaderMap, axum::Json(wire): axum::Json<Value>| async move {
                let frames = match uri.path() {
                    "/zen/chat/completions" | "/go/chat/completions" => {
                        assert_eq!(wire["model"], "deepseek-v4-pro");
                        assert_eq!(headers["authorization"], "Bearer fixture-key");
                        if uri.path().starts_with("/zen") {
                            assert_eq!(wire["reasoning_effort"], "high");
                        } else {
                            assert_eq!(wire["thinking"]["type"], "enabled");
                        }
                        vec![
                            json!({"choices":[{"index":0,"delta":{"content":"Zen test"}}]}),
                            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
                        ]
                    }
                    "/zen/responses" | "/go/responses" => {
                        assert_eq!(headers["authorization"], "Bearer fixture-key");
                        assert_eq!(wire["model"], if uri.path().starts_with("/zen") {"gpt-5.4"} else {"gpt-6-luna"});
                        vec![
                            json!({"type":"response.output_text.delta","delta":"Zen test"}),
                            json!({"type":"response.completed","response":{"status":"completed","output":[]}}),
                        ]
                    }
                    "/zen/v1/messages" | "/go/v1/messages" => {
                        assert_eq!(wire["model"], "claude-haiku-5-5");
                        assert_eq!(headers["x-api-key"], "fixture-key");
                        assert_eq!(wire["thinking"]["type"], "adaptive");
                        vec![
                            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Zen test"}}),
                            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                        ]
                    }
                    "/zen/models/gemini-3.1-pro:streamGenerateContent" => {
                        assert_eq!(uri.query(), Some("alt=sse"));
                        assert_eq!(headers["x-goog-api-key"], "fixture-key");
                        assert_eq!(wire["contents"][0]["parts"][0]["text"], "Hi");
                        vec![json!({"candidates":[{"content":{"parts":[{"text":"Zen test"}]},"finishReason":"STOP"}]})]
                    }
                    path => panic!("unexpected OpenCode path {path}"),
                };
                let output: String = frames.iter().map(|frame| format!("data: {frame}\n\n")).collect();
                ([( "content-type", "text/event-stream")], output)
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        for (provider, path, model_ids, count) in [
            (
                opencode::ZEN,
                "zen",
                &[
                    "deepseek-v4-pro",
                    "gpt-5.4",
                    "claude-haiku-5-5",
                    "gemini-3.1-pro",
                ][..],
                83,
            ),
            (
                opencode::GO,
                "go",
                &["deepseek-v4-pro", "gpt-6-luna", "claude-haiku-5-5"][..],
                30,
            ),
        ] {
            let upstream = Upstream {
                provider: provider.into(),
                base_url: format!("{fixture_address}/{path}"),
                provider_credentials: json!({"type":"api_key","env":{opencode::KEY:"fixture-key"}}),
                ..Default::default()
            };
            let result = response(&gateway, &upstream, "models", json!({}))
                .await
                .unwrap();
            let models: Value = result.json().await.unwrap();
            let models = models["models"].as_array().unwrap();
            assert_eq!(models.len(), count);
            for id in model_ids {
                assert!(models.iter().any(|row| row["id"] == *id));
                for stream in [false, true] {
                    let body = json!({"model":id,"messages":[{"role":"user","content":"Hi"}],
                        "max_tokens":64,"reasoning_effort":"high","stream":stream});
                    let result = response(&gateway, &upstream, "chat", body).await.unwrap();
                    assert_eq!(result.status(), 200);
                    let output = result.text().await.unwrap();
                    assert!(output.contains("Zen test"), "{id}: {output}");
                    assert_eq!(output.contains("data: [DONE]"), stream);
                }
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
