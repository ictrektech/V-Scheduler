//! Native provider discovery, authentication, and inference behind the existing pi protocol.
mod anthropic;
mod anthropic_federation;
mod anthropic_oauth;
mod azure;
mod bedrock;
mod cloudflare;
mod codex;
mod copilot;
mod deepseek;
mod google;
mod kimi;
mod mistral;
mod native_stream;
mod opencode;
mod openai_compatible;
mod openai_responses;
mod radius;
mod responses_oauth;
mod tool_id;

pub(super) mod token_images;
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{OnceLock, Weak};

pub(crate) use bedrock::run_child as run_bedrock_provider;

pub(super) fn validate(provider: &str, credential: &Value) -> Api<()> {
    let ids: Vec<String> = serde_json::from_str(include_str!("../../../providers/catalog.json")).unwrap();
    if !ids.iter().any(|v| v == provider) { return Err(Failure::new(400,"unknown native provider")); }
    if !credential.is_null() && !credential.is_object() { return Err(Failure::new(400,"provider_credentials must be an object")); }
    if let Some(kind)=credential.get("type") {
        if !matches!(kind.as_str(),Some("api_key"|"oauth")) {return Err(Failure::new(400,"provider credential type must be api_key or oauth"));}
    }
    if credential["type"] == "oauth" && (!credential["access"].is_string() || !credential["refresh"].is_string() || !credential["expires"].is_number()) {
        return Err(Failure::new(400,"OAuth credentials require access, refresh and expires"));
    }
    if let Some(values)=credential.get("env") {
        if !values.is_object() || values.as_object().unwrap().values().any(|v|!v.is_string()) {return Err(Failure::new(400,"provider environment values must be strings"));}
    }
    Ok(())
}
fn scope(u: &Upstream) -> String {
    let raw=json!([u.owner,u.base_url,u.provider,u.api_key,u.provider_credentials]);
    format!("{:x}",Sha256::digest(serde_json::to_vec(&raw).unwrap()))
}
fn credential_path(g: &Gateway,u:&Upstream)->PathBuf {g.state_path.parent().unwrap_or(Path::new(".")).join("provider-auth").join(format!("{}.json",scope(u)))}
pub(super) fn forget(g: &Gateway,u:&Upstream) {
    let shared=g.registry.lock().unwrap().upstreams.values().any(|other|other.id!=u.id && scope(other)==scope(u));
    if !shared {
        anthropic_federation::forget(&scope(u));
        let _=std::fs::remove_file(credential_path(g,u));
    }
}
fn auth_lock(key:String)->Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String,Weak<tokio::sync::Mutex<()>>>>>=OnceLock::new();
    let mut locks=LOCKS.get_or_init(Default::default).lock().unwrap();
    locks.retain(|_,v|v.strong_count()>0);
    if let Some(lock)=locks.get(&key).and_then(Weak::upgrade){return lock;}
    let lock=Arc::new(tokio::sync::Mutex::new(()));locks.insert(key,Arc::downgrade(&lock));lock
}
fn provider_key(upstream: &Upstream) -> Api<&str> {
    upstream.provider_credentials["key"]
        .as_str()
        .or(Some(&upstream.api_key))
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            upstream_failure(401, "native provider credentials are missing or incomplete")
        })
}

fn credential_environment_supported(upstream: &Upstream, keys: &[&str]) -> bool {
    upstream.provider_credentials["env"].as_object().is_none_or(|values| {
        values.keys().all(|key| keys.contains(&key.as_str()))
    })
}

fn environment_value<'a>(upstream: &'a Upstream, key: &str) -> Option<&'a str> {
    upstream.provider_credentials["env"][key].as_str().filter(|value| !value.is_empty())
}

fn provider_key_from_env<'a>(upstream: &'a Upstream, keys: &[&str]) -> Api<&'a str> {
    provider_key(upstream).or_else(|error| {
        keys.iter().find_map(|key| environment_value(upstream, key)).ok_or(error)
    })
}

