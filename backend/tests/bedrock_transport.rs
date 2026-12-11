//! Verify the Rust Bedrock subprocess sends scoped SigV4 requests.
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, Uri, Version},
    routing::post,
};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn bedrock_child_signs_http1_with_only_the_configured_aws_credentials() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().fallback(post(
        |headers: HeaderMap, uri: Uri, version: Version, Json(body): Json<Value>| async move {
            assert_eq!(version, Version::HTTP_11);
            assert!(uri.path().ends_with("/converse-stream"));
            let signed = headers["authorization"].to_str().unwrap();
            assert!(signed.starts_with("AWS4-HMAC-SHA256 Credential=scope-fixture-access/"));
            assert!(signed.contains("/us-east-1/bedrock/aws4_request"));
            assert_eq!(body["messages"][0]["content"][0]["text"], "fixture");
            (
                StatusCode::FORBIDDEN,
                [
                    ("content-type", "application/json"),
                    ("x-amzn-errortype", "AccessDeniedException"),
                ],
                r#"{"message":"untrusted fixture details"}"#,
            )
        },
    ));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_v-scheduler"))
        .arg("bedrock-provider")
        .env_clear()
        .env("AWS_ACCESS_KEY_ID", "scope-fixture-access")
        .env("AWS_SECRET_ACCESS_KEY", "scope-fixture-secret")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .env("AWS_BEDROCK_FORCE_HTTP1", "1")
        .env("AWS_REGION", "us-east-1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = json!({"model":"amazon.nova-lite-v1:0","base_url":format!("http://{address}"),
        "context":{"messages":[{"role":"user","content":[{"type":"text","text":"fixture"}]}]}});
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.to_string().as_bytes()).await.unwrap();
    drop(stdin);
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "403\n");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stderr.contains("scope-fixture-secret"));
    assert!(!stderr.contains("untrusted fixture details"));
    server.abort();
}
