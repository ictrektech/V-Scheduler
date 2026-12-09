//! Expose the V-Voice deployment registry through the standard model API.
use super::{proxy::Part, *};

const PREFIX: &str = "v-voice/";
const SEPARATOR: &str = "@deployment-";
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

fn catalog_row(placement: &Value) -> Option<Value> {
    let model = text(placement, "model_id");
    let deployment = text(placement, "deployment_id");
    let executor = text(placement, "executor_id");
    let node = text(placement, "node_id");
    if text(placement, "task_type") != "voice.transcribe"
        || !valid_id(model)
        || !valid_id(executor)
        || !valid_id(node)
        || deployment.len() != 32
        || !deployment
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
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

pub(super) async fn models(g: &Gateway, identity: &Identity, headers: &HeaderMap) -> Vec<Value> {
    if !identity.vos_user || lease::voice_placement_config(g).is_none() {
        return Vec::new();
    }
    let Some(authorization) = headers.get("authorization") else {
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
        .collect()
}

pub(super) fn is_alias(model: &str) -> bool {
    model.starts_with(PREFIX) && model.contains(SEPARATOR)
}

pub(super) async fn transcribe(
    g: &Gateway,
    identity: &Identity,
    headers: &HeaderMap,
    model: &str,
    input: &[u8],
    parts: &[Part],
) -> Api<Response> {
    if !identity.vos_user {
        return Err(Failure::new(
            403,
            "VOS user bearer required for deployment transcription",
        ));
    }
    let authorization = headers
        .get("authorization")
        .ok_or_else(|| Failure::new(401, "VOS user bearer required"))?;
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
}
