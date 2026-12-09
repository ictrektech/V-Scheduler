//! Model aliases for explicitly registered Image Studio deployments.
use super::*;
use sha2::{Digest, Sha256};

pub(super) const UPSTREAM: &str = "app-image-studio";
const API: &str = "http://image-studio-backend:5000/api/v1";
const KEY_PATH: &str = "scheduler/key-deployments";
const PREFIX: &str = "image-studio/";
const SEPARATOR: &str = "@deployment-";
pub(super) const JOBS: &str = "/v1/images/jobs/";

fn segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch))
}

pub(super) fn parse_alias(alias: &str) -> Option<(&str, &str)> {
    let (native, deployment) = alias.strip_prefix(PREFIX)?.rsplit_once(SEPARATOR)?;
    if !voice_catalog::valid_deployment_id(deployment)
        || !native.split('@').all(segment)
        || native.matches('@').count() > 1
    {
        return None;
    }
    Some((native, deployment))
}

pub(super) async fn models(g: &Gateway, identity: &Identity, headers: &HeaderMap) -> Vec<Value> {
    {
        let registry = g.registry.lock().unwrap();
        if !registry.upstreams.get(UPSTREAM).is_some_and(|upstream| {
            upstream.live()
                && upstream.visible(identity)
                && upstream.source == "image-studio"
                && upstream.base_url == "http://image-studio-backend:5000"
        }) {
            return Vec::new();
        }
    }
    let Ok(auth) = voice_catalog::upstream_authorization(identity, headers) else {
        return Vec::new();
    };
    let Ok(response) = g
        .client
        .get(format!("{API}/{KEY_PATH}/placements"))
        .header("authorization", auth)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(rows) = read_json(response, 1 << 20).await else {
        return Vec::new();
    };
    rows.as_array().into_iter().flatten().filter_map(|row| {
        let native = text(row, "model_id");
        let deployment = text(row, "deployment_id");
        let qualified = format!("{PREFIX}{native}{SEPARATOR}{deployment}");
        parse_alias(&qualified)?;
        if !voice_catalog::key_allows(identity, &qualified) {
            return None;
        }
        let endpoints = strings(&row["endpoints"]);
        if endpoints.is_empty() || endpoints.iter().any(|endpoint| !supports(&format!("/{endpoint}"))) {
            return None;
        }
        Some(json!({
            "id":native,"qualified":qualified,"name":qualified,"kind":row["model_kind"],
            "upstream_id":UPSTREAM,"upstream_name":"Image Studio","upstream_source":"image-studio",
            "upstream_kind":"local","model_prefix":"image-studio",
            "endpoints":endpoints,"capabilities":row["capabilities"],
            "execution_placement":{
                "deployment_id":deployment,"executor_id":row["executor_id"],"node_id":row["node_id"],
                "node_name":row["node_name"],"backend_id":UPSTREAM,
            }
        }))
    }).collect()
}

pub(super) fn upstream_for(alias: &str) -> Option<&'static str> {
    if voice_catalog::is_alias(alias) {
        Some(voice_catalog::UPSTREAM)
    } else {
        parse_alias(alias).map(|_| UPSTREAM)
    }
}

pub(super) fn deployment_only(identity: &Identity) -> bool {
    identity.key_models.as_ref().is_some_and(|scopes| {
        !scopes.is_empty() && scopes.iter().all(|scope| upstream_for(scope).is_some())
    })
}

fn key_subject(identity: &Identity, alias: &str) -> Api<String> {
    let key = identity.api_key_id.as_deref().ok_or_else(|| {
        Failure::new(
            401,
            "Image Studio job access requires a V-Scheduler API key",
        )
    })?;
    Ok(format!(
        "{:x}",
        Sha256::digest(format!("{key}:{alias}").as_bytes())
    ))
}

