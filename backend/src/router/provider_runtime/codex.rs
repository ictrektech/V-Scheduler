use super::*;
use crate::provider_adapter::CredentialFile;
use base64::{Engine, engine::general_purpose};

pub(super) const ID: &str = "openai-codex";
pub(super) const BASE: &str = "https://chatgpt.com/backend-api";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const CLIENT: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

pub(super) fn supports(upstream: &Upstream) -> bool {
    upstream.provider == ID
        && credential_environment_supported(upstream, &["PI_CACHE_RETENTION"])
}

pub(super) struct Access {
    token: String,
    account: String,
}

fn incomplete() -> Failure {
    upstream_failure(401, "native provider credentials are missing or incomplete")
}

impl Access {
    fn from_token(token: &Value) -> Api<Self> {
        let token = token
            .as_str()
            .filter(|token| !token.is_empty())
            .ok_or_else(incomplete)?;
        let mut fields = token.split('.');
        let (Some(_), Some(claims), Some(_), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(incomplete());
        };
        let bytes = general_purpose::URL_SAFE_NO_PAD
            .decode(claims)
            .or_else(|_| general_purpose::URL_SAFE.decode(claims))
            .map_err(|_| incomplete())?;
        let claims: Value = serde_json::from_slice(&bytes).map_err(|_| incomplete())?;
        let account = claims["https://api.openai.com/auth"]["chatgpt_account_id"]
            .as_str()
            .filter(|account| !account.is_empty())
            .ok_or_else(incomplete)?;
        Ok(Self {
            token: token.to_owned(),
            account: account.to_owned(),
        })
    }

    pub(super) fn request(
        &self,
        gateway: &Gateway,
        upstream: &Upstream,
    ) -> reqwest::RequestBuilder {
        gateway
            .client
            .post(endpoint(&upstream.base_url))
            .bearer_auth(&self.token)
            .header("chatgpt-account-id", &self.account)
            .header("originator", "pi")
            .header("OpenAI-Beta", "responses=experimental")
            .header("accept", "text/event-stream")
    }
}

fn endpoint(base: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let base = if base.is_empty() { BASE } else { base };
    if base.ends_with("/codex/responses") {
        base.into()
    } else if base.ends_with("/codex") {
        format!("{base}/responses")
    } else {
        format!("{base}/codex/responses")
    }
}

pub(super) async fn access(gateway: &Gateway, upstream: &Upstream) -> Api<Access> {
    if upstream.provider_credentials["type"] != "oauth" {
        return Err(incomplete());
    }
    refresh_access(gateway, upstream, TOKEN_URL).await
}

async fn refresh_access(gateway: &Gateway, upstream: &Upstream, token_url: &str) -> Api<Access> {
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
    let now = chrono::Utc::now().timestamp_millis();
    if credential["expires"]
        .as_i64()
        .is_some_and(|expiry| expiry > now)
    {
        return Access::from_token(&credential["access"]);
    }
    let refresh = credential["refresh"]
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or_else(incomplete)?;
    let response = gateway
        .client
        .post(token_url)
        .timeout(Duration::from_secs(30))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", CLIENT),
        ])
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider credential refresh failed",
            )
        })?;
    if !response.status().is_success() {
        return Err(upstream_failure(
            401,
            "native provider authorization requires renewal",
        ));
    }
    let result = read_json(response, 64 << 10).await?;
    let access = Access::from_token(&result["access_token"])?;
    let refresh = result["refresh_token"]
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or_else(incomplete)?;
    let lifespan = result["expires_in"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .ok_or_else(incomplete)?;
    let expires = chrono::Utc::now()
        .timestamp_millis()
        .saturating_add(lifespan.saturating_mul(1_000));
    let stored = json!({"type":"oauth","access":access.token,"refresh":refresh,"expires":expires,"accountId":access.account});
    file.write(&stored).map_err(|_| unavailable())?;
    Ok(access)
}

#[cfg(test)]
pub(super) fn fixture_token(account: &str) -> String {
    let claims = json!({"https://api.openai.com/auth":{"chatgpt_account_id":account}});
    format!(
        "stub.{}.signature",
        general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refreshes_one_time_codex_credentials_once_for_concurrent_requests() {
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fixture = Router::new().route(
            "/oauth/token",
            axum::routing::post({
                let requests = requests.clone();
                move |axum::Form(form): axum::Form<HashMap<String, String>>| {
                    let requests = requests.clone();
                    async move {
                        assert_eq!(form.get("grant_type").unwrap(), "refresh_token");
                        assert_eq!(form.get("refresh_token").unwrap(), "expired-refresh");
                        assert_eq!(form.get("client_id").unwrap(), CLIENT);
                        requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        axum::Json(json!({"access_token":fixture_token("refreshed-account"),
                        "refresh_token":"rotated-refresh","expires_in":3600}))
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/oauth/token", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: ID.into(),
            provider_credentials: json!({"type":"oauth","access":fixture_token("expired-account"),
                "refresh":"expired-refresh","expires":0}),
            ..Default::default()
        };
        let (one, two) = tokio::join!(
            refresh_access(&gateway, &upstream, &url),
            refresh_access(&gateway, &upstream, &url)
        );
        assert_eq!(one.unwrap().account, "refreshed-account");
        assert_eq!(two.unwrap().account, "refreshed-account");
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 1);
        let saved = CredentialFile::new(credential_path(&gateway, &upstream))
            .read()
            .unwrap();
        assert!(saved["refresh"] == "rotated-refresh");
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
