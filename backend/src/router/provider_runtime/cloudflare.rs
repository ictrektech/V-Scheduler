use super::{Api, Upstream, environment_value, provider_key_from_env, upstream_failure};
use reqwest::{RequestBuilder, Url};

pub(super) const WORKERS: &str = "cloudflare-workers-ai";
pub(super) const GATEWAY: &str = "cloudflare-ai-gateway";
pub(super) const KEY: &str = "CLOUDFLARE_API_KEY";
const ACCOUNT: &str = "CLOUDFLARE_ACCOUNT_ID";
const GATEWAY_ID: &str = "CLOUDFLARE_GATEWAY_ID";
pub(super) const WORKERS_ENV: &[&str] = &[KEY, ACCOUNT];
pub(super) const GATEWAY_ENV: &[&str] = &[KEY, ACCOUNT, GATEWAY_ID];

pub(super) fn env(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        WORKERS => Some(WORKERS_ENV),
        GATEWAY => Some(GATEWAY_ENV),
        _ => None,
    }
}

pub(super) struct Access<'a> {
    pub account: &'a str,
    pub gateway: Option<&'a str>,
    pub key: &'a str,
}

pub(super) fn credentials(upstream: &Upstream) -> Api<Access<'_>> {
    let missing = || {
        upstream_failure(
            401,
            "Cloudflare API key, account ID or gateway ID is missing",
        )
    };
    let account = environment_value(upstream, ACCOUNT).ok_or_else(missing)?;
    let gateway = if upstream.provider == GATEWAY {
        Some(environment_value(upstream, GATEWAY_ID).ok_or_else(missing)?)
    } else {
        None
    };
    Ok(Access {
        account,
        gateway,
        key: provider_key_from_env(upstream, &[KEY])?,
    })
}

fn escaped_segment(value: &str) -> String {
    let mut segment = Url::parse("https://example.invalid/").unwrap();
    segment.path_segments_mut().unwrap().push(value);
    segment.path().trim_start_matches('/').to_owned()
}