fn public_job(job: Value) -> Value {
    json!({
        "job_id":job["job_id"], "status":job["status"], "progress":job["progress"],
        "outputs":job["outputs"], "error":job["error"],
        "created_at":job["created_at"], "updated_at":job["updated_at"],
        "execution_placement": {
            "deployment_id":job["metadata"]["compute_deployment_id"],
            "executor_id":job["metadata"]["compute_executor_id"],
            "node_id":job["metadata"]["compute_node_id"],
            "scheduler_task_id":job["metadata"]["scheduler_task_id"],
        }
    })
}

pub(super) fn supports(path: &str) -> bool {
    matches!(
        path,
        "/images/generations" | "/images/edits" | "/videos/generations"
    )
}

pub(super) async fn generate(
    g: &Gateway,
    identity: &Identity,
    headers: &HeaderMap,
    alias: &str,
    path: &str,
    input: &Value,
    bytes: &[u8],
    parts: &[proxy::Part],
) -> Api<Response> {
    if !voice_catalog::key_allows(identity, alias) {
        return Err(Failure::new(403, "API key does not cover this deployment"));
    }
    if ["compute_deployment_id", "model_variant"]
        .iter()
        .any(|name| input.get(name).is_some() || parts.iter().any(|part| part.name == *name))
    {
        return Err(Failure::new(
            400,
            "the model alias already selects the deployment and model variant",
        ));
    }
    let (native, target) =
        parse_alias(alias).ok_or_else(|| Failure::new(400, "invalid Image Studio alias"))?;
    let placement = models(g, identity, headers)
        .await
        .into_iter()
        .find(|row| row["qualified"] == alias)
        .ok_or_else(|| Failure::new(404, "Image Studio deployment is unavailable"))?;
    if !strings(&placement["endpoints"])
        .iter()
        .any(|endpoint| path.strip_prefix('/') == Some(endpoint))
    {
        return Err(Failure::new(
            400,
            "deployment does not support the requested endpoint",
        ));
    }
    let (model, variant) = native.split_once('@').unwrap_or((native, ""));
    let mut payload =
        json!({"model_key":model,"model_variant":variant,"compute_deployment_id":target});
    let file = if parts.is_empty() {
        adapters::image_json_fields(&mut payload, input);
        None
    } else {
        adapters::image_multipart_fields(&mut payload, bytes, parts)?
    };
    if path == "/images/edits" && file.is_none() {
        return Err(Failure::new(400, "image edit requires an image file"));
    }
    if text(&payload, "prompt").trim().is_empty() {
        return Err(Failure::new(400, "prompt is required"));
    }
    if path == "/videos/generations" {
        payload["batch_count"] = json!(1);
    }
    let auth = voice_catalog::upstream_authorization(identity, headers)?;
    let subject = identity
        .api_key_id
        .as_ref()
        .map(|_| key_subject(identity, alias))
        .transpose()?;
    let post = |resource: &str| {
        let mut request = if let Some(subject) = &subject {
            g.client
                .post(format!("{API}/{KEY_PATH}/{resource}"))
                .header("x-vscheduler-key-subject", subject)
        } else {
            g.client.post(format!("{API}/{resource}"))
        };
        request = request.header("authorization", auth.clone());
        request
    };
    if subject.is_none() {
        let scheduling = queue::scheduling(headers, identity)?;
        if !scheduling.is_default() {
            payload["scheduling"] = json!(scheduling);
        }
    }
    if let Some(part) = file {
        let (body, mime) = adapters::form(&[(
            "file",
            bytes[part.start..part.end].to_vec(),
            Some("input.png".into()),
            Some("application/octet-stream".into()),
        )]);
        let response = post("inputs")
            .header("content-type", mime)
            .body(body)
            .send()
            .await
            .map_err(|_| Failure::new(502, "Image Studio input upload is unreachable"))?;
        let uploaded = receipt(response).await?;
        if text(&uploaded, "input_id").is_empty() {
            return Err(Failure::new(502, "Image Studio did not return an input ID"));
        }
        payload["init_input_id"] = uploaded["input_id"].clone();
    }
    let request = post("generate").json(&payload);
    let response = request
        .send()
        .await
        .map_err(|_| Failure::new(502, "Image Studio generation is unreachable"))?;
    let job = public_job(receipt(response).await?);
    if !valid_job(text(&job, "job_id")) {
        return Err(Failure::new(502, "Image Studio returned an invalid job ID"));
    }
    Ok((
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "id":job["job_id"],"model":alias,"status":job["status"],
            "object":"image_studio.generation.job","image_studio_job":job
        })),
    )
        .into_response())
}

