//! Personal inference credentials. Secrets are returned once; only hashes persist.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;

pub(super) const AUTO_MODEL_KEY: &str = "auto/auto";

fn application_owner(owner: &str, source: &str) -> bool {
    if source == "modelinfer" { return owner == "com.ictrek.modelinfer"; }
    let owner = owner.strip_prefix("app:").unwrap_or(owner);
    matches!(source, "registered" | "api") && owner.strip_prefix("com.ictrek.").is_some_and(|id| {
        id.split('.').all(|part| !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
    })
}

pub(super) fn auto_access(g: &Gateway, id: &Identity) -> Api<()> {
    if id.vos_user || !id.service_app.is_empty() || id.admin && id.api_key_id.is_none() {
        return Ok(());
    }
    let store = g.api_keys.lock().unwrap();
    let protected = store.keys.iter().any(|key| key.active() && targets_auto(key.models.as_deref()));
    if !protected || id.api_key_id.is_some() && (id.key_models.is_none() || targets_auto(id.key_models.as_deref())) {
        return Ok(());
    }
    let status = if id.api_key_id.is_some() { 403 } else { id.auth_failure.unwrap_or(401) };
    Err(Failure::new(status, "Auto access requires a VOS account, personal Key, or Auto access Key"))
}

fn targets_auto(models: Option<&[String]>) -> bool {
    models.is_some_and(|models| models.iter().any(|model| model == AUTO_MODEL_KEY))
}

#[derive(Clone, Serialize, Deserialize)]
struct Key {
    id: String,
    owner: String,
    name: String,
    prefix: String,
    hash: String,
    #[serde(default)]
    models: Option<Vec<String>>,
    #[serde(default)]
    managed: bool,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}
impl Key {
    fn active(&self) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|at| at > Utc::now())
    }
    fn view(&self) -> Value {
        json!({"id":self.id,"name":self.name,"prefix":self.prefix,"created_at":self.created_at,
            "models":self.models,"expires_at":self.expires_at,"revoked_at":self.revoked_at,"active":self.active()})
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Store {
    keys: Vec<Key>,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    pub(super) authority: String,
    #[serde(skip)]
    pub(super) context: PathBuf,
}
impl Store {
    pub(super) fn open(state: &Path) -> anyhow::Result<Self> {
        let path = state.with_file_name("api-keys.json");
        let mut store: Self = if path.try_exists()? {
            serde_json::from_value(private_json(&path, 4 << 20)?)?
        } else { Self::default() };
        anyhow::ensure!(store.keys.len() <= 4096 && store.keys.iter().all(|k|
            !k.owner.is_empty() && k.hash.len() == 64 && k.hash.bytes().all(|c| c.is_ascii_hexdigit())),
            "invalid personal API key store");
        store.path = path;
        store.authority = auth::userinfo().and_then(|url| reqwest::Url::parse(&url).ok())
            .and_then(|url| url.join("/v1000/user/list").ok()).map(|url|url.to_string()).unwrap_or_default();
        store.context = PathBuf::from("/var/lib/vos-context/access-token");
        Ok(store)
    }
    fn save(&self) -> Api<()> {
        let persist = || -> anyhow::Result<()> {
            let parent = self.path.parent().ok_or_else(||anyhow::anyhow!("missing key directory"))?;
            std::fs::create_dir_all(parent)?;
            let temporary = parent.join(format!(".api-keys-{}.tmp", uuid::Uuid::new_v4()));
            let result = (|| -> anyhow::Result<()> {
                let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
                file.write_all(&serde_json::to_vec(self)?)?;
                file.sync_all()?;
                std::fs::rename(&temporary, &self.path)?;
                Ok(())
            })();
            if result.is_err() { let _ = std::fs::remove_file(&temporary); }
            result
        };
        persist().map_err(|_|Failure::new(500,"cannot persist API keys"))
    }
}

/// The VOS selector only exposes active, non-deleted accounts. It proves
/// membership by immutable ID, never administrative privileges.
async fn selector_owner(g: &Gateway, mut url: reqwest::Url, token: &str, owner: &str) -> Api<Identity> {
    let unavailable = || Failure::new(503, "VOS account verification failed");
    if owner.is_empty() || token.is_empty() { return Err(unavailable()); }
    url.set_path("/v1000/user/selector");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    for page in 1..=100 {
        url.query_pairs_mut().clear().append_pair("page_num", &page.to_string()).append_pair("page_size", "200");
        let result = tokio::time::timeout_at(deadline, async {
            let response = g.client.get(url.clone()).bearer_auth(token).send().await
                .map_err(|_| unavailable())?;
            if !response.status().is_success() { return Err(unavailable()); }
            read_json(response, 1 << 20).await.map_err(|_| unavailable())
        }).await.map_err(|_| unavailable())??;
        if result["code"] != 0 { return Err(unavailable()); }
        let rows = result["data"].as_array().ok_or_else(unavailable)?;
        if let Some(user) = rows.iter().find(|u| text(u,"id") == owner) {
            let username = text(user,"username");
            if username.is_empty() { return Err(unavailable()); }
            return Ok(Identity { owner:owner.into(), username:username.into(), ..Default::default() });
        }
        if rows.len() < 200 { return Err(Failure::new(401, "API key owner is unavailable")); }
    }
    Err(unavailable())
}

/// Resolve the owner's current enabled/deleted state and roles, never an expiring
/// token saved at creation time. The platform app context is supplied by VOS.
pub(super) async fn owner(g: &Gateway, owner: &str) -> Api<Identity> {
    lookup_owner(g, owner, None).await
}

// The selector confirms membership only. For interactive management, verify
// the current role against VOS with the same user's session, never a stored key.
async fn current_admin(g: &Gateway, identity: &Identity, headers: &HeaderMap) -> Api<bool> {
    if !identity.admin || !identity.vos_user || identity.api_key_id.is_some() { return Ok(false); }
    let session = crate::identity::bearer(headers)
        .or_else(|| headers.get("x-api-key")?.to_str().ok());
    Ok(lookup_owner(g, &identity.owner, session).await?.admin)
}

async fn restricted_owner(g: &Gateway, url: reqwest::Url, token: &str, owner: &str, session: Option<&str>) -> Api<Identity> {
    let mut identity = selector_owner(g, url.clone(), token, owner).await?;
    if let Some(session) = session {
        let endpoint = url.join("/v1000/user/check").map_err(|_| Failure::new(503, "invalid VOS authority"))?;
        let response = g.client.get(endpoint).bearer_auth(session).timeout(Duration::from_secs(5)).send().await
            .map_err(|_| Failure::new(503, "VOS identity service is unavailable"))?;
        if !response.status().is_success() { return Err(Failure::new(403, "VOS administrator verification failed")); }
        let value = read_json(response, 1 << 20).await.map_err(|_| Failure::new(503, "invalid VOS account response"))?;
        let data = value.get("data").unwrap_or(&value);
        identity.admin = crate::identity::administrator(&value)
            && data["id"].as_str().or(data["sub"].as_str()) == Some(owner);
    }
    Ok(identity)
}

async fn lookup_owner(g: &Gateway, owner: &str, session: Option<&str>) -> Api<Identity> {
    let (authority, context) = {let store=g.api_keys.lock().unwrap();(store.authority.clone(),store.context.clone())};
    let mut url = reqwest::Url::parse(&authority).map_err(|_|Failure::new(503,"VOS identity service is unavailable"))?;
    url.query_pairs_mut().append_pair("page_num","1").append_pair("page_size","2").append_pair("user_id",owner);
    let token = std::fs::read_to_string(context).map_err(|_|Failure::new(503,"VOS identity service is unavailable"))?;
    let response = g.client.get(url.clone()).bearer_auth(token.trim()).timeout(Duration::from_secs(5)).send().await
        .map_err(|_|Failure::new(503,"VOS identity service is unavailable"))?;
    if response.status().as_u16() == 403 { return restricted_owner(g,url,token.trim(),owner,session).await; }
    if !response.status().is_success() { return Err(Failure::new(503,"VOS identity service is unavailable")); }
    let result = read_json(response,1 << 20).await.map_err(|_|Failure::new(503,"invalid VOS account response"))?;
    if result["code"] == 10002 { return restricted_owner(g,url,token.trim(),owner,session).await; }
    if result["code"] != 0 { return Err(Failure::new(503,"VOS account verification failed")); }
    let rows=result["data"]["data"].as_array().ok_or_else(||Failure::new(503,"invalid VOS account response"))?;
    let user=rows.iter().find(|u|text(u,"id")==owner).ok_or_else(||Failure::new(401,"API key owner is unavailable"))?;
    if !(user["enable"]==1 || user["enable"]==true) || !(user["delete"]==0 || user["delete"]==false) {
        return Err(Failure::new(401,"API key owner is disabled or deleted"));
    }
    Ok(Identity {owner:owner.into(),username:text(user,"username").into(),email:text(user,"email").into(),
        admin:crate::identity::administrator(&json!({"code":0,"data":user})),..Default::default()})
}

fn secret() -> Api<String> {
    let mut random=[0u8;32];
    std::fs::File::open("/dev/urandom").and_then(|mut f|f.read_exact(&mut random))
        .map_err(|_|Failure::new(500,"cannot generate API key"))?;
    Ok(format!("vs-key-{}",random.iter().map(|b|format!("{b:02x}")).collect::<String>()))
}

/// Update model access credentials independently of the upstream's provider key.
/// Null revokes, true generates, a string sets a caller-supplied secret.
pub(super) fn configure_models(g: &Gateway, owner: &str, settings: Vec<(String,Value)>) -> Api<Value> {
    let mut store=g.api_keys.lock().unwrap();
    let mut next=store.clone();
    let mut output=vec![];
    for (model,value) in settings {
        let generated=value==true;
        let secret=if generated {Some(secret()?)} else if value.is_null() {None}
            else {Some(value.as_str().filter(|s|s.len()>=16 && s.len()<=512 && s.bytes().all(|c|c.is_ascii_graphic()))
                .ok_or_else(||Failure::new(422,"access_key must be null, true, or a 16..512 character secret"))?.to_owned())};
        let hash=secret.as_ref().map(|s|format!("{:x}",Sha256::digest(s)));
        if hash.as_ref().is_some_and(|hash|next.keys.iter().any(|k|safe_secret_eq(&k.hash,hash) && (k.owner!=owner || k.models.is_none() || k.managed || !k.active() || targets_auto(k.models.as_deref()) != (model == AUTO_MODEL_KEY)))) {
            return Err(Failure::new(409,"access key is already used or revoked; choose a new secret"));
        }
        // Keep the legacy registration/rotation slot separate from named keys.
        for key in &mut next.keys {
            if key.managed { continue; }
            if let Some(models)=&mut key.models {
                models.retain(|target|target!=&model);
                if models.is_empty() && key.revoked_at.is_none() {key.revoked_at=Some(Utc::now());}
            }
        }
        if let (Some(hash),Some(secret))=(hash,secret) {
            let existing=next.keys.iter_mut().find(|k|k.owner==owner && safe_secret_eq(&k.hash,&hash));
            let view=if let Some(key)=existing {
                key.models.as_mut().unwrap().push(model.clone());key.revoked_at=None;key.view()
            } else {
                if next.keys.len()>=4096 {return Err(Failure::new(409,"API key store is full"));}
                let key=Key {id:uuid::Uuid::new_v4().to_string(),owner:owner.into(),name:format!("Model: {model}"),prefix:if secret.starts_with("vs-key-") && secret.len()==71 {secret[..15].into()} else {format!("custom-{}",&hash[..8])},hash,
                    models:Some(vec![model.clone()]),managed:false,created_at:Utc::now(),expires_at:None,revoked_at:None};
                let view=key.view();next.keys.push(key);view
            };
            let mut row=json!({"model":model,"key":view});
            if generated {row["api_key"]=json!(secret);}
            output.push(row);
        } else {output.push(json!({"model":model,"key":null}));}
    }
    next.save()?;*store=next;
    Ok(json!({"model_access_keys":output}))
}

pub(super) async fn model_access(g: &Gateway, identity: &Identity, request: Request) -> Api<Response> {
    if !identity.vos_user || identity.api_key_id.is_some() {return Err(Failure::new(403,"model access key management requires a VOS account token"));}
    let method = request.method().clone();
    let headers = request.headers().clone();
    let payload: Value = match method.as_str() {
        "GET" | "DELETE" => {
            let axum::extract::Query(query) =
                axum::extract::Query::<std::collections::HashMap<String, String>>::try_from_uri(request.uri())
                    .map_err(|_| Failure::new(422, "invalid model key query"))?;
            json!(query)
        }
        "POST" | "PUT" => {
            let bytes = axum::body::to_bytes(request.into_body(), 8192).await
                .map_err(|_| Failure::new(413, "model key request too large"))?;
            serde_json::from_slice(&bytes).map_err(|_| Failure::new(422, "invalid model key request"))?
        }
        _ => return Err(Failure::new(405, "method not allowed")),
    };
    if text(&payload, "upstream_id") == "auto" && text(&payload, "model") == "auto" {
        if !current_admin(g, identity, &headers).await? {
            return Err(Failure::new(403, "Auto access key management requires a current VOS administrator"));
        }
        return Ok(model_key_response(manage_model(g, &identity.owner, AUTO_MODEL_KEY, method.as_str(), &payload)?));
    }
    let alias = text(&payload, "model");
    let upstream = text(&payload, "upstream_id");
    if image_catalog::upstream_for(alias) == Some(upstream) {
        if !current_admin(g, identity, &headers).await? {
            return Err(Failure::new(403, "deployment keys require a current VOS administrator"));
        }
        let placements = if upstream == voice_catalog::UPSTREAM {
            voice_catalog::models(g, identity, &headers).await
        } else {
            image_catalog::models(g, identity, &headers).await
        };
        let known = placements.iter().any(|row| row["qualified"] == alias);
        // Keep key revocation available for offline or removed deployments.
        if !known && !matches!(method.as_str(), "GET" | "DELETE") {
            return Err(Failure::new(404, "deployment model is unavailable"));
        }
        return Ok(model_key_response(manage_model(g, &identity.owner, alias, method.as_str(), &payload)?));
    }
    let target={
        let r=g.registry.lock().unwrap();
        let u=r.upstreams.get(text(&payload,"upstream_id")).ok_or_else(||Failure::new(404,"upstream not found"))?;
        if !(identity.admin || !u.owner.is_empty() && u.owner==identity.owner) {return Err(Failure::new(403,"only the owner or an administrator can set model access keys"));}
        let m=r.model_by_id(u,text(&payload,"model"),identity).ok_or_else(||Failure::new(404,"model not found"))?;
        // Application subjects have no user-directory row. Validate the
        // issuing VOS administrator for application-owned or built-in models.
        let administrator_owned = u.owner.is_empty() || application_owner(&u.owner, &u.source);
        let key_owner = if administrator_owned { &identity.owner } else { &u.owner };
        (key_owner.clone(), format!("{}/{}",u.id,m.id), u.owner.clone(), u.source.clone(), administrator_owned)
    };
    if target.4 {
        if !current_admin(g, identity, &headers).await? {
            return Err(Failure::new(403, "system model keys require a current VOS administrator"));
        }
    } else {
        owner(g, &target.0).await?;
    }
    let result={
        let r=g.registry.lock().unwrap();
        let u=r.upstreams.get(text(&payload,"upstream_id")).filter(|u|u.owner==target.2 && u.source==target.3)
            .ok_or_else(||Failure::new(409,"model ownership changed; refresh and retry"))?;
        let model = r.model_by_id(u, text(&payload, "model"), identity)
            .ok_or_else(|| Failure::new(404, "model not found"))?;
        if format!("{}/{}", u.id, model.id) != target.1 {
            return Err(Failure::new(409, "model changed; refresh and retry"));
        }
        manage_model(g, &target.0, &target.1, method.as_str(), &payload)?
    };
    Ok(model_key_response(result))
}

fn manage_model(g: &Gateway, owner: &str, model: &str, method: &str, payload: &Value) -> Api<Value> {
    if method == "PUT" {
        let value = payload.get("access_key").ok_or_else(|| Failure::new(422, "access_key is required"))?;
        return configure_models(g, owner, vec![(model.into(), value.clone())]);
    }
    let targets_model = |key: &Key| key.models.as_ref().is_some_and(|models| models.iter().any(|target| target == model));
    let mut store = g.api_keys.lock().unwrap();
    if method == "GET" {
        return Ok(json!({"keys": store.keys.iter().filter(|key| targets_model(key)).map(Key::view).collect::<Vec<_>>()}));
    }
    let mut next = store.clone();
    let result = if method == "DELETE" {
        let id = text(payload, "key_id");
        if id.is_empty() { return Err(Failure::new(422, "key_id is required")); }
        let key = next.keys.iter_mut().find(|key| key.id == id && targets_model(key))
            .ok_or_else(|| Failure::new(404, "model key not found"))?;
        // A legacy custom credential may be shared. Detach only this model.
        let models = key.models.as_mut().unwrap();
        if models.len() > 1 {
            models.retain(|target| target != model);
        } else if key.revoked_at.is_none() {
            key.revoked_at = Some(Utc::now());
        }
        json!({"key": key.view()})
    } else {
        let form: CreateModelKey = serde_json::from_value(payload.clone())
            .map_err(|_| Failure::new(422, "name and optional expires_in_days or access_key are required"))?;
        if !valid_name_and_expiry(&form.name, form.expires_in_days) {
            return Err(Failure::new(422, "invalid API key name or expiry"));
        }
        if next.keys.len() >= 4096 || next.keys.iter().filter(|key| targets_model(key) && key.active()).count() >= 32 {
            return Err(Failure::new(409, "model API key limit reached; revoke unused keys"));
        }
        let generated = form.access_key.is_none();
        let secret = match form.access_key { Some(value) => value, None => secret()? };
        if !(16..=512).contains(&secret.len()) || !secret.bytes().all(|c| c.is_ascii_graphic()) {
            return Err(Failure::new(422, "access_key must be a 16..512 character secret"));
        }
        let hash = format!("{:x}", Sha256::digest(&secret));
        if next.keys.iter().any(|key| safe_secret_eq(&key.hash, &hash)) {
            return Err(Failure::new(409, "access key is already used or revoked; choose a new secret"));
        }
        let key = Key {
            id: uuid::Uuid::new_v4().to_string(), owner: owner.into(), name: form.name.trim().into(),
            prefix: if generated { secret[..15].into() } else { format!("custom-{}", &hash[..8]) },
            hash, models: Some(vec![model.into()]), managed: true, created_at: Utc::now(), revoked_at: None,
            expires_at: expiration(form.expires_in_days),
        };
        let mut response = json!({"key":key.view()});
        if generated { response["api_key"] = json!(secret); }
        next.keys.push(key);
        response
    };
    next.save()?;
    *store = next;
    Ok(result)
}

#[derive(Deserialize)]
struct CreateModelKey {
    name: String,
    #[serde(default)]
    expires_in_days: u32,
    access_key: Option<String>,
}

fn valid_name_and_expiry(name: &str, days: u32) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control) && days <= 3650
}

