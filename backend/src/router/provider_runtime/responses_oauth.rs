use super::*;
use crate::provider_adapter::CredentialFile;

const DIRECT_SCOPE: &str = "chatgpt.tokens.use.direct";
const OPENAI_RESOURCE: &str = "https://api.openai.com/v1";
const XAI_CLIENT: &str = "b1a00492-073a-47ea-816f-4c329264a828";

#[derive(Clone, Copy)]
pub(super) enum Provider {
    OpenAi,
    Xai,
    Meta,
}

impl Provider {
    pub(super) fn for_upstream(upstream: &Upstream) -> Option<Self> {
        if upstream.provider_credentials["type"] != "oauth" {
            return None;
        }
        match upstream.provider.as_str() {
            "openai" => Some(Self::OpenAi),
            "xai" => Some(Self::Xai),
            "meta" => Some(Self::Meta),
            _ => None,
        }
    }

    pub(super) async fn access(self, gateway: &Gateway, upstream: &Upstream) -> Api<String> {
        let url = match self {
            Self::OpenAi => "https://auth.openai.com/api/accounts/oauth/token",
            Self::Xai => "https://auth.x.ai/oauth2/token",
            Self::Meta => "https://api.meta.ai/muse-code/key",
        };
        self.access_at(gateway, upstream, url).await
    }

    async fn access_at(self, gateway: &Gateway, upstream: &Upstream, url: &str) -> Api<String> {
        let lock = auth_lock(scope(upstream));
        let _guard = lock.lock().await;
        let file = CredentialFile::new(credential_path(gateway, upstream));
        let storage = || Failure::new(503, "provider credential store unavailable");
        let saved = file.read().map_err(|_| storage())?;
        let mut credential = if saved.is_null() {
            upstream.provider_credentials.clone()
        } else {
            saved
        };
        let now = Utc::now().timestamp_millis();
        if credential["expires"]
            .as_i64()
            .is_some_and(|expires| expires > now)
        {
            return token(&credential["access"]).map(str::to_owned);
        }
        let refresh = token(&credential["refresh"])?;
        let request = gateway
            .client
            .post(url)
            .timeout(Duration::from_secs(30))
            .header("accept", "application/json");
        let request = match self {
            Self::OpenAi => request.form(&[
                ("grant_type", "refresh_token"),
                ("client_id", token(&credential["clientId"])?),
                ("refresh_token", refresh),
                ("resource", OPENAI_RESOURCE),
            ]),
            Self::Xai => request.form(&[
                ("grant_type", "refresh_token"),
                ("client_id", XAI_CLIENT),
                ("refresh_token", refresh),
            ]),
            Self::Meta => request
                .header("x-api-version", "1.0.0")
                .bearer_auth(refresh)
                .json(&json!({})),
        };
        let response = request.send().await.map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider credential refresh failed",
            )
        })?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            return Err(upstream_failure(
                if matches!(status, 400 | 401 | 403) {
                    401
                } else if status == 429 {
                    429
                } else {
                    502
                },
                "native provider authorization refresh failed",
            ));
        }
        let reply = read_json(response, 64 << 10).await?;
        let (access, rotated, lifetime_ms) = match self {
            Self::OpenAi => {
                let scopes = token(&reply["scope"])?
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>();
                if !scopes.contains(&DIRECT_SCOPE) {
                    return Err(incomplete());
                }
                let access = token(&reply["access_token"])?;
                let rotated = token(&reply["refresh_token"])?;
                let duration = expiry_seconds(&reply["expires_in"])?;
                credential["scopes"] = json!(scopes);
                (access, rotated.to_owned(), duration.saturating_sub(180_000))
            }
            Self::Xai => {
                let rotated = reply
                    .get("refresh_token")
                    .map(token)
                    .transpose()?
                    .unwrap_or(refresh);
                let duration = reply
                    .get("expires_in")
                    .map(expiry_seconds)
                    .transpose()?
                    .unwrap_or(3_600_000);
                (
                    token(&reply["access_token"])?,
                    rotated.to_owned(),
                    duration.saturating_sub(300_000),
                )
            }
            Self::Meta => (token(&reply["api_key"])?, refresh.to_owned(), 86_400_000),
        };
        credential["access"] = json!(access);
        credential["refresh"] = json!(rotated);
        credential["expires"] = json!(Utc::now().timestamp_millis().saturating_add(lifetime_ms));
        file.write(&credential).map_err(|_| storage())?;
        Ok(access.to_owned())
    }
}

fn incomplete() -> Failure {
    upstream_failure(
        401,
        "native provider OAuth credentials are missing or incomplete",
    )
}

fn token(value: &Value) -> Api<&str> {
    value
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(incomplete)
}

fn expiry_seconds(value: &Value) -> Api<i64> {
    value
        .as_f64()
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| (seconds * 1000.0) as i64)
        .ok_or_else(incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Form, Json, routing::post};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn refreshes_openai_xai_and_meta_once_in_each_saved_credential_scope() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fixture = Router::new()
            .route(
                "/openai",
                post({
                    let calls = calls.clone();
                    move |Form(form): Form<HashMap<String, String>>| {
                        let calls = calls.clone();
                        async move {
                            calls.fetch_add(1, Ordering::Relaxed);
                            assert_eq!(form["client_id"], "issued-client");
                            assert_eq!(form["refresh_token"], "openai-refresh");
                            assert_eq!(form["resource"], OPENAI_RESOURCE);
                            Json(
                                json!({"access_token":"openai-token","refresh_token":"rotated",
                        "scope":"openid chatgpt.tokens.use.direct","expires_in":3600}),
                            )
                        }
                    }
                }),
            )
            .route(
                "/xai",
                post(|Form(form): Form<HashMap<String, String>>| async move {
                    assert_eq!(form["client_id"], XAI_CLIENT);
                    assert_eq!(form["refresh_token"], "xai-refresh");
                    Json(json!({"access_token":"xai-token"}))
                }),
            )
            .route(
                "/meta",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(headers["authorization"], "Bearer meta-refresh");
                    assert_eq!(headers["x-api-version"], "1.0.0");
                    assert_eq!(body, json!({}));
                    Json(json!({"api_key":"meta-token"}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        for (name, rotated) in [
            ("openai", "rotated"),
            ("xai", "xai-refresh"),
            ("meta", "meta-refresh"),
        ] {
            let source = Upstream {
                provider: name.into(),
                owner: "fixture".into(),
                provider_credentials: json!({
                    "type":"oauth","clientId":"issued-client","access":"expired","refresh":format!("{name}-refresh"),"expires":0
                }),
                ..Default::default()
            };
            let provider = Provider::for_upstream(&source).unwrap();
            let endpoint = format!("{url}/{name}");
            let (a, b) = tokio::join!(
                provider.access_at(&gateway, &source, &endpoint),
                provider.access_at(&gateway, &source, &endpoint)
            );
            assert_eq!(a.unwrap(), format!("{name}-token"));
            assert_eq!(b.unwrap(), format!("{name}-token"));
            let saved = CredentialFile::new(credential_path(&gateway, &source))
                .read()
                .unwrap();
            assert_eq!(saved["refresh"], rotated);
            assert!(saved["expires"].as_i64().unwrap() > Utc::now().timestamp_millis());
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