fn estimated_tokens(context: &Value) -> u64 {
    let length =
        |value: &Value| value.as_str().map_or(0, |text| text.encode_utf16().count()) as u64;
    context["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let count = if message["role"] == "system" {
                length(&message["content"])
            } else {
                message["content"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|block| match block["type"].as_str() {
                        Some("text") => length(&block["text"]),
                        Some("thinking") => length(&block["thinking"]),
                        Some("toolCall") => {
                            length(&block["name"])
                                + block["arguments"].to_string().encode_utf16().count() as u64
                        }
                        _ => 4_800,
                    })
                    .sum()
            };
            (count * 2).div_ceil(7)
        })
        .sum()
}

pub(super) async fn response(g:&Gateway,u:&Upstream,operation:&str,body:Value)->Api<reqwest::Response> {
    validate(&u.provider,&u.provider_credentials)?;
    if u.provider == "typesafe" {
        provider_key_from_env(u, &["TYPESAFE_API_KEY"])?;
        return if operation == "models" {
            Ok(native_stream::response(200, "application/json", r#"{"models":[],"catalog":true}"#))
        } else {
            Err(Failure::new(404, "model is absent from native provider catalog; use the TypeSafe protocol for classifiers"))
        };
    }
    if bedrock::supports(u) { return bedrock::call(u,operation,body).await; }
    if deepseek::supports(u) { return deepseek::call(g,u,operation,body).await; }
    if google::supports(u,operation,&body) { return google::call(g,u,operation,body).await; }
    if anthropic::supports(u,operation,&body) { return anthropic::call(g,u,operation,body).await; }
    if mistral::supports(u,operation,&body) { return mistral::call(g,u,operation,body).await; }
    if radius::supports(u) { return radius::call(g,u,operation,body).await; }
    if let Some(provider) = openai_compatible::provider(u, operation, &body) {
        return provider.call(g, u, operation, body).await;
    }
    if openai_responses::supports(u,operation,&body) {
        return openai_responses::call(g,u,operation,body).await;
    }
    if operation == "models" {
        if u.provider_credentials["type"] == "oauth" && u.provider_credentials["env"].is_null() {
            return Err(upstream_failure(401, "native provider OAuth credentials are unsupported or incomplete"));
        }
        return Err(Failure::new(400, "unsupported provider credential settings"));
    }
    let metadata = json!({"provider":u.provider,"id":body["model"]});
    crate::provider_adapter::context(&body,&metadata)
        .map_err(|error| Failure::new(400,&error))?;
    Err(Failure::new(404, "model or input is unsupported by this native provider connection"))
}

#[cfg(test)]
mod classifiers {
    use super::*;
    use std::collections::HashSet;

    #[tokio::test]
    async fn every_public_native_provider_resolves_discovery_without_a_worker() {
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let providers: Vec<String> = serde_json::from_str(include_str!("../../../providers/catalog.json")).unwrap();
        assert_eq!(providers.iter().collect::<HashSet<_>>().len(), providers.len());
        for provider in providers {
            let upstream = Upstream {provider:provider.clone(), ..Default::default()};
            let failure = response(&gateway,&upstream,"models",json!({})).await.unwrap_err();
            assert_eq!(failure.status, 401, "{provider}");
        }
        let qwen = Upstream {provider:"qwen-token-plan".into(),api_key:"fixture".into(),..Default::default()};
        let individual = Upstream {provider:"qwen-token-plan-individual".into(),api_key:"fixture".into(),..Default::default()};
        let catalog = models(&gateway,&qwen).await.unwrap();
        let individual = models(&gateway,&individual).await.unwrap();
        let ids: HashSet<_> = catalog.iter().map(|model| &model.id).collect();
        assert_eq!(catalog.len(), ids.len());
        assert!(individual.iter().all(|model| ids.contains(&model.id)));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn native_stream_closes_upstream_on_disconnect_and_redacts_http_failures() {
        use futures_util::StreamExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (disconnect, disconnected) = tokio::sync::oneshot::channel();
        let disconnect = Arc::new(Mutex::new(Some(disconnect)));
        struct NotifyDrop(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for NotifyDrop {
            fn drop(&mut self) {
                if let Some(reply) = self.0.take() {
                    let _ = reply.send(());
                }
            }
        }
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Router::new().route("/v1/chat/completions", axum::routing::post({
            let requests = requests.clone();
            move |headers:HeaderMap, axum::Json(input):axum::Json<Value>| {
                let requests = requests.clone();
                let disconnect = disconnect.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer fixture-native-secret");
                    requests.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
                    if let Ok(status) = text(&input["messages"][0]["content"][0],"text").parse::<u16>() {
                        return (axum::http::StatusCode::from_u16(status).unwrap(),
                            "never show fixture-native-secret").into_response();
                    }
                    let guard = NotifyDrop(disconnect.lock().unwrap().take());
                    let first = futures_util::stream::once(async {
                        Ok::<_,std::io::Error>(axum::body::Bytes::from_static(b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"started\"}}]}\n\n"))
                    });
                    let hold = futures_util::stream::unfold(guard, |guard| async move {
                        let reply = std::future::pending().await;
                        drop(guard);
                        reply
                    });
                    ([( "content-type","text/event-stream")],Body::from_stream(first.chain(hold))).into_response()
                }
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener,app).await.unwrap() });
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let upstream = Upstream {provider:"deepseek".into(),api_key:"fixture-native-secret".into(),
            base_url:format!("http://{address}/v1"),..Default::default()};
        let query = |prompt:&str| json!({"model":"deepseek-flash","messages":[{"role":"user","content":prompt}],"stream":true});
        for status in [401,429] {
            let reply = response(&gateway,&upstream,"chat",query(&status.to_string())).await.unwrap();
            assert_eq!(reply.status().as_u16(),status);
            assert!(!reply.text().await.unwrap().contains("fixture-native-secret"));
        }
        let reply = response(&gateway,&upstream,"chat",query("begin")).await.unwrap();
        assert_eq!(reply.status(),200);
        drop(reply);
        tokio::time::timeout(Duration::from_secs(3),disconnected).await.unwrap().unwrap();
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed),3);
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn typesafe_classifier_catalog_is_not_reported_as_chat() {
        let root = crate::router::tests::temp();
        let gateway = crate::router::tests::gateway(&root, Router::new());
        let mut upstream = Upstream { provider: "typesafe".into(), ..Default::default() };
        let missing = response(&gateway, &upstream, "models", json!({})).await.unwrap_err();
        assert_eq!(missing.status, 401);
        upstream.provider_credentials = json!({"env":{"TYPESAFE_API_KEY":"fixture"}});
        let catalog: Value = response(&gateway, &upstream, "models", json!({})).await.unwrap().json().await.unwrap();
        assert_eq!(catalog, json!({"models":[],"catalog":true}));
        let error = response(&gateway, &upstream, "chat", json!({"model":"jev-latest"})).await.unwrap_err();
        assert_eq!(error.status, 404);
        std::fs::remove_dir_all(root).unwrap();
    }
}
pub(super) fn upstream_failure(status:u16,message:&str)->Failure {
    let mut error=Failure::new(status,message);
    error.code=Some(match status {401|403=>"PROVIDER_AUTH_REQUIRED",429=>"PROVIDER_RATE_LIMITED",_=>"PROVIDER_ERROR"}.into());error
}
pub(super) async fn models(g:&Gateway,u:&Upstream)->Api<Vec<Model>> {
    let response=response(g,u,"models",json!({})).await?;
    if !response.status().is_success(){return Err(upstream_failure(response.status().as_u16(),"native provider discovery failed; verify credentials and configuration"));}
    let value=read_json(response,4<<20).await?;
    let mut rows:Vec<Model>=serde_json::from_value(value["models"].clone()).map_err(|_|Failure::new(502,"invalid native provider catalog"))?;
    models_dev::enrich_native(g,u,&mut rows);token_images::enrich(u,&mut rows);Ok(rows)
}
