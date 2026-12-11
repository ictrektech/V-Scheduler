use super::*;
use crate::provider_adapter::CredentialFile;

pub(super) const ID: &str = "kimi-coding";
pub(super) const ENV: &[&str] = &["KIMI_API_KEY", "KIMI_CODE_OAUTH_HOST", "KIMI_OAUTH_HOST"];
const DEFAULT_ORIGIN: &str = "https://auth.kimi.com";
const CLIENT: &str = "17e5f671-d194-4dfb-9706-5516cb48c098";

fn incomplete() -> Failure {
    upstream_failure(401, "native provider credentials are missing or incomplete")
}

fn token(value: &Value) -> Api<&str> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or_else(incomplete)
}

pub(super) async fn access(gateway: &Gateway, upstream: &Upstream) -> Api<String> {
    let lock = auth_lock(scope(upstream));
    let _guard = lock.lock().await;
    let file = CredentialFile::new(credential_path(gateway, upstream));
    let unavailable = || Failure::new(503, "provider credential store unavailable");
    let stored = file.read().map_err(|_| unavailable())?;
    let credential = if stored.is_null() {
        &upstream.provider_credentials
    } else {
        &stored
    };
    if credential["expires"]
        .as_i64()
        .is_some_and(|expiry| expiry > chrono::Utc::now().timestamp_millis())
    {
        return token(&credential["access"]).map(str::to_owned);
    }

    let previous = token(&credential["refresh"])?;
    let origin = environment_value(upstream, ENV[1])
        .or_else(|| environment_value(upstream, ENV[2]))
        .unwrap_or(DEFAULT_ORIGIN);
    let url = format!("{}/api/oauth/token", origin.trim_end_matches('/'));
    for delay in [0, 1, 2, 4] {
        tokio::time::sleep(Duration::from_secs(delay)).await;
        let response = gateway
            .client
            .post(&url)
            .timeout(Duration::from_secs(30))
            .header("accept", "application/json")
            .form(&[
                ("client_id", CLIENT),
                ("grant_type", "refresh_token"),
                ("refresh_token", previous),
            ])
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(_) if delay < 4 => continue,
            Err(error) => {
                return Err(Failure::new(
                    if error.is_timeout() { 504 } else { 502 },
                    "native provider credential refresh failed",
                ));
            }
        };
        let status = response.status();
        let result = read_json(response, 64 << 10).await;
        if matches!(status.as_u16(), 401 | 403)
            || result
                .as_ref()
                .is_ok_and(|value| value["error"] == "invalid_grant")
        {
            return Err(upstream_failure(
                401,
                "native provider authorization requires renewal",
            ));
        }
        if (status.as_u16() == 429 || status.is_server_error()) && delay < 4 {
            continue;
        }
        if !status.is_success() {
            return Err(upstream_failure(
                status.as_u16(),
                "native provider credential refresh failed",
            ));
        }
        let result = result?;
        let access = token(&result["access_token"])?;
        let refresh = token(&result["refresh_token"])?;
        let lifespan = result["expires_in"]
            .as_i64()
            .filter(|seconds| *seconds > 0)
            .ok_or_else(incomplete)?;
        let expires = chrono::Utc::now()
            .timestamp_millis()
            .saturating_add(lifespan.saturating_mul(1000));
        file.write(&json!({"type":"oauth","access":access,"refresh":refresh,"expires":expires}))
            .map_err(|_| unavailable())?;
        return Ok(access.to_owned());
    }
    unreachable!("refresh loop returns on the last attempt");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn kimi_oauth_refreshes_in_its_configured_scope_and_uses_the_new_messages_key() {
        let counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fixture=Router::new()
            .route("/api/oauth/token",axum::routing::post({
                let counter=counter.clone();
                move |axum::Form(form):axum::Form<HashMap<String,String>>| {
                    let counter=counter.clone();
                    async move {
                        assert_eq!(form["client_id"],CLIENT);
                        assert_eq!(form["grant_type"],"refresh_token");
                        assert_eq!(form["refresh_token"],"fixture-refresh");
                        let attempt=counter.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
                        if attempt==0 {
                            return (StatusCode::TOO_MANY_REQUESTS,axum::Json(json!({"error":"overloaded"})));
                        }
                        (StatusCode::OK,axum::Json(json!({"access_token":"replacement",
                            "refresh_token":"rotated","expires_in":3600})))
                    }
                }
            }))
            .route("/v1/messages",axum::routing::post(|headers:HeaderMap,axum::Json(body):axum::Json<Value>|async move {
                assert_eq!(headers["x-api-key"],"replacement");
                assert_eq!(body["model"],"k3");
                let frames=[
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Kimi reply"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}})
                ];
                ([( "content-type","text/event-stream")],frames.iter().map(|frame|format!("data: {frame}\n\n")).collect::<String>())
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: ID.into(),
            base_url: base.clone(),
            provider_credentials: json!({"type":"oauth",
                "access":"expired","refresh":"fixture-refresh","expires":0,"env":{"KIMI_CODE_OAUTH_HOST":base}}),
            ..Default::default()
        };
        let request =
            json!({"model":"k3","messages":[{"role":"user","content":"Hi"}],"stream":false});
        for stream in [true, false] {
            let mut body = request.clone();
            body["stream"] = json!(stream);
            let result = response(&gateway, &upstream, "chat", body).await.unwrap();
            assert_eq!(result.status(), 200);
            let output = result.text().await.unwrap();
            assert!(output.contains("Kimi reply"));
            assert_eq!(output.contains("data: [DONE]"), stream);
        }
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 2);
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
