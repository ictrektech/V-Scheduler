//! Expose the V-Voice deployment registry through the standard model API.
use super::{proxy::Part, *};

const PREFIX: &str = "v-voice/";
const SEPARATOR: &str = "@deployment-";
pub(super) const UPSTREAM: &str = "app-v-voice";
const COMPUTE: &str = "http://v-voice-backend:7070/api/v1/compute";

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub(super) fn alias(model: &str, deployment: &str) -> String {
    format!("{PREFIX}{model}{SEPARATOR}{deployment}")
}

pub(super) fn valid_deployment_id(deployment: &str) -> bool {
    deployment.len() == 32
        && deployment
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn catalog_row(placement: &Value) -> Option<Value> {
    let model = text(placement, "model_id");
    let deployment = text(placement, "deployment_id");
    let executor = text(placement, "executor_id");
    let node = text(placement, "node_id");
    if text(placement, "task_type") != "voice.transcribe"
        || !valid_id(model)
        || !valid_id(executor)
        || !valid_id(node)
        || !valid_deployment_id(deployment)
    {
        return None;
    }
    let qualified = alias(model, deployment);
    Some(json!({
        "id": model, "qualified": qualified, "name": qualified, "kind": "asr",
        "upstream_id": "app-v-voice", "upstream_name": "V-Voice", "upstream_source": "v-voice",
        "upstream_kind": "local", "model_prefix": "v-voice",
        "endpoints": ["audio/transcriptions"], "capabilities": ["asr", "transcription", "segment_timestamps"],
        "execution_placement": {
            "deployment_id": deployment, "executor_id": executor, "node_id": node,
            "node_name": placement["node_name"], "backend_id": "app-v-voice"
        }
    }))
}

pub(super) fn key_allows(identity: &Identity, model: &str) -> bool {
    identity
        .key_models
        .as_ref()
        .is_none_or(|models| models.iter().any(|allowed| allowed == model))
}

// A deployment Key authorizes only gateway inference. The original Key is
// never sent to V-Voice. Its bounded compute API accepts our VOS app identity.
pub(super) fn upstream_authorization(
    identity: &Identity,
    headers: &HeaderMap,
) -> Api<axum::http::HeaderValue> {
    if identity.api_key_id.is_some() {
        return app_authorization();
    }
    if !identity.vos_user {
        return Err(Failure::new(
            401,
            "VOS user bearer or V-Scheduler API key required",
        ));
    }
    headers
        .get("authorization")
        .cloned()
        .ok_or_else(|| Failure::new(401, "VOS user bearer required"))
}

pub(super) fn app_authorization() -> Api<axum::http::HeaderValue> {
    let token = std::fs::read_to_string("/var/lib/vos-context/access-token")
        .map_err(|_| Failure::new(503, "V-Scheduler application identity is unavailable"))?;
    let token = token.trim();
    if token.is_empty() {
        return Err(Failure::new(
            503,
            "V-Scheduler application identity is unavailable",
        ));
    }
    return format!("Bearer {token}")
        .parse()
        .map_err(|_| Failure::new(503, "invalid V-Scheduler application identity"));
}

pub(super) fn metadata(r: &Registry, identity: &Identity, mut row: Value) -> Value {
    let alias = text(&row, "qualified").to_owned();
    let upstream = text(&row, "upstream_id").to_owned();
    let editable = identity.vos_user && identity.admin && identity.api_key_id.is_none();
    row["key_model_id"] = json!(alias);
    row["visibility_manageable"] = json!(editable);
    row["metadata_manageable"] = json!(editable);
    row["upstream_manageable"] = json!(editable);
    row["deployment_direct_manageable"] = json!(editable && upstream == UPSTREAM);
    row["direct"] = json!(
        r.model_routing
            .get(&alias)
            .is_some_and(|policy| policy.direct)
    );
    row["domains"] = json!(
        r.model_domains
            .get(&alias)
            .cloned()
            .unwrap_or_else(|| vec!["general".into()])
    );
    row["supported_capabilities"] = row["capabilities"].clone();
    row["supported_endpoints"] = row["endpoints"].clone();
    if let Some(override_metadata) = r
        .registered_metadata
        .get(&upstream)
        .and_then(|rows| rows.get(&alias))
    {
        let mut model = Model::default();
        override_metadata.apply(&mut model, true);
        let supported = row["supported_capabilities"].as_array().unwrap();
        row["capabilities"] = json!(
            model
                .capabilities
                .into_iter()
                .filter(|capability| supported.iter().any(|value| value == capability))
                .collect::<Vec<_>>()
        );
        row["metadata_override"] = json!(true);
    }
    row
}

pub(super) async fn update_metadata(
    g: &Gateway,
    identity: &Identity,
    headers: &HeaderMap,
    payload: &Value,
) -> Api<Response> {
    if !identity.vos_user || !identity.admin || identity.api_key_id.is_some() {
        return Err(Failure::new(
            403,
            "deployment metadata requires a VOS administrator",
        ));
    }
    let alias = text(payload, "model");
    let upstream = text(payload, "upstream_id");
    let placements = if upstream == UPSTREAM {
        models(g, identity, headers).await
    } else {
        image_catalog::models(g, identity, headers).await
    };
    let row = placements
        .into_iter()
        .find(|row| row["qualified"] == alias)
        .ok_or_else(|| Failure::new(404, "model deployment is unavailable"))?;
    let mut current = g.registry.lock().unwrap();
    let mut next = current.clone();
    if let Some(value) = payload.get("domains") {
        let domains = domains::validate(&next, value)?;
        next.model_domains.insert(alias.into(), domains);
    }
    if let Some(object) = payload.as_object() {
        if object.keys().any(|key| {
            !matches!(
                key.as_str(),
                "model"
                    | "upstream_id"
                    | "domains"
                    | "metadata_override"
                    | "capabilities"
                    | "endpoints"
            )
        }) {
            return Err(Failure::new(
                400,
                "deployment edits support domains and advertised capabilities",
            ));
        }
    }
    if let Some(endpoints) = payload.get("endpoints") {
        if endpoints != &row["endpoints"] {
            return Err(Failure::new(400, "deployment endpoints are read-only"));
        }
    }
    if payload["metadata_override"] == false {
        if let Some(overrides) = next.registered_metadata.get_mut(upstream) {
            overrides.remove(alias);
        }
    } else if let Some(value) = payload.get("capabilities") {
        let capabilities = value
            .as_array()
            .filter(|values| {
                values.iter().all(|value| {
                    value.is_string()
                        && row["capabilities"]
                            .as_array()
                            .is_some_and(|supported| supported.contains(value))
                })
            })
            .ok_or_else(|| {
                Failure::new(400, "select only capabilities supported by the deployment")
            })?;
        let capabilities = capabilities
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let model = Model {
            kind: text(&row, "kind").into(),
            capabilities,
            endpoints: strings(&row["endpoints"]),
            ..Default::default()
        };
        next.registered_metadata
            .entry(upstream.into())
            .or_default()
            .insert(alias.into(), registry::ModelMetadata::from_model(&model));
    }
    next.persist(&g.state_path)
        .map_err(|_| Failure::new(500, "cannot persist deployment metadata"))?;
    *current = next;
    Ok(axum::Json(json!({"model":metadata(&current, identity, row)})).into_response())
}

pub(super) async fn models(g: &Gateway, identity: &Identity, headers: &HeaderMap) -> Vec<Value> {
    if lease::voice_placement_config(g).is_none() {
        return Vec::new();
    }
    let Ok(authorization) = upstream_authorization(identity, headers) else {
        return Vec::new();
    };
    let Ok(response) = g
        .client
        .get(format!("{COMPUTE}/placements"))
        .header("authorization", authorization)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = read_limited(response, 1 << 20).await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return Vec::new();
    };
    value["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(catalog_row)
        .filter(|row| key_allows(identity, text(row, "qualified")))
        .collect()
}

pub(super) fn is_alias(model: &str) -> bool {
    model
        .strip_prefix(PREFIX)
        .and_then(|value| value.rsplit_once(SEPARATOR))
        .is_some_and(|(native, deployment)| valid_id(native) && valid_deployment_id(deployment))
}

pub(super) async fn transcribe(
    g: &Gateway,
    identity: &Identity,
    headers: &HeaderMap,
    model: &str,
    input: &[u8],
    parts: &[Part],
) -> Api<Response> {
    if !key_allows(identity, model) {
        return Err(Failure::new(403, "API key does not cover this deployment"));
    }
    let authorization = upstream_authorization(identity, headers)?;
    let placement = models(g, identity, headers)
        .await
        .into_iter()
        .find(|row| row["qualified"] == model)
        .map(|row| row["execution_placement"].clone())
        .ok_or_else(|| Failure::new(404, "V-Voice transcription deployment is unavailable"))?;
    let files = parts
        .iter()
        .filter(|part| part.name == "file")
        .collect::<Vec<_>>();
    let [file] = files.as_slice() else {
        return Err(Failure::new(400, "exactly one audio file is required"));
    };
    let language = parts
        .iter()
        .find(|part| part.name == "language")
        .map(|part| &input[part.start..part.end])
        .unwrap_or_default();
    if parts.iter().any(|part| {
        matches!(part.name.as_str(), "hotwords" | "prompt" | "speaker_model")
            && part.start != part.end
    }) {
        return Err(Failure::new(
            400,
            "deployment transcription does not support prompts, hotwords or speaker models",
        ));
    }
    if parts.iter().any(|part| {
        part.name == "response_format"
            && !matches!(&input[part.start..part.end], b"json" | b"verbose_json")
    }) {
        return Err(Failure::new(
            400,
            "deployment transcription supports json and verbose_json",
        ));
    }

    let boundary = uuid::Uuid::new_v4().simple().to_string();
    let mut payload = Vec::new();
    for (name, value) in [
        (
            "deployment_id",
            text(&placement, "deployment_id").as_bytes(),
        ),
        ("executor_id", text(&placement, "executor_id").as_bytes()),
        ("language", language),
    ] {
        payload.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .bytes(),
        );
        payload.extend(value);
        payload.extend(b"\r\n");
    }
    payload.extend(format!("--{boundary}\r\n").bytes());
    payload.extend(&file.header);
    payload.extend(b"\r\n\r\n");
    payload.extend(&input[file.start..file.end]);
    payload.extend(format!("\r\n--{boundary}--\r\n").bytes());
    let response = g
        .client
        .post(format!("{COMPUTE}/transcriptions"))
        .header("authorization", authorization)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .timeout(Duration::from_secs(190))
        .body(payload)
        .send()
        .await
        .map_err(|error| {
            Failure::new(
                if error.is_timeout() { 504 } else { 503 },
                "V-Voice compute is unavailable",
            )
        })?;
    let status = response.status();
    let body = read_limited(response, 1 << 20).await?;
    if !status.is_success() {
        return Ok((status, [("content-type", "application/json")], body).into_response());
    }
    let receipt: Value = serde_json::from_slice(&body)
        .map_err(|_| Failure::new(502, "invalid V-Voice transcription response"))?;
    if receipt["node_id"] != placement["node_id"]
        || receipt["executor_id"] != placement["executor_id"]
        || receipt["deployment_id"] != placement["deployment_id"]
        || !receipt["transcription"].is_object()
    {
        return Err(Failure::new(
            502,
            "V-Voice transcription execution placement mismatch",
        ));
    }
    let mut response = axum::Json(receipt["transcription"].clone()).into_response();
    for (header, key) in [
        ("x-execution-node", "node_id"),
        ("x-execution-executor", "executor_id"),
        ("x-execution-deployment", "deployment_id"),
    ] {
        response.headers_mut().insert(
            header,
            text(&placement, key)
                .parse()
                .map_err(|_| Failure::new(502, "invalid V-Voice execution receipt"))?,
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_model_on_different_deployments_has_distinct_transcription_ids_in_one_group() {
        let mut placement = json!({
            "model_id":"sensevoice-int8", "node_id":"spark", "task_type":"voice.transcribe",
            "deployment_id":"00112233445566778899aabbccddeeff", "executor_id":"voice-one"
        });
        let first = catalog_row(&placement).unwrap();
        placement["deployment_id"] = json!("00112233445566778899aabbccddee00");
        let second = catalog_row(&placement).unwrap();
        assert_ne!(first["qualified"], second["qualified"]);
        assert!(is_alias(first["qualified"].as_str().unwrap()));
        assert_eq!(first["upstream_id"], "app-v-voice");
        assert_eq!(second["upstream_id"], first["upstream_id"]);
        assert_eq!(first["endpoints"], json!(["audio/transcriptions"]));
        placement["task_type"] = json!("voice.synthesize");
        assert!(catalog_row(&placement).is_none());
    }
    #[test]
    fn deployment_keys_and_capability_overrides_are_scoped_to_one_alias() {
        let source = json!({
            "model_id":"sensevoice-int8", "node_id":"spark", "task_type":"voice.transcribe",
            "deployment_id":"00112233445566778899aabbccddeeff", "executor_id":"voice-one"
        });
        let row = catalog_row(&source).unwrap();
        let alias = text(&row, "qualified").to_owned();
        let other = super::alias("sensevoice-int8", "00112233445566778899aabbccddee00");
        let key = Identity {
            api_key_id: Some("fixture-key".into()),
            key_models: Some(vec![alias.clone()]),
            ..Default::default()
        };
        assert!(key_allows(&key, &alias));
        assert!(!key_allows(&key, &other));
        assert!(!key_allows(&key, "v-voice/sensevoice-int8"));
        let mut registry = Registry::default();
        registry
            .model_domains
            .insert(alias.clone(), vec!["education".into()]);
        registry
            .registered_metadata
            .entry(UPSTREAM.into())
            .or_default()
            .insert(
                alias.clone(),
                registry::ModelMetadata::from_model(&Model {
                    capabilities: vec!["asr".into(), "vision".into()],
                    ..Default::default()
                }),
            );
        let view = metadata(&registry, &key, row);
        assert_eq!(view["capabilities"], json!(["asr"]));
        assert_eq!(view["endpoints"], json!(["audio/transcriptions"]));
        assert_eq!(view["domains"], json!(["education"]));
        assert_eq!(view["visibility_manageable"], false);
        let mut another = source;
        another["deployment_id"] = json!("00112233445566778899aabbccddee00");
        let view = metadata(&registry, &key, catalog_row(&another).unwrap());
        assert_eq!(view["domains"], json!(["general"]));
        assert!(
            view["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("segment_timestamps"))
        );
    }
}
