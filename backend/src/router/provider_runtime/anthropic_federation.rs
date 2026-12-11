use super::*;
use tokio::io::AsyncReadExt;

pub(super) const ENV: &[&str] = &[
    "ANTHROPIC_FEDERATION_RULE_ID",
    "ANTHROPIC_ORGANIZATION_ID",
    "ANTHROPIC_IDENTITY_TOKEN_FILE",
    "ANTHROPIC_SERVICE_ACCOUNT_ID",
    "ANTHROPIC_WORKSPACE_ID",
];

const MAX_ASSERTION_BYTES: u64 = 16 * 1024;
const REFRESH_MARGIN: Duration = Duration::from_secs(30);

pub(super) struct Federation<'a> {
    rule: &'a str,
    organization: &'a str,
    token_file: &'a str,
    account: Option<&'a str>,
    workspace: Option<&'a str>,
}

type TokenCache = HashMap<String, (String, tokio::time::Instant)>;

fn cache() -> &'static Mutex<TokenCache> {
    static TOKENS: OnceLock<Mutex<TokenCache>> = OnceLock::new();
    TOKENS.get_or_init(Default::default)
}

pub(super) fn forget(key: &str) {
    cache().lock().unwrap().remove(key);
}

fn identity_error() -> Failure {
    upstream_failure(
        401,
        "Anthropic workload identity token is unavailable or invalid",
    )
}

impl<'a> Federation<'a> {
    pub(super) fn configured(upstream: &'a Upstream) -> Option<Self> {
        let value = |key| environment_value(upstream, key);
        Some(Self {
            rule: value(ENV[0])?,
            organization: value(ENV[1])?,
            token_file: value(ENV[2])?,
            account: value(ENV[3]),
            workspace: value(ENV[4]),
        })
    }

