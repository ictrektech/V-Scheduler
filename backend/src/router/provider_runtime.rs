//! Opt-in pi-ai boundary. One isolated child per operation keeps provider
//! credentials out of process arguments and prevents cross-owner SDK env reuse.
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
mod tool_id;

use super::*;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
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
    let lock=auth_lock(scope(u));let mut guard=Some(lock.lock().await);
    let worker=env("V_SCHEDULER_PROVIDER_RUNTIME","/opt/v-scheduler/providers/worker.mjs");
    let adapter = match std::env::var_os("V_SCHEDULER_ADAPTER_BINARY") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|_| Failure::new(503, "Rust provider adapter executable unavailable"))?,
    };
    let mut child=tokio::process::Command::new(env("V_SCHEDULER_PROVIDER_NODE","node"))
        .arg(worker).env_clear().env("PATH","/usr/local/bin:/usr/bin:/bin")
        .env("HOME","/nonexistent").env("NODE_ENV","production")
        .env("V_SCHEDULER_ADAPTER_BINARY", adapter)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()).kill_on_drop(true).spawn()
        .map_err(|_|Failure::new(503,"native provider runtime unavailable"))?;
    let input=json!({"operation":operation,"provider":u.provider,"base_url":u.base_url,
        "api_key":u.api_key,"credential":u.provider_credentials,"credential_path":credential_path(g,u),"body":body});
    let mut stdin=child.stdin.take().unwrap();
    stdin.write_all(&serde_json::to_vec(&input).unwrap()).await.map_err(|_|Failure::new(502,"native provider input failed"))?;
    drop(stdin);
    let mut reader=BufReader::new(child.stdout.take().unwrap());
    let header=tokio::time::timeout(Duration::from_secs(120),async {
        loop {
            let mut line=String::new();
            if reader.read_line(&mut line).await.map_err(|_|Failure::new(502,"native provider response failed"))?==0 {return Err(Failure::new(502,"native provider exited before response"));}
            let frame:Value=serde_json::from_str(&line).map_err(|_|Failure::new(502,"invalid native provider response"))?;
            if frame["ready"]==true {guard.take();continue;}
            return Ok(frame);
        }
    }).await.map_err(|_|Failure::new(504,"native provider response timed out"))??;
    drop(guard);
    let status=header["status"].as_u64().filter(|v|(100..=599).contains(v)).unwrap_or(502) as u16;
    let content_type=if header["content_type"]=="text/event-stream" {"text/event-stream"}else{"application/json"};
    let stream=futures_util::stream::unfold((reader,child),|(mut reader,mut child)|async move {
        let mut buffer=vec![0u8;16*1024];
        match reader.read(&mut buffer).await {
            Ok(0)=>{let _=child.wait().await;None},
            Ok(n)=>{buffer.truncate(n);Some((Ok::<_,std::io::Error>(buffer),(reader,child)))},
            Err(e)=>Some((Err(e),(reader,child))),
        }
    });
    let response=axum::http::Response::builder().status(status).header("content-type",content_type)
        .body(reqwest::Body::wrap_stream(stream)).unwrap();
    Ok(reqwest::Response::from(response))
}

#[cfg(test)]
mod classifiers {
    use super::*;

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
    models_dev::enrich_native(g,u,&mut rows);Ok(rows)
}
