use super::*;
use axum::http::{Method, header};
use serde::Deserialize;
use std::{collections::HashMap, sync::OnceLock, time::Instant};
use tokio::sync::Mutex as AsyncMutex;

pub(super) const PATH: &str = "/api/v1/browser-session";
const CLIENT_ID: &str = "com.ictrek.v-scheduler";
const COOKIE: &str = "v_scheduler_browser_session";
const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_SESSIONS: usize = 2048;

#[derive(Deserialize)]
struct RequestBody {
    prefix: String,
    subject: String,
    code: Option<String>,
    code_verifier: Option<String>,
    rejected_access_token: Option<String>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

struct Grant {
    access: String,
    refresh: String,
    refresh_at: Instant,
}

struct Session {
    subject: String,
    scope: String,
    expires: Instant,
    grant: AsyncMutex<Grant>,
}

fn sessions() -> &'static Mutex<HashMap<String, Arc<Session>>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, Arc<Session>>>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

fn origin(headers: &HeaderMap) -> Api<reqwest::Url> {
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        != Some("same-origin")
    {
        return Err(Failure::new(403, "Same-origin browser request required"));
    }
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| reqwest::Url::parse(value).ok())
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .ok_or_else(|| Failure::new(403, "HTTPS browser origin required"))
}

fn valid_prefix(prefix: &str) -> bool {
    prefix.len() <= 512
        && prefix.strip_prefix('/').is_some_and(|path| {
            path.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
            })
        })
}

fn cookie_id(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    let id = raw
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE).then_some(value))?;
    uuid::Uuid::parse_str(id)
        .ok()
        .map(|id| id.simple().to_string())
}

fn unauthorized() -> Failure {
    Failure::new(401, "Browser authorization required")
}

async fn token(g: &Gateway, fields: &[(&str, &str)]) -> Api<Tokens> {
    let url = auth::userinfo()
        .and_then(|url| reqwest::Url::parse(&url).ok())
        .and_then(|url| url.join("token").ok())
        .ok_or_else(|| Failure::new(503, "VOS OAuth service unavailable"))?;
    let response = g
        .client
        .post(url)
        .form(fields)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| Failure::new(503, "VOS OAuth service unavailable"))?;
    if response.status().is_client_error() {
        return Err(unauthorized());
    }
    if !response.status().is_success() {
        return Err(Failure::new(503, "VOS OAuth service unavailable"));
    }
    let bytes = read_limited(response, 64 * 1024).await?;
    serde_json::from_slice(&bytes).map_err(|_| Failure::new(503, "Invalid VOS OAuth response"))
}

async fn verify_subject(g: &Gateway, access: &str, subject: &str) -> Api<()> {
    let mut headers = HeaderMap::new();
    let value = format!("Bearer {access}")
        .parse()
        .map_err(|_| unauthorized())?;
    headers.insert(header::AUTHORIZATION, value);
    let identity = auth::identity(g, &headers, true).await?;
    if !identity.vos_user || identity.owner != subject {
        return Err(unauthorized());
    }
    Ok(())
}

fn refresh_at(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds.min(86_400).saturating_sub(45))
}

fn response(access: &str, refresh_at: Instant) -> Response {
    let mut response = axum::Json(json!({
        "access_token": access,
        "expires_in": refresh_at.saturating_duration_since(Instant::now()).as_secs(),
    }))
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

pub(super) async fn handle(g: &Gateway, request: Request) -> Api<Response> {
    if request.method() != Method::POST {
        return Err(Failure::new(405, "POST required"));
    }
    let origin = origin(request.headers())?;
    let previous = cookie_id(request.headers());
    let raw = axum::body::to_bytes(request.into_body(), 8192)
        .await
        .map_err(|_| Failure::new(400, "Invalid browser session request"))?;
    let body: RequestBody = serde_json::from_slice(&raw)
        .map_err(|_| Failure::new(400, "Invalid browser session request"))?;
    if !valid_prefix(&body.prefix) || body.subject.is_empty() || body.subject.len() > 256 {
        return Err(Failure::new(400, "Invalid browser session request"));
    }

    let scope = format!("{}/api/{CLIENT_ID}{PATH}", body.prefix);
    if let (Some(code), Some(verifier)) = (&body.code, &body.code_verifier) {
        let redirect = origin
            .join(&format!(
                "{}/app/{CLIENT_ID}/oauth-callback.html",
                body.prefix
            ))
            .map_err(|_| Failure::new(400, "Invalid callback path"))?;
        let tokens = token(
            g,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT_ID),
                ("redirect_uri", redirect.as_str()),
                ("code", code),
                ("code_verifier", verifier),
            ],
        )
        .await?;
        verify_subject(g, &tokens.access_token, &body.subject).await?;
        let refresh = tokens
            .refresh_token
            .filter(|token| !token.is_empty())
            .ok_or_else(unauthorized)?;
        let grant = Grant {
            access: tokens.access_token,
            refresh,
            refresh_at: refresh_at(tokens.expires_in),
        };
        let mut reply = response(&grant.access, grant.refresh_at);
        let id = uuid::Uuid::new_v4().simple().to_string();
        let cookie = format!(
            "{COOKIE}={id}; Path={scope}; Max-Age={}; HttpOnly; SameSite=Strict; Secure",
            LIFETIME.as_secs()
        );
        reply.headers_mut().insert(
            header::SET_COOKIE,
            cookie
                .parse()
                .map_err(|_| Failure::new(400, "Invalid session path"))?,
        );
        let mut active = sessions().lock().unwrap();
        active.retain(|_, session| session.expires > Instant::now());
        if let Some(old) = previous {
            active.remove(&old);
        }
        if active.len() >= MAX_SESSIONS {
            return Err(Failure::new(503, "Browser sessions are full"));
        }
        active.insert(
            id,
            Arc::new(Session {
                subject: body.subject,
                scope,
                expires: Instant::now() + LIFETIME,
                grant: AsyncMutex::new(grant),
            }),
        );
        return Ok(reply);
    }
    if body.code.is_some() || body.code_verifier.is_some() {
        return Err(Failure::new(400, "Incomplete authorization code grant"));
    }

    let id = previous.ok_or_else(unauthorized)?;
    let session = sessions()
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(unauthorized)?;
    if session.subject != body.subject
        || session.scope != scope
        || session.expires <= Instant::now()
    {
        return Err(unauthorized());
    }
    let mut grant = session.grant.lock().await;
    if grant.refresh_at <= Instant::now()
        || body.rejected_access_token.as_deref() == Some(grant.access.as_str())
    {
        let renewed = token(
            g,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", CLIENT_ID),
                ("refresh_token", &grant.refresh),
            ],
        )
        .await;
        let tokens = match renewed {
            Ok(tokens) => tokens,
            Err(error) => {
                if error.status == StatusCode::UNAUTHORIZED {
                    sessions().lock().unwrap().remove(&id);
                }
                return Err(error);
            }
        };
        verify_subject(g, &tokens.access_token, &body.subject).await?;
        grant.access = tokens.access_token;
        grant.refresh_at = refresh_at(tokens.expires_in);
        if let Some(refresh) = tokens.refresh_token.filter(|token| !token.is_empty()) {
            grant.refresh = refresh;
        }
    }
    Ok(response(&grant.access, grant.refresh_at))
}