    async fn assertion(&self) -> Api<String> {
        let path = Path::new(self.token_file);
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|_| identity_error())?;
        if !metadata.is_file() || metadata.len() > MAX_ASSERTION_BYTES {
            return Err(identity_error());
        }
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| identity_error())?;
        let mut raw = String::new();
        file.take(MAX_ASSERTION_BYTES + 1)
            .read_to_string(&mut raw)
            .await
            .map_err(|_| identity_error())?;
        let assertion = raw.trim();
        let parts: Vec<_> = assertion.split('.').collect();
        if assertion.len() as u64 > MAX_ASSERTION_BYTES
            || parts.len() != 3
            || !parts.iter().all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
            })
        {
            return Err(identity_error());
        }
        Ok(assertion.to_owned())
    }

    pub(super) async fn access(
        &self,
        gateway: &Gateway,
        upstream: &Upstream,
        base: &str,
    ) -> Api<String> {
        let url = reqwest::Url::parse(base)
            .map_err(|_| Failure::new(400, "invalid Anthropic token endpoint"))?;
        if url.scheme() != "https"
            && !(url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
        {
            return Err(Failure::new(400, "Anthropic token endpoint requires HTTPS"));
        }

        let key = scope(upstream);
        let lock = auth_lock(key.clone());
        let _guard = lock.lock().await;
        {
            let mut entries = cache().lock().unwrap();
            let now = tokio::time::Instant::now();
            entries.retain(|_, (_, expiry)| *expiry > now);
            if let Some((access, expiry)) = entries.get(&key)
                && expiry.saturating_duration_since(now) > REFRESH_MARGIN
            {
                return Ok(access.clone());
            }
        }

        let mut body = json!({
            "grant_type":"urn:ietf:params:oauth:grant-type:jwt-bearer",
            "assertion":self.assertion().await?,
            "federation_rule_id":self.rule,
            "organization_id":self.organization,
        });
        if let Some(account) = self.account {
            body["service_account_id"] = json!(account);
        }
        if let Some(workspace) = self.workspace {
            body["workspace_id"] = json!(workspace);
        }
        let response = gateway
            .client
            .post(format!("{}/v1/oauth/token", base.trim_end_matches('/')))
            .header(
                "anthropic-beta",
                "oauth-2025-04-20,oidc-federation-2026-04-01",
            )
            .timeout(Duration::from_secs(30))
            .json(&body)
            .send()
            .await
            .map_err(|error| {
                Failure::new(
                    if error.is_timeout() { 504 } else { 502 },
                    "Anthropic workload identity exchange failed",
                )
            })?;
        if !response.status().is_success() {
            return Err(upstream_failure(
                response.status().as_u16(),
                "Anthropic workload identity exchange failed",
            ));
        }
        let result = read_json(response, 64 << 10).await?;
        let invalid = || {
            Failure::new(
                502,
                "Anthropic workload identity exchange returned an invalid token",
            )
        };
        let token = result["access_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .ok_or_else(invalid)?;
        if result["token_type"]
            .as_str()
            .is_some_and(|kind| !kind.eq_ignore_ascii_case("bearer"))
        {
            return Err(invalid());
        }
        let lifetime = result["expires_in"]
            .as_u64()
            .filter(|lifetime| *lifetime > 0)
            .ok_or_else(invalid)?;
        let expiry = (tokio::time::Instant::now())
            .checked_add(Duration::from_secs(lifetime))
            .ok_or_else(invalid)?;
        cache()
            .lock()
            .unwrap()
            .insert(key, (token.to_owned(), expiry));
        Ok(token.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn exchanges_the_scoped_workload_jwt_and_reuses_only_its_unexpired_token() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let exchanges = Arc::new(AtomicUsize::new(0));
        let fixture = Router::new()
            .route("/v1/oauth/token", axum::routing::post({
                let exchanges = exchanges.clone();
                move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
                    let exchanges = exchanges.clone();
                    async move {
                        assert_eq!(headers["anthropic-beta"], "oauth-2025-04-20,oidc-federation-2026-04-01");
                        assert_eq!(body["grant_type"], "urn:ietf:params:oauth:grant-type:jwt-bearer");
                        assert_eq!(body["federation_rule_id"], "fdrl_fixture");
                        assert_eq!(body["organization_id"], "fixture-org");
                        assert_eq!(body["service_account_id"], "svac_fixture");
                        assert_eq!(body["workspace_id"], "wrkspc_fixture");
                        let n = exchanges.fetch_add(1, Ordering::Relaxed);
                        assert_eq!(body["assertion"], if n == 0 { "one.two.three" } else { "four.five.six" });
                        axum::Json(json!({"access_token":format!("issued-{n}"),"token_type":"Bearer","expires_in":900}))
                    }
                }
            }))
            .route("/v1/messages", axum::routing::post(|headers: HeaderMap| async move {
                let auth = headers["authorization"].to_str().unwrap();
                assert!(matches!(auth, "Bearer issued-0" | "Bearer issued-1"));
                assert_eq!(headers["anthropic-beta"], "oauth-2025-04-20");
                assert!(!headers.contains_key("x-api-key"));
                let frames = [
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Federated reply"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ];
                ([("content-type","text/event-stream")], frames.iter().map(|frame|
                    format!("data: {frame}\n\n")).collect::<String>())
            }));
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let file = root.join("workload-token");
        std::fs::write(&file, "one.two.three\n").unwrap();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: "anthropic".into(),
            base_url: base,
            provider_credentials: json!({"env":{
                "ANTHROPIC_FEDERATION_RULE_ID":"fdrl_fixture",
                "ANTHROPIC_ORGANIZATION_ID":"fixture-org",
                "ANTHROPIC_IDENTITY_TOKEN_FILE":file,
                "ANTHROPIC_SERVICE_ACCOUNT_ID":"svac_fixture",
                "ANTHROPIC_WORKSPACE_ID":"wrkspc_fixture"
            }}),
            ..Default::default()
        };
        let body = json!({"model":"claude-haiku-4-5","messages":[{"role":"user","content":"Hi"}]});
        let chat = |stream| {
            let mut body = body.clone();
            body["stream"] = json!(stream);
            response(&gateway, &upstream, "chat", body)
        };
        let (plain, streamed) = tokio::join!(chat(false), chat(true));
        for result in [plain, streamed] {
            let result = result.unwrap();
            assert_eq!(result.status(), 200);
            assert!(result.text().await.unwrap().contains("Federated reply"));
        }
        assert_eq!(exchanges.load(Ordering::Relaxed), 1);
        std::fs::write(&file, "four.five.six").unwrap();
        forget(&scope(&upstream));
        assert_eq!(chat(false).await.unwrap().status(), 200);
        assert_eq!(exchanges.load(Ordering::Relaxed), 2);
        forget(&scope(&upstream));
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