impl Access<'_> {
    pub fn base(&self, upstream: &Upstream, protocol: &str) -> String {
        let configured = upstream.base_url.trim_end_matches('/');
        let template = match (self.gateway, configured) {
            (Some(_), "" | "https://gateway.ai.cloudflare.com") => format!(
                "https://gateway.ai.cloudflare.com/v1/{{{ACCOUNT}}}/{{{GATEWAY_ID}}}/{protocol}"
            ),
            (None, "" | "https://api.cloudflare.com") => {
                format!("https://api.cloudflare.com/client/v4/accounts/{{{ACCOUNT}}}/ai/v1")
            }
            _ => configured.to_owned(),
        };
        let value = template.replace("{CLOUDFLARE_ACCOUNT_ID}", &escaped_segment(self.account));
        self.gateway.map_or(value.clone(), |gateway| {
            value.replace("{CLOUDFLARE_GATEWAY_ID}", &escaped_segment(gateway))
        })
    }

    pub fn authenticate(&self, request: RequestBuilder) -> RequestBuilder {
        if self.gateway.is_some() {
            request.header("cf-aig-authorization", format!("Bearer {}", self.key))
        } else {
            request.bearer_auth(self.key)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::provider_runtime;
    use axum::{Json, Router, extract::Path, http::HeaderMap, routing::post};
    use serde_json::Value;
    use serde_json::json;

    #[test]
    fn keeps_account_and_gateway_fields_in_the_configured_provider_scope() {
        let upstream = Upstream {
            provider: GATEWAY.into(),
            provider_credentials: json!({"type":"api_key","key":"fixture","env":{(ACCOUNT):"example-account",(GATEWAY_ID):"example-gateway"}}),
            ..Default::default()
        };
        let access = credentials(&upstream).unwrap();
        assert_eq!(
            access.base(&upstream, "compat"),
            "https://gateway.ai.cloudflare.com/v1/example-account/example-gateway/compat"
        );
        assert_eq!(
            access.base(&upstream, "anthropic"),
            "https://gateway.ai.cloudflare.com/v1/example-account/example-gateway/anthropic"
        );
        let request = access
            .authenticate(reqwest::Client::new().get("http://127.0.0.1"))
            .build()
            .unwrap();
        assert_eq!(request.headers()["cf-aig-authorization"], "Bearer fixture");
        assert!(!request.headers().contains_key("authorization"));
        let upstream = Upstream {
            provider: WORKERS.into(),
            ..upstream
        };
        let access = credentials(&upstream).unwrap();
        assert_eq!(
            access.base(&upstream, "compat"),
            "https://api.cloudflare.com/client/v4/accounts/example-account/ai/v1"
        );
    }

    #[tokio::test]
    async fn routes_workers_and_gateway_protocols_with_their_respective_headers() {
        const WORKER: &str = "@cf/deepseek-ai/deepseek-v4-flash-0731";
        const COMPAT: &str = "workers-ai/@cf/deepseek-ai/deepseek-v4-flash-0731";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/{{{ACCOUNT}}}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/{account}/chat/completions",post(|Path(account): Path<String>,headers: HeaderMap,Json(body): Json<Value>| async move {
                assert_eq!(account,"fixture-account");
                if body["model"] == COMPAT {
                    assert_eq!(headers["cf-aig-authorization"],"Bearer gateway-fixture");
                    assert!(!headers.contains_key("authorization"));
                    assert_eq!(body["max_tokens"],32);
                } else {
                    assert_eq!(body["model"],WORKER);
                    assert_eq!(headers["authorization"],"Bearer workers-fixture");
                    assert!(!headers.contains_key("cf-aig-authorization"));
                    assert_eq!(body["max_completion_tokens"],32);
                }
                ([("content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"answer\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
            }))
            .route("/{account}/responses",post(|Path(account): Path<String>,headers: HeaderMap,Json(body): Json<Value>| async move {
                assert_eq!(account,"fixture-account");
                assert_eq!(headers["cf-aig-authorization"],"Bearer gateway-fixture");
                assert!(!headers.contains_key("authorization"));
                assert_eq!(body["model"],"gpt-5.4");
                let frames=[
                    json!({"type":"response.output_text.delta","delta":"answer"}),
                    json!({"type":"response.completed","response":{"status":"completed","output":[]}}),
                ];
                ([("content-type","text/event-stream")],frames.iter().map(|frame|format!("data: {frame}\n\n")).collect::<String>())
            }))
            .route("/{account}/v1/messages",post(|Path(account): Path<String>,headers: HeaderMap,Json(body): Json<Value>| async move {
                assert_eq!(account,"fixture-account");
                assert_eq!(headers["cf-aig-authorization"],"Bearer gateway-fixture");
                assert!(!headers.contains_key("authorization") && !headers.contains_key("x-api-key"));
                assert_eq!(body["model"],"claude-fable-5");
                let frames=[
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"answer"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ];
                ([("content-type","text/event-stream")],frames.iter().map(|frame|format!("data: {frame}\n\n")).collect::<String>())
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let workers = Upstream {
            provider: WORKERS.into(),
            base_url: url.clone(),
            provider_credentials: json!({"type":"api_key","key":"workers-fixture","env":{(ACCOUNT):"fixture-account"}}),
            ..Default::default()
        };
        let cloud = Upstream {
            provider: GATEWAY.into(),
            base_url: url,
            provider_credentials: json!({"type":"api_key","key":"gateway-fixture","env":{(ACCOUNT):"fixture-account",(GATEWAY_ID):"fixture-gateway"}}),
            ..Default::default()
        };
        let models: Value = provider_runtime::response(&gateway, &cloud, "models", Value::Null)
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        for model in [COMPAT, "gpt-5.4", "claude-fable-5"] {
            assert!(
                models["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["id"] == model)
            );
        }
        for (upstream, model, stream) in [
            (&workers, WORKER, true),
            (&cloud, COMPAT, false),
            (&cloud, "gpt-5.4", true),
            (&cloud, "claude-fable-5", false),
        ] {
            let response = provider_runtime::response(
                &gateway,
                upstream,
                "chat",
                json!({"model":model,"max_tokens":32,"stream":stream,
                "messages":[{"role":"user","content":"Question"}]}),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 200);
            let data = response.text().await.unwrap();
            assert!(data.contains("answer"));
            if stream {
                assert!(data.ends_with("data: [DONE]\n\n"));
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