async fn receipt(response: reqwest::Response) -> Api<Value> {
    let status = response.status();
    if !status.is_success() {
        return Err(Failure::new(
            status.as_u16(),
            "Image Studio rejected the request",
        ));
    }
    read_json(response, 1 << 20).await
}

fn valid_job(id: &str) -> bool {
    let Some(id) = id.strip_prefix("job_") else {
        return false;
    };
    let parts: Vec<_> = id.split('_').collect();
    matches!(parts.as_slice(), [date, time, suffix] if date.len()==8 && time.len()==6 && suffix.len()==8
        && date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit())
        && suffix.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

pub(super) async fn job(
    g: &Gateway,
    identity: &Identity,
    tail: &str,
    query: &str,
) -> Api<Response> {
    let alias = usage::url_query(query, "model")
        .filter(|value| parse_alias(value).is_some())
        .ok_or_else(|| {
            Failure::new(
                400,
                "the full Image Studio deployment alias is required in model",
            )
        })?;
    let subject = key_subject(identity, &alias)?;
    if !voice_catalog::key_allows(identity, &alias) {
        return Err(Failure::new(403, "API key does not cover this deployment"));
    }
    let (job, output) = tail
        .split_once('/')
        .map_or((tail, None), |(job, file)| (job, Some(file)));
    if !valid_job(job) || output.is_some_and(|file| !segment(file)) {
        return Err(Failure::new(404, "Image Studio job or output not found"));
    }
    let response = g
        .client
        .get(format!("{API}/{KEY_PATH}/jobs/{tail}"))
        .header("authorization", voice_catalog::app_authorization()?)
        .header("x-vscheduler-key-subject", subject)
        .send()
        .await
        .map_err(|_| Failure::new(502, "Image Studio job service is unreachable"))?;
    if output.is_none() || !response.status().is_success() {
        let mut result = axum::Json(public_job(receipt(response).await?)).into_response();
        result
            .headers_mut()
            .insert("cache-control", "private, no-store".parse().unwrap());
        return Ok(result);
    }
    let headers = response.headers().clone();
    let mut body = Response::new(Body::from_stream(response.bytes_stream()));
    for name in ["content-type", "content-length", "content-disposition"] {
        if let Some(value) = headers.get(name) {
            body.headers_mut().insert(name, value.clone());
        }
    }
    body.headers_mut()
        .insert("cache-control", "private, no-store".parse().unwrap());
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_and_deployment_both_partition_job_access() {
        let a = "image-studio/sd-turbo@q4@deployment-0123456789abcdef0123456789abcdef";
        let b = "image-studio/sd-turbo@q4@deployment-1123456789abcdef0123456789abcdef";
        let first = Identity {
            api_key_id: Some("first-key".into()),
            key_models: Some(vec![a.into()]),
            ..Default::default()
        };
        let second = Identity {
            api_key_id: Some("second-key".into()),
            ..first.clone()
        };
        assert_eq!(parse_alias(a).unwrap().0, "sd-turbo@q4");
        assert!(parse_alias(&a.replace("sd-turbo", "../sd-turbo")).is_none());
        assert!(parse_alias(&a.replace("@q4", "@")).is_none());
        assert!(deployment_only(&first));
        assert!(voice_catalog::key_allows(&first, a));
        assert!(!voice_catalog::key_allows(&first, b));
        assert_ne!(
            key_subject(&first, a).unwrap(),
            key_subject(&first, b).unwrap()
        );
        assert_ne!(
            key_subject(&first, a).unwrap(),
            key_subject(&second, a).unwrap()
        );
    }
}
