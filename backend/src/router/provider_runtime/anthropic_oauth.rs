use super::*;
use crate::provider_adapter::CredentialFile;

const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const TOOL_NAMES: &[&str] = &[
    "Read",
    "Write",
    "Edit",
    "Bash",
    "Grep",
    "Glob",
    "AskUserQuestion",
    "EnterPlanMode",
    "ExitPlanMode",
    "KillShell",
    "NotebookEdit",
    "Skill",
    "Task",
    "TaskOutput",
    "TodoWrite",
    "WebFetch",
    "WebSearch",
];

fn incomplete() -> Failure {
    upstream_failure(401, "native provider credentials are missing or incomplete")
}

fn token(value: &Value) -> Api<&str> {
    value
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or_else(incomplete)
}

pub(super) async fn access(gateway: &Gateway, upstream: &Upstream) -> Api<String> {
    refresh(gateway, upstream, TOKEN_URL).await
}

async fn refresh(gateway: &Gateway, upstream: &Upstream, token_url: &str) -> Api<String> {
    let lock = auth_lock(scope(upstream));
    let _guard = lock.lock().await;
    let file = CredentialFile::new(credential_path(gateway, upstream));
    let unavailable = || Failure::new(503, "provider credential store unavailable");
    let previous = file.read().map_err(|_| unavailable())?;
    let credential = if previous.is_null() {
        &upstream.provider_credentials
    } else {
        &previous
    };
    if credential["expires"]
        .as_i64()
        .is_some_and(|expiry| expiry > chrono::Utc::now().timestamp_millis())
    {
        return token(&credential["access"]).map(str::to_owned);
    }
    let refresh = token(&credential["refresh"])?;
    let response = gateway
        .client
        .post(token_url)
        .timeout(Duration::from_secs(30))
        .header("accept", "application/json")
        .json(&json!({"grant_type":"refresh_token","client_id":CLIENT_ID,"refresh_token":refresh}))
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 502 },
                "native provider credential refresh failed",
            )
        })?;
    let status = response.status();
    let result = read_json(response, 64 << 10).await;
    if status.as_u16() == 401
        || status.as_u16() == 403
        || result
            .as_ref()
            .is_ok_and(|value| value["error"] == "invalid_grant")
    {
        return Err(upstream_failure(
            401,
            "native provider authorization requires renewal",
        ));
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
    let seconds = result["expires_in"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .ok_or_else(incomplete)?;
    let expires = chrono::Utc::now()
        .timestamp_millis()
        .saturating_add(seconds.saturating_sub(300).max(1).saturating_mul(1000));
    file.write(&json!({"type":"oauth","access":access,"refresh":refresh,"expires":expires}))
        .map_err(|_| unavailable())?;
    Ok(access.to_owned())
}

pub(super) fn subscription_token(token: &str) -> bool {
    token.contains("sk-ant-oat")
}

pub(super) fn wire_body(body: &mut Value) {
    let mut system = body["system"].as_array().cloned().unwrap_or_default();
    system.insert(
        0,
        json!({"type":"text","text":"You are Claude Code, Anthropic's official CLI for Claude.",
        "cache_control":{"type":"ephemeral"}}),
    );
    body["system"] = json!(system);
    let canonicalize = |item: &mut Value| {
        let Some(name) = item["name"].as_str() else {
            return;
        };
        if let Some(canonical) = TOOL_NAMES
            .iter()
            .find(|canonical| canonical.eq_ignore_ascii_case(name))
        {
            item["name"] = json!(canonical);
        }
    };
    if let Some(tools) = body["tools"].as_array_mut() {
        for tool in tools {
            canonicalize(tool);
        }
    }
    if let Some(messages) = body["messages"].as_array_mut() {
        for block in messages
            .iter_mut()
            .filter_map(|message| message["content"].as_array_mut())
            .flatten()
        {
            if block["type"] == "tool_use" {
                canonicalize(block);
            }
        }
    }
}

pub(super) fn restore_tool_name(event: &mut Value, names: &[String]) {
    let block = &mut event["content_block"];
    if block["type"] == "tool_use"
        && let Some(name) = block["name"].as_str()
        && let Some(original) = names
            .iter()
            .find(|original| original.eq_ignore_ascii_case(name))
    {
        block["name"] = json!(original);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn refreshes_stored_credentials_once_and_preserves_the_rotation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/oauth/token", listener.local_addr().unwrap());
        let counter = Arc::new(AtomicUsize::new(0));
        let router=Router::new().route("/v1/oauth/token",axum::routing::post({
            let counter=counter.clone();
            move |axum::Json(body):axum::Json<Value>| {
                let counter=counter.clone();
                async move {
                    assert_eq!(body["refresh_token"],"old-refresh");
                    assert_eq!(body["grant_type"],"refresh_token");
                    assert_eq!(body["client_id"],CLIENT_ID);
                    counter.fetch_add(1,Ordering::Relaxed);
                    axum::Json(json!({"access_token":"sk-ant-oat-fixture","refresh_token":"new-refresh","expires_in":3600}))
                }
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {
            provider: "anthropic".into(),
            provider_credentials: json!({"type":"oauth","access":"expired","refresh":"old-refresh","expires":0}),
            ..Default::default()
        };
        let (first, second) = tokio::join!(
            refresh(&gateway, &upstream, &url),
            refresh(&gateway, &upstream, &url)
        );
        assert_eq!(first.unwrap(), "sk-ant-oat-fixture");
        assert_eq!(second.unwrap(), "sk-ant-oat-fixture");
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        let file = CredentialFile::new(credential_path(&gateway, &upstream));
        assert_eq!(file.read().unwrap()["refresh"], "new-refresh");
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preserves_requested_tool_names_on_the_gateway_side() {
        let mut wire = json!({"tools":[{"name":"websearch"},{"name":"lookup"}],
            "messages":[{"role":"assistant","content":[{"type":"tool_use","name":"read"}]}]});
        wire_body(&mut wire);
        assert_eq!(wire["tools"][0]["name"], "WebSearch");
        assert_eq!(wire["tools"][1]["name"], "lookup");
        assert_eq!(wire["messages"][0]["content"][0]["name"], "Read");
        let mut event = json!({"content_block":{"type":"tool_use","name":"WebSearch"}});
        restore_tool_name(&mut event, &["websearch".to_owned()]);
        assert_eq!(event["content_block"]["name"], "websearch");
    }
}
