use super::{Api, Failure, Upstream, environment_value};
use reqwest::Url;

pub(super) const ID: &str = "azure";
pub(super) const KEY: &str = "AZURE_OPENAI_API_KEY";
const BASE: &str = "AZURE_OPENAI_BASE_URL";
const RESOURCE: &str = "AZURE_OPENAI_RESOURCE_NAME";
const VERSION: &str = "AZURE_OPENAI_API_VERSION";
const DEPLOYMENTS: &str = "AZURE_OPENAI_DEPLOYMENT_NAME_MAP";
pub(super) const ENV: &[&str] = &[KEY, BASE, RESOURCE, VERSION, DEPLOYMENTS];

pub(super) fn deployment<'a>(upstream: &'a Upstream, model: &'a str) -> &'a str {
    environment_value(upstream, DEPLOYMENTS)
        .into_iter()
        .flat_map(|mapping| mapping.split(','))
        .filter_map(|entry| entry.trim().split_once('='))
        .filter(|(id, deployment)| id.trim() == model && !deployment.trim().is_empty())
        .map(|(_, deployment)| deployment.trim())
        .last()
        .unwrap_or(model)
}

pub(super) fn url(upstream: &Upstream, responses: bool) -> Api<Url> {
    let resource;
    let base = if let Some(base) = environment_value(upstream, BASE)
        .map(str::trim)
        .filter(|base| !base.is_empty())
    {
        base
    } else if let Some(name) = environment_value(upstream, RESOURCE) {
        if !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Failure::new(400, "invalid Azure resource name"));
        }
        resource = format!("https://{name}.openai.azure.com/openai/v1");
        &resource
    } else {
        upstream.base_url.trim()
    };
    let invalid = || {
        Failure::new(
            400,
            "configure a valid Azure OpenAI base URL or resource name",
        )
    };
    let mut url = Url::parse(base).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    let host = url.host_str().ok_or_else(invalid)?;
    let azure = [
        ".openai.azure.com",
        ".cognitiveservices.azure.com",
        ".ai.azure.com",
    ]
    .iter()
    .any(|suffix| host.ends_with(suffix));
    if azure
        && matches!(
            url.path().trim_end_matches('/'),
            "" | "/openai" | "/openai/v1/responses"
        )
    {
        url.set_path("/openai/v1");
        url.set_query(None);
    }
    {
        let mut segments = url.path_segments_mut().map_err(|_| invalid())?;
        segments.pop_if_empty();
        if responses {
            segments.push("responses");
        } else {
            segments.extend(["chat", "completions"]);
        }
    }
    if responses {
        let query: Vec<_> = url
            .query_pairs()
            .filter(|(key, _)| key != "api-version")
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        url.set_query(None);
        url.query_pairs_mut().extend_pairs(query).append_pair(
            "api-version",
            environment_value(upstream, VERSION).unwrap_or("v1"),
        );
    }
    url.set_fragment(None);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::provider_runtime;
    use axum::{Json, Router, extract::Query, http::HeaderMap, routing::post};
    use serde_json::Value;
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn normalizes_public_cloud_resource_addresses_and_scoped_configuration() {
        let mut upstream = Upstream {
            base_url: "https://example.openai.azure.com/openai/v1/responses".into(),
            provider_credentials: json!({"env":{(DEPLOYMENTS):"gpt-5=preview, gpt-5.4 = production", (VERSION):"2025-04-01-preview"}}),
            ..Default::default()
        };
        assert_eq!(
            url(&upstream, true).unwrap().as_str(),
            "https://example.openai.azure.com/openai/v1/responses?api-version=2025-04-01-preview"
        );
        assert_eq!(
            url(&upstream, false).unwrap().as_str(),
            "https://example.openai.azure.com/openai/v1/chat/completions"
        );
        assert_eq!(deployment(&upstream, "gpt-5.4"), "production");
        assert_eq!(deployment(&upstream, "custom"), "custom");
        upstream.provider_credentials = json!({"env":{(RESOURCE):"other-resource"}});
        assert_eq!(
            url(&upstream, true).unwrap().as_str(),
            "https://other-resource.openai.azure.com/openai/v1/responses?api-version=v1"
        );
    }

    #[tokio::test]
    async fn routes_azure_deployments_with_distinct_responses_and_chat_headers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/proxy", listener.local_addr().unwrap());
        let fixture = Router::new()
            .route("/proxy/responses",post(|headers: HeaderMap, Query(query): Query<HashMap<String,String>>, Json(body): Json<Value>| async move {
                assert_eq!(headers["api-key"],"fixture-azure");
                assert!(!headers.contains_key("authorization"));
                assert_eq!(query["api-version"],"2025-04-01-preview");
                assert_eq!(body["model"],"deployment-responses");
                let frames=[
                    json!({"type":"response.output_text.delta","delta":"Azure Responses"}),
                    json!({"type":"response.completed","response":{"status":"completed","output":[],"usage":{"input_tokens":2,"output_tokens":1}}}),
                ];
                ([( "content-type","text/event-stream")],frames.iter().map(|frame|format!("data: {frame}\n\n")).collect::<String>())
            }))
            .route("/proxy/chat/completions",post(|headers: HeaderMap, Query(query): Query<HashMap<String,String>>, Json(body): Json<Value>|async move {
                assert_eq!(headers["authorization"],"Bearer fixture-azure");
                assert!(!headers.contains_key("api-key") && query.is_empty());
                assert_eq!(body["model"],"deployment-chat");
                let frame=json!({"choices":[{"delta":{"content":"Azure Chat"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1}});
                ([( "content-type","text/event-stream")],format!("data: {frame}\n\ndata: [DONE]\n\n"))
            }));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: ID.into(),
            base_url,
            provider_credentials: json!({"type":"api_key","env":{(KEY):"fixture-azure",
                (DEPLOYMENTS):"gpt-5.4=deployment-responses,deepseek-v4-pro=deployment-chat",(VERSION):"2025-04-01-preview"}}),
            ..Default::default()
        };
        let models: Value = provider_runtime::response(&gateway, &upstream, "models", Value::Null)
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        for (id, output, stream) in [
            ("gpt-5.4", "Azure Responses", false),
            ("deepseek-v4-pro", "Azure Chat", true),
        ] {
            assert!(
                models["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["id"] == id)
            );
            let response = provider_runtime::response(
                &gateway,
                &upstream,
                "chat",
                json!({
                    "model":id,"stream":stream,"messages":[{"role":"user","content":"Question"}]
                }),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 200);
            let data = response.text().await.unwrap();
            assert!(data.contains(output));
            if stream {
                assert!(data.ends_with("data: [DONE]\n\n"));
            }
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