fn expiration(days: u32) -> Option<DateTime<Utc>> {
    (days > 0).then(|| Utc::now() + chrono::Duration::days(days.into()))
}

fn model_key_response(result: Value) -> Response {
    let mut response = axum::Json(result).into_response();
    response.headers_mut().insert("cache-control", axum::http::HeaderValue::from_static("no-store"));
    response
}

pub(super) fn known(g: &Gateway, secret: &str) -> bool {
    let hash=format!("{:x}",Sha256::digest(secret));
    g.api_keys.lock().unwrap().keys.iter().any(|k|safe_secret_eq(&k.hash,&hash))
}
pub(super) async fn authenticate(g: &Gateway, secret: &str) -> Api<Identity> {
    if secret.len()>512 { return Err(Failure::new(401,"invalid API key")); }
    let hash=format!("{:x}",Sha256::digest(secret));
    let key={let store=g.api_keys.lock().unwrap();store.keys.iter().find(|k|k.active() && safe_secret_eq(&k.hash,&hash)).cloned()}
        .ok_or_else(||Failure::new(401,"invalid or revoked API key"))?;
    let mut identity=owner(g,&key.owner).await?;
    // Recheck after the platform call: revocation may race account verification.
    let current=g.api_keys.lock().unwrap().keys.iter().find(|k|k.id==key.id && k.active()).cloned()
        .ok_or_else(||Failure::new(401,"invalid or revoked API key"))?;
    if targets_auto(current.models.as_deref()) {
        if !identity.admin {
            return Err(Failure::new(401, "Auto access key owner is no longer a VOS administrator"));
        }
        identity.admin = false;
    }
    identity.api_key_id=Some(current.id);
    identity.key_models=current.models;
    Ok(identity)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    name: String,
    #[serde(default)]
    expires_in_days: u32,
}
pub(super) async fn handle(g: &Gateway, identity: &Identity, request: Request) -> Api<Response> {
    if !identity.vos_user || identity.api_key_id.is_some() {
        return Err(Failure::new(403,"API key management requires a VOS account token"));
    }
    let path=request.uri().path().to_owned();
    let method=request.method().clone();
    let result = if path=="/api/v1/api-keys" && method=="GET" {
        json!({"keys":g.api_keys.lock().unwrap().keys.iter().filter(|k|k.owner==identity.owner).map(Key::view).collect::<Vec<_>>()})
    } else if path=="/api/v1/api-keys" && method=="POST" {
        let bytes=axum::body::to_bytes(request.into_body(),4096).await.map_err(|_|Failure::new(413,"API key request too large"))?;
        let value:Create=serde_json::from_slice(&bytes).map_err(|_|Failure::new(422,"name and optional expires_in_days are required"))?;
        let name=value.name.trim();
        if !valid_name_and_expiry(name, value.expires_in_days) {
            return Err(Failure::new(422,"invalid API key name or expiry"));
        }
        owner(g,&identity.owner).await?;
        let secret=secret()?;
        let key=Key {id:uuid::Uuid::new_v4().to_string(),owner:identity.owner.clone(),name:name.into(),prefix:secret[..15].into(),
            hash:format!("{:x}",Sha256::digest(&secret)),models:None,managed:false,created_at:Utc::now(),revoked_at:None,
            expires_at:expiration(value.expires_in_days)};
        let mut store=g.api_keys.lock().unwrap();
        if store.keys.len()>=4096 || store.keys.iter().filter(|k|k.owner==identity.owner && k.models.is_none() && k.active()).count()>=32 {
            return Err(Failure::new(409,"API key limit reached; revoke unused keys"));
        }
        let mut next=store.clone();next.keys.push(key.clone());next.save()?;*store=next;
        json!({"api_key":secret,"key":key.view()})
    } else if method=="DELETE" {
        let id=path.strip_prefix("/api/v1/api-keys/").ok_or_else(||Failure::new(404,"API key not found"))?;
        let mut store=g.api_keys.lock().unwrap();let mut next=store.clone();
        let key=next.keys.iter_mut().find(|k|k.id==id && k.owner==identity.owner).ok_or_else(||Failure::new(404,"API key not found"))?;
        if key.revoked_at.is_none(){key.revoked_at=Some(Utc::now());}
        let value=key.view();next.save()?;*store=next;json!({"key":value})
    } else {return Err(Failure::new(405,"method not allowed"));};
    let mut response=axum::Json(result).into_response();
    response.headers_mut().insert("cache-control","no-store".parse().unwrap());
    Ok(response)
}
