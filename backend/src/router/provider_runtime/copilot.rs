use super::*;
use crate::provider_adapter::CredentialFile;

pub(super) const ID: &str = "github-copilot";
pub(super) const BASE: &str = "https://api.individual.githubcopilot.com";
pub(super) const KEY: &str = "COPILOT_GITHUB_TOKEN";
const HEADERS: [(&str, &str); 4] = [
    ("User-Agent", "GitHubCopilotChat/0.35.0"),
    ("Editor-Version", "vscode/1.107.0"),
    ("Editor-Plugin-Version", "copilot-chat/0.35.0"),
    ("Copilot-Integration-Id", "vscode-chat"),
];

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == ID && credential_environment_supported(upstream, &[KEY])
}

fn domain(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    if value.is_empty() {
        return None;
    }
    let url = reqwest::Url::parse(&if value.contains("://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    })
    .ok()?;
    let host = url.host_str()?;
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return None;
    }
    Some(host.to_owned())
}

fn token_origin(token: &str, enterprise: Option<&str>) -> String {
    let mut fields = token.split(';');
    let from_token = fields
        .find_map(|field| field.strip_prefix("proxy-ep="))
        .filter(|host| {
            host.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        })
        .filter(|host| {
            host.ends_with(".githubcopilot.com")
                || enterprise.is_some_and(|domain| {
                    *host == domain
                        || host
                            .strip_suffix(domain)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
        });
    if let Some(host) = from_token {
        return if let Some(suffix) = host.strip_prefix("proxy.") {
            format!("https://api.{suffix}")
        } else {
            format!("https://{host}")
        };
    }
    enterprise.map_or_else(
        || BASE.into(),
        |domain| format!("https://copilot-api.{domain}"),
    )
}

fn headers(mut request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    for (name, value) in HEADERS {
        request = request.header(name, value);
    }
    request
}

pub(super) struct Access {
    token: String,
    pub(super) base: String,
    models: Option<Vec<String>>,
}

impl Access {
    pub(super) fn allows(&self, model: &Value) -> bool {
        self.models
            .as_ref()
            .is_none_or(|models| models.iter().any(|id| model == id.as_str()))
    }

    pub(super) fn authenticate(
        &self,
        request: reqwest::RequestBuilder,
        body: &Value,
    ) -> reqwest::RequestBuilder {
        let messages = body["messages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let initiator = if messages
            .last()
            .is_some_and(|message| message["role"] != "user")
        {
            "agent"
        } else {
            "user"
        };
        let mut request = headers(request)
            .bearer_auth(&self.token)
            .header("X-Initiator", initiator)
            .header("Openai-Intent", "conversation-edits");
        if messages.iter().any(|message| {
            matches!(message["role"].as_str(), Some("user" | "tool"))
                && message["content"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|part| part["type"] == "image_url"))
        }) {
            request = request.header("Copilot-Vision-Request", "true");
        }
        request
    }
}

fn incomplete() -> Failure {
    upstream_failure(401, "native provider credentials are missing or incomplete")
}

fn access_token(value: &Value) -> Api<&str> {
    value
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or_else(incomplete)
}

fn available(credential: &Value) -> Option<Vec<String>> {
    credential["availableModelIds"]
        .as_array()?
        .iter()
        .map(|id| id.as_str().map(str::to_owned))
        .collect()
}

pub(super) async fn access(gateway: &Gateway, upstream: &Upstream) -> Api<Access> {
    if upstream.provider_credentials["type"] != "oauth" {
        let token = provider_key_from_env(upstream, &[KEY])?.to_owned();
        let base = upstream.base_url.trim().trim_end_matches('/');
        return Ok(Access {
            token,
            base: if base.is_empty() {
                BASE.into()
            } else {
                base.to_owned()
            },
            models: None,
        });
    }
    let lock = auth_lock(scope(upstream));
    let _guard = lock.lock().await;
    let file = CredentialFile::new(credential_path(gateway, upstream));
    let unavailable = || Failure::new(503, "provider credential store unavailable");
    let saved = file.read().map_err(|_| unavailable())?;
    let credential = if saved.is_null() {
        &upstream.provider_credentials
    } else {
        &saved
    };
    let enterprise = domain(&credential["enterpriseUrl"]);
    let now = chrono::Utc::now().timestamp_millis();
    if credential["expires"]
        .as_i64()
        .is_some_and(|expiry| expiry > now)
    {
        let token = access_token(&credential["access"])?;
        return Ok(Access {
            token: token.to_owned(),
            base: token_origin(token, enterprise.as_deref()),
            models: available(credential),
        });
    }

    let refresh = access_token(&credential["refresh"])?;
    let api_domain = enterprise.as_deref().unwrap_or("github.com");
    let token_url = format!("https://api.{api_domain}/copilot_internal/v2/token");
    let response = headers(gateway.client.get(token_url))
        .bearer_auth(refresh)
        .header("accept", "application/json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(transport)?;
    if !response.status().is_success() {
        return Err(upstream_failure(
            401,
            "native provider authorization requires renewal",
        ));
    }
    let value = read_json(response, 64 << 10).await?;
    let token = access_token(&value["token"])?;
    let expires = value["expires_at"]
        .as_i64()
        .ok_or_else(incomplete)?
        .saturating_mul(1000)
        .saturating_sub(300_000);
    let base = token_origin(token, enterprise.as_deref());
    let catalog = headers(gateway.client.get(format!("{base}/models")))
        .bearer_auth(token)
        .header("accept", "application/json")
        .header("X-GitHub-Api-Version", "2026-06-01")
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(transport)?;
    if !catalog.status().is_success() {
        return Err(upstream_failure(
            catalog.status().as_u16(),
            "native provider model discovery failed",
        ));
    }
    let catalog = read_json(catalog, 4 << 20).await?;
    let models = catalog_models(&catalog, base == BASE)?;
    let stored = json!({"type":"oauth","access":token,"refresh":refresh,"expires":expires,
        "enterpriseUrl":enterprise,"availableModelIds":models});
    file.write(&stored).map_err(|_| unavailable())?;
    Ok(Access {
        token: token.to_owned(),
        base,
        models: Some(models),
    })
}

fn transport(error: reqwest::Error) -> Failure {
    Failure::new(
        if error.is_timeout() { 504 } else { 502 },
        "native provider request failed",
    )
}

fn catalog_models(value: &Value, individual: bool) -> Api<Vec<String>> {
    let rows = value["data"]
        .as_array()
        .ok_or_else(|| Failure::new(502, "invalid native provider catalog"))?;
    let supported = rows
        .iter()
        .filter(|row| row["capabilities"]["supports"]["tool_calls"] != false);
    let picker: Vec<_> = supported
        .clone()
        .filter(|row| row["model_picker_enabled"] == true && row["policy"]["state"] != "disabled")
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect();
    if !individual || !picker.is_empty() {
        return Ok(picker);
    }
    Ok(supported
        .filter(|row| row["policy"]["state"] == "enabled")
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sends_copilot_session_headers_for_each_transport() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new().fallback(axum::routing::post(
            |headers: HeaderMap, uri: axum::http::Uri, axum::Json(wire): axum::Json<Value>| async move {
                assert_eq!(headers["authorization"],"Bearer fixture-token");
                assert_eq!(headers["openai-intent"],"conversation-edits");
                assert_eq!(headers["x-initiator"],"user");
                assert_eq!(headers["copilot-vision-request"],"true");
                let frames = match uri.path() {
                    "/chat/completions" => {
                        assert_eq!(wire["model"],"gemini-3.5-flash");
                        vec![
                            json!({"choices":[{"delta":{"content":"Copilot reply"}}]}),
                            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
                        ]
                    }
                    "/responses" => {
                        assert_eq!(wire["model"],"gpt-5.4");
                        vec![
                            json!({"type":"response.output_text.delta","delta":"Copilot reply"}),
                            json!({"type":"response.completed","response":{"status":"completed","output":[]}}),
                        ]
                    }
                    "/v1/messages" => {
                        assert_eq!(wire["model"],"claude-fable-5");
                        assert_eq!(headers["anthropic-version"],"2023-06-01");
                        vec![
                            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Copilot reply"}}),
                            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                        ]
                    }
                    path => panic!("unexpected Copilot transport: {path}"),
                };
                ([( "content-type", "text/event-stream")], frames.iter().map(|frame| format!("data: {frame}\n\n")).collect::<String>())
            }
        ));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let mut upstream = Upstream {
            provider: ID.into(),
            base_url: base,
            provider_credentials: json!({"env":{"COPILOT_GITHUB_TOKEN":"fixture-token"}}),
            ..Default::default()
        };
        let list = async |upstream: &Upstream| {
            let catalog: Value = response(&gateway, upstream, "models", json!({}))
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            catalog["models"].as_array().unwrap().len()
        };
        assert_eq!(list(&upstream).await, 34);
        for id in ["gemini-3.5-flash", "gpt-5.4", "claude-fable-5"] {
            for stream in [false, true] {
                let result = response(
                    &gateway,
                    &upstream,
                    "chat",
                    json!({"model":id,"stream":stream,
                        "messages":[{"role":"user","content":[{"type":"text","text":"Hi"},
                            {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]}]
                    }),
                )
                .await
                .unwrap();
                assert_eq!(result.status(), 200);
                let output = result.text().await.unwrap();
                assert!(output.contains("Copilot reply"));
                assert_eq!(output.contains("data: [DONE]"), stream);
            }
        }
        upstream.provider_credentials = json!({"type":"oauth","access":"fixture-oauth-token",
            "refresh":"fixture-refresh","expires":chrono::Utc::now().timestamp_millis()+3_600_000,
            "availableModelIds":["claude-fable-5","gpt-no-such-model"]});
        assert_eq!(list(&upstream).await, 1);
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_copilot_proxy_and_preserves_account_model_policy() {
        assert_eq!(
            token_origin("tid=1;proxy-ep=proxy.business.githubcopilot.com", None),
            "https://api.business.githubcopilot.com"
        );
        assert_eq!(
            token_origin("tid=1;proxy-ep=proxy.example.test", Some("example.test")),
            "https://api.example.test"
        );
        assert_eq!(
            token_origin("tid=1;proxy-ep=proxy.unrelated.test", Some("example.test")),
            "https://copilot-api.example.test"
        );
        let model = json!({"data":[
            {"id":"not-tools","model_picker_enabled":true,"capabilities":{"supports":{"tool_calls":false}}},
            {"id":"blocked","model_picker_enabled":true,"policy":{"state":"disabled"}},
            {"id":"enabled","model_picker_enabled":false,"policy":{"state":"enabled"}},
        ]});
        assert_eq!(catalog_models(&model, true).unwrap(), vec!["enabled"]);
        assert!(catalog_models(&model, false).unwrap().is_empty());
    }
}
