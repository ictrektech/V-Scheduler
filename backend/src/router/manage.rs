use super::*;
pub(super) const REGISTRATION_SCHEDULER_MODES: &[&str] = &["cloud", "permit", "delegated", "direct"];
use axum::Json;
fn view(r: &Registry, u: &Upstream, id: &Identity) -> Value {
    let mut v = serde_json::to_value(u).unwrap();
    v["model_prefix"] = json!(u.display_prefix());
    v["api_key"] = json!("");
    if u.source=="ollama-node" {
        v["base_url"]=json!("http://v-scheduler:8080/v1");
    }
    v["provider_credentials"] = Value::Null;
    v["has_provider_credentials"] = json!(!u.provider_credentials.is_null());
    v["has_key"] = json!(!u.api_key.is_empty());
    v["effective_auth_mode"] = json!(u.effective_auth_mode());
    let visible_models =
        r.models
            .get(&u.id)
            .into_iter()
            .flatten()
            .filter(|m| m.visible(u, id))
            .map(|m| m.id.clone())
            .collect::<Vec<_>>();
    v["models"] = json!(visible_models.len());
    v["model_ids"] = json!(visible_models);
    v["routing"] = json!(r.routing.get(&u.id).cloned().unwrap_or_default());
    v["inflight"] = json!(r.inflight.get(&u.id).copied().unwrap_or(0));
    v["status"] = r.status(u);
    v["manageable"] = json!(u.manageable(id));
    v
}
fn writable(r: &Registry, key: &str, id: &Identity) -> Api<Upstream> {
    let u = r
        .upstreams
        .get(key)
        .filter(|u| u.visible(id))
        .ok_or_else(|| Failure::new(404, "upstream not found"))?;
    if !u.manageable(id) {
        return Err(Failure::new(
            403,
            "upstream is managed by its owner or an administrator",
        ));
    }
    Ok(u.clone())
}
fn business_views(r: &Registry) -> (Vec<Value>, Vec<Value>) {
    let mut upstreams = vec![];
    let mut models = vec![];
    for (id, name) in [
        ("video-structure-detect", "视频结构化 · 场景检测"),
        ("video-structure-structure", "视频结构化 · 结构化与描述"),
    ] {
        let Some(base) = r.services.get(id) else {
            continue;
        };
        let mut count = 0;
        for route in route_specs().iter().filter(|route| {
            route["group"] == "video-structure"
                && text(route, "path") != "/api/v1/video-structure/status"
        }) {
            let path = text(route, "path");
            let service = if path.contains("/scenes/") {
                "video-structure-detect"
            } else {
                "video-structure-structure"
            };
            if service != id {
                continue;
            }
            count += 1;
            let qualified = format!("{} {path}", text(route, "method"));
            models.push(json!({"id":qualified,"qualified":qualified,"short":false,"kind":"service","capabilities":["video_structure"],"endpoints":[path],"upstream_id":id,"upstream_name":name,"upstream_kind":"local","upstream_source":"video-structure"}));
        }
        upstreams.push(json!({"id":id,"name":name,"kind":"local","base_url":base,"protocol":"business_api","source":"video-structure","healthy":true,"api_key":"","has_key":false,"model_ids":[],"models":count,"inflight":0,"routing":{"weight":1,"max_inflight":0,"disabled":false},"status":{"state":"healthy"},"manageable":false}));
    }
    (upstreams, models)
}
fn upstream_views(r: &Registry, id: &Identity) -> Vec<Value> {
    let mut rows = r
        .upstreams
        .values()
        .filter(|u| u.visible(id))
        .map(|u| view(r, u, id))
        .collect::<Vec<_>>();
    rows.extend(business_views(r).0);
    rows
}
pub(super) fn model_view(r: &Registry, m: &Model, id: &Identity) -> Value {
    let mut v = json!(m);
    let u = &r.upstreams[&m.upstream_id];
    let catalog_id = r.catalog_id(m, u, id);
    v["name"] = json!(m.display_name(u, id));
    v["domains"] = json!(domains::effective(r,m));
    v["qualified"] = json!(catalog_id);

    v["short"] = json!(false);
    v["upstream_name"] = json!(u.name);
    v["upstream_kind"] = json!(u.kind);
    v["upstream_source"] = json!(u.source);
    v["upstream_manageable"] = json!(u.manageable(id));
    v["upstream_direct"] = json!(r
        .routing
        .get(&m.upstream_id)
        .is_some_and(|policy| policy.direct));
    v["direct"] = json!(r
        .model_routing
        .get(&format!("{}/{}", m.upstream_id, m.id))
        .is_some_and(|policy| policy.direct));
    v["model_prefix"] = json!(catalog_id.strip_suffix(&format!("/{}", m.id)).unwrap_or(u.prefix()));
    v["upstream_url"] = if u.visible(id) { json!(u.base_url) } else { Value::Null };
    v["visibility_manageable"] = json!(id.admin || (!u.owner.is_empty() && u.owner == id.owner));
    v["effective_visibility"] = json!(m.visibility.as_deref().unwrap_or(&u.visibility));
    if let Some(baseline) = r.registered_metadata_defaults.get(&u.id).and_then(|defaults| defaults.get(&m.id))
        .filter(|_| registry::managed_model_metadata(u))
    {
        v["metadata_manageable"] = json!(id.admin && id.vos_user && id.api_key_id.is_none());
        v["supported_capabilities"] = json!(baseline.capabilities);
        v["supported_endpoints"] = json!(baseline.endpoints);
    }

    v
}
pub(super) fn model_views(g: &Gateway, r: &Registry, id: &Identity) -> Vec<Value> {
    let voice_binding = lease::voice_placement_config(g);
    // Management needs every source's own model/settings. Only inference discovery
    // collapses identical qualified IDs into one routable catalog entry.
    let mut rows = r.upstreams.values()
        .filter(|u| u.live())
        .flat_map(|u| r.models.get(&u.id).into_iter().flatten().filter(move |m| m.visible(u, id)))
        .map(|m| {
            let mut view = model_view(r, m, id);
            if let Some(placement) = lease::voice_placement(r, m, voice_binding.as_ref()) {
                view["execution_placement"] = placement;
            }
            view
        })
        .collect::<Vec<_>>();
    rows.extend(business_views(r).1);
    if auto::advertised(g,id) { let mut model=auto::model_view();model["visibility_manageable"]=json!(id.vos_user && id.admin);model["domains"]=json!(r.auto.domains);rows.push(model); }
    rows
}
pub(super) fn normalize(value: &Value) -> Api<Upstream> {
    for key in [
        "name",
        "kind",
        "base_url",
        "api_key",
        "protocol",
        "provider",
        "visibility",
        "test_model",
        "model",
        "service_id",
        "model_kind",
    ] {
        if value
            .get(key)
            .is_some_and(|v| !v.is_null() && !v.is_string())
        {
            return Err(Failure::new(400, format!("{key} must be text")));
        }
    }
    let mut base = text(value, "base_url")
        .trim()
        .trim_end_matches('/')
        .to_string();
    if !base.contains("://") {
        base = format!("https://{base}");
    }
    let protocol = match text(value, "protocol") {
        "" => "openai",
        p => p,
    }
    .to_ascii_lowercase();
    if ![
        "openai",
        "chat_completions",
        "anthropic",
        "typesafe",
        "openai_decisions",
        "ollama",
        "pi",
        "offline_asr",
        "image_studio",
        "async_task",
        "ml_server",
        "paddleocr",
    ]
    .contains(&protocol.as_str())
    {
        return Err(Failure::new(400, "unsupported upstream protocol"));
    }
    if protocol == "pi" { provider_runtime::validate(text(value,"provider"), &value["provider_credentials"])?; }
    let parsed = reqwest::Url::parse(&base)
        .map_err(|_| Failure::new(400, "base_url must be an HTTP(S) URL"))?;
    if !["http", "https"].contains(&parsed.scheme())
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(Failure::new(400, "invalid upstream origin"));
    }
    let host = parsed.host_str().unwrap();
    if [
        "v-router",
        "v-router-backend",
        "v-scheduler-gateway",
        "v-scheduler",
        "v-scheduler-backend",
        "v-scheduler-frontend",
    ]
    .contains(&host)
        || ["localhost", "127.0.0.1", "::1"].contains(&host)
        || host.ends_with(".vos_default")
        || host.starts_with("model-hub-")
    {
        return Err(Failure::new(400, "upstream cannot point to this gateway"));
    }
    if matches!(
        protocol.as_str(),
        "openai" | "chat_completions" | "anthropic" | "typesafe" | "openai_decisions" | "ollama"
    ) && parsed.path() == "/"
    {
        base.push_str("/v1");
    }
    let kind = match text(value, "kind") {
        "cloud" => "cloud",
        "manual" | "" => "manual",
        _ => return Err(Failure::new(400, "kind must be manual or cloud")),
    };
    let visibility = match text(value, "visibility") {
        "private" => "private",
        "public" | "" => "public",
        _ => return Err(Failure::new(400, "visibility must be public or private")),
    };
    let prefix = if kind == "cloud" {
        host.trim_start_matches("www.")
            .split('.')
            .rev()
            .collect::<Vec<_>>()
            .join(".")
    } else {
        "manual".into()
    };
    if protocol == "async_task" {
        validate_async(value)?;
    }
    let auth_mode = match value.get("auth_mode").filter(|v| !v.is_null()) {
        None => registry::UpstreamAuth::Auto,
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| Failure::new(400, "auth_mode must be auto, bearer or x_api_key"))?,
    };
    if protocol != "anthropic" && auth_mode != registry::UpstreamAuth::Auto {
        return Err(Failure::new(400, "auth_mode overrides are only supported for Anthropic-compatible upstreams"));
    }
    Ok(Upstream {
        auth_mode,
        name: text(value, "name").trim().into(),
        kind: kind.into(),
        base_url: base,
        api_key: text(value, "api_key").into(),
        protocol,
        provider: text(value,"provider").into(),
        provider_credentials: value.get("provider_credentials").cloned().unwrap_or(Value::Null),
        visibility: visibility.into(),
        model_prefix: prefix,
        async_task: value.get("async_task").filter(|v| !v.is_null()).cloned(),
        ..Default::default()
    })
}
fn validate_async(value: &Value) -> Api<()> {
    if text(value, "model").is_empty() {
        return Err(Failure::new(400, "async_task requires a model"));
    }
    let c = &value["async_task"];
    for key in [
        "create_path",
        "query_path",
        "task_id_path",
        "status_path",
        "result_path",
    ] {
        if text(c, key).trim().is_empty() {
            return Err(Failure::new(400, format!("async_task.{key} is required")));
        }
    }
    if strings(&c["success_states"]).is_empty() || strings(&c["failure_states"]).is_empty() {
        return Err(Failure::new(
            400,
            "async task success and failure states are required",
        ));
    }
    if !c["poll_interval_ms"]
        .as_u64()
        .is_some_and(|n| (100..=60000).contains(&n))
        || !c["timeout_seconds"]
            .as_u64()
            .is_some_and(|n| (1..=3600).contains(&n))
    {
        return Err(Failure::new(
            400,
            "invalid async polling interval or timeout",
        ));
    }
    Ok(())
}
fn async_models(value: &Value) -> Vec<Model> {
    vec![Model {
        id: text(value, "model").into(),
        kind: "unknown".into(),
        capabilities: vec!["image_generation".into()],
        endpoints: vec!["images/generations".into()],
        ..Default::default()
    }]
}
fn paddle_models(payload: &Value, previous: Vec<Model>) -> Api<Vec<Model>> {
    let name = text(payload, "test_model").trim();
    let fallback = if name.is_empty() { previous } else { vec![Model { id: name.into(), ..Default::default() }] };
    let models = select_models(payload, fallback)?;
    if models.len() != 1 {
        return Err(Failure::new(400, "PaddleOCR Serving requires exactly one model per upstream"));
    }
    Ok(models)
}

pub(super) fn select_models(payload: &Value, probed: Vec<Model>) -> Api<Vec<Model>> {
    let Some(items) = payload.get("models").and_then(Value::as_array) else {
        return Ok(probed);
    };
    let mut result: Vec<Model> = vec![];
    for item in items {
        let id = match item {
            Value::String(id) => id.trim().to_string(),
            Value::Object(_) => text(item, "id").trim().to_string(),
            _ => return Err(Failure::new(400, "selected models must be ids or objects")),
        };
        if id.is_empty() {
            return Err(Failure::new(400, "selected model id is required"));
        }
        if result.iter().any(|m| m.id == id) {
            continue;
        }
        let mut model = probed
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .unwrap_or_else(|| Model {
                id: id.clone(),
                ..Default::default()
            });
        if item.is_object() {
            let kind = text(item, "kind");
            if !kind.is_empty() {
                model.kind = kind.to_string();
            }
            let owner = text(item, "owned_by");
            if !owner.is_empty() {
                model.owned_by = owner.to_string();
            }
            let capabilities = strings(&item["capabilities"]);
            if !capabilities.is_empty() {
                model.capabilities = capabilities;
            }
            let endpoints = strings(&item["endpoints"]);
            if !endpoints.is_empty() {
                model.endpoints = endpoints;
            }
            if let Some(value) = item.get("reasoning_control") {
                model.reasoning_control = if value.is_null() {
            None
        } else {
            Some(registry::ReasoningControl::parse(value)
                .ok_or_else(|| Failure::new(400, "invalid reasoning_control"))?)
        };
            }
            if ["kind", "capabilities", "endpoints", "reasoning_control"].iter().any(|key| item.get(key).is_some()) {
                model.metadata_override = item["metadata_override"].as_bool().unwrap_or(true);
            }
        }
        result.push(model);
    }
    Ok(result)
}
fn update_model(g: &Arc<Gateway>, id: &Identity, payload: Value) -> Api<Response> {
    if payload.as_object().is_some_and(|p| p.contains_key("domains") && p.keys().all(|k| ["model","upstream_id","domains"].contains(&k.as_str()))) {
        return domains::single(g,id,&payload);
    }
    let visibility = match payload.get("visibility") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) if matches!(v.as_str(), Some("public" | "private")) => Some(v.as_str().map(str::to_owned)),
        _ => return Err(Failure::new(400, "visibility must be public, private or null")),
    };
    if visibility.is_some() && text(&payload, "upstream_id").is_empty() {
        return Err(Failure::new(400, "upstream_id is required for visibility changes"));
    }
    if payload.get("metadata_override").is_some_and(|v| !v.is_boolean()) {
        return Err(Failure::new(400, "metadata_override must be a boolean"));
    }
    for key in ["model", "upstream_id", "kind", "owned_by"] {
        if payload
            .get(key)
            .is_some_and(|v| !v.is_null() && !v.is_string())
        {
            return Err(Failure::new(400, format!("{key} must be text")));
        }
    }
    for key in ["capabilities", "endpoints"] {
        if payload
            .get(key)
            .is_some_and(|v| !v.is_null() && !v.is_array())
        {
            return Err(Failure::new(400, format!("{key} must be a list")));
        }
    }
    if payload.get("domains").is_some() {domains::writer(id)?;}
    if payload.get("domains").is_some() && text(&payload,"upstream_id").is_empty() {return Err(Failure::new(400,"upstream_id is required for domain changes"));}
    let selected_domains = payload.get("domains").map(|value|domains::validate(&g.registry.lock().unwrap(),value)).transpose()?;
    let qualified = text(&payload, "model").trim().to_string();
    if qualified.is_empty() {
        return Err(Failure::new(400, "model is required"));
    }
    let explicit = text(&payload, "kind").trim().to_string();
    if !explicit.is_empty() && !["chat", "embedding", "unknown"].contains(&explicit.as_str()) {
        return Err(Failure::new(
            400,
            "kind must be chat, embedding or unknown",
        ));
    }
    let requested = text(&payload, "upstream_id").trim().to_string();
    let mut r = g.registry.lock().unwrap();
    let (upstream_id, mut model) = r.upstreams.values()
        .filter(|u| requested.is_empty() || u.id == requested)
        .find_map(|u| r.model_by_id(u, &qualified, id).map(|m| (u.id.clone(), m.clone())))
        .ok_or_else(|| Failure::new(404, "model not found"))?;
    let u = r
        .upstreams
        .get(&upstream_id)
        .ok_or_else(|| Failure::new(404, "model not found"))?;
    if !u.visible(id) {
        return Err(Failure::new(404, "model not found"));
    }
    let registered = u.source == "registered";
    if registry::managed_model_metadata(u) {
        if !id.admin || !id.vos_user || id.api_key_id.is_some() {
            return Err(Failure::new(403, "managed model capabilities require a VOS administrator"));
        }
        if payload.as_object().is_some_and(|fields| fields.keys().any(|key| {
            !matches!(key.as_str(), "model" | "upstream_id" | "domains" | "metadata_override" | "capabilities")
        })) {
            return Err(Failure::new(400, "managed models allow editing domains and supported capabilities"));
        }
        let defaults = r.registered_metadata_defaults.get(&upstream_id).and_then(|rows| rows.get(&model.id))
            .ok_or_else(|| Failure::new(409, "managed model capabilities are unavailable"))?;
        let mut next = r.clone();
        if payload["metadata_override"] == false {
            defaults.apply(&mut model, false);
            if let Some(rows) = next.registered_metadata.get_mut(&upstream_id) { rows.remove(&model.id); }
        } else if let Some(capabilities) = payload.get("capabilities") {
            let selected = capabilities.as_array().filter(|values| values.iter().all(|value| {
                value.as_str().is_some_and(|name| defaults.capabilities.iter().any(|capability| capability == name))
            })).ok_or_else(|| Failure::new(400, "select only capabilities supported by the model"))?;
            model.capabilities = defaults.capabilities.iter().filter(|name| {
                name.as_str() == "ocr" && defaults.endpoints.as_slice() == ["ocr"]
                    || selected.iter().any(|value| value.as_str() == Some(name.as_str()))
            }).cloned().collect();
            model.metadata_override = true;
            next.registered_metadata.entry(upstream_id.clone()).or_default()
                .insert(model.id.clone(), registry::ModelMetadata::from_model(&model));
        }
        if let Some(domains) = selected_domains {
            next.model_domains.insert(format!("{}/{}", upstream_id, model.id), domains);
        }
        if let Some(existing) = next.models.get_mut(&upstream_id).into_iter().flatten().find(|row| row.id == model.id) {
            *existing = model.clone();
        }
        next.persist(&g.state_path).map_err(|_| Failure::new(500, "cannot persist model metadata"))?;
        *r = next;
        return Ok(Json(json!({"model":model_view(&r,&model,id)})).into_response());
    }
    if u.source != "api" && !registered {
        return Err(Failure::new(
            409,
            "only API-created and registered upstream models can be changed here",
        ));
    }
    if !u.manageable(id) {
        return Err(Failure::new(
            403,
            "upstream is managed by its owner or an administrator",
        ));
    }
    if registered && visibility.is_some() {
        return Err(Failure::new(409, "registered model visibility is set by its upstream"));
    }
    if visibility.is_some() && !id.admin && (u.owner.is_empty() || u.owner != id.owner) {
        return Err(Failure::new(403, "only the owner or an administrator can change model visibility"));
    }
    if payload.get("owned_by").is_some_and(|v| !v.is_null()) {
        model.owned_by = text(&payload, "owned_by").trim().into();
    }
    if payload.get("capabilities").is_some_and(|v| !v.is_null()) {
        model.capabilities = strings(&payload["capabilities"]);
    }
    if payload.get("endpoints").is_some_and(|v| !v.is_null()) {
        model.endpoints = strings(&payload["endpoints"]);
    }
    if let Some(value) = payload.get("reasoning_control") {
        model.reasoning_control = if value.is_null() {
                    None
                } else {
                    Some(registry::ReasoningControl::parse(value).ok_or_else(|| Failure::new(400, "invalid reasoning_control"))?)
                };
    }
    if explicit.is_empty()
        && (payload.get("capabilities").is_some() || payload.get("endpoints").is_some())
    {
        model.kind.clear();
    }
    if let Some(visibility) = visibility {
        model.visibility = visibility;
    }
    if payload.get("visibility").is_none() || payload.as_object().is_some_and(|v| {
        ["metadata_override", "kind", "capabilities", "endpoints", "owned_by", "reasoning_control"].iter().any(|key| v.contains_key(*key))
    }) {
        model.metadata_override = payload["metadata_override"].as_bool().unwrap_or(true);
    }
    registry::normalize_upstream_model(&mut model, u);
    if !explicit.is_empty() {
        model.kind = explicit;
    }
    if registered && !model.metadata_override {
        let defaults = r.registered_metadata_defaults.get(&upstream_id)
            .and_then(|rows| rows.get(&model.id))
            .ok_or_else(|| Failure::new(409, "registered model metadata is not available"))?;
        defaults.apply(&mut model, false);
    }
    let previous_metadata = registered.then(|| r.registered_metadata.get(&upstream_id).cloned());
    if registered {
        if model.metadata_override {
            r.registered_metadata.entry(upstream_id.clone()).or_default()
                .insert(model.id.clone(), registry::ModelMetadata::from_model(&model));
        } else if let Some(rows) = r.registered_metadata.get_mut(&upstream_id) {
            rows.remove(&model.id);
            if rows.is_empty() {
                r.registered_metadata.remove(&upstream_id);
            }
        }
    }
    let rows = r.models.get_mut(&upstream_id).expect("model source exists");
    let index = rows.iter().position(|m| m.id == model.id).expect("model exists");
    let previous = std::mem::replace(&mut rows[index], model.clone());
    let previous_domains=r.model_domains.clone();
    if let Some(value)=selected_domains {r.model_domains.insert(format!("{upstream_id}/{}",model.id),value);}
    if r.persist(&g.state_path).is_err() {
        r.models.get_mut(&upstream_id).expect("model source exists")[index] = previous;
        r.model_domains=previous_domains;
        if let Some(previous_metadata) = previous_metadata {
            if let Some(rows) = previous_metadata {
                r.registered_metadata.insert(upstream_id, rows);
            } else {
                r.registered_metadata.remove(&upstream_id);
            }
        }
        return Err(Failure::new(500, "cannot persist model metadata"));
    }
    Ok(Json(json!({"model": model_view(&r, &model, id)})).into_response())
}

// Per-model release is a scheduling bypass, so it is administrator-only like
// the managed-upstream variant and applies to every model source.
async fn model_routing(g: &Arc<Gateway>, id: &Identity, headers: &HeaderMap, payload: Value) -> Api<Response> {
    if !id.admin {
        return Err(Failure::new(
            403,
            "per-model direct routing requires an administrator",
        ));
    }
    let model_id = text(&payload, "model_id").trim().to_string();
    model_id
        .split_once('/')
        .filter(|(upstream, model)| !upstream.is_empty() && !model.is_empty())
        .ok_or_else(|| Failure::new(400, "model_id must be upstream_id/model"))?;
    let direct = payload["direct"]
        .as_bool()
        .ok_or_else(|| Failure::new(400, "direct must be a boolean"))?;
    let placement = voice_catalog::is_alias(&model_id);
    let ready = if placement {
        if !id.vos_user {
            return Err(Failure::new(403, "deployment routing requires a VOS administrator"));
        }
        direct && voice_catalog::models(g, id, headers).await.iter().any(|row| row["qualified"] == model_id)
    } else {
        false
    };
    let mut r = g.registry.lock().unwrap();
    // Both upstream IDs and native model names may contain slashes. Resolve
    // the complete qualified ID against discovery instead of splitting it.
    let known = if placement {
        ready || (!direct && r.model_routing.contains_key(&model_id))
    } else {
        r.upstreams.iter().any(|(upstream_id, u)| {
            u.visible(id) && r.models.get(upstream_id).is_some_and(|rows| {
                rows.iter().any(|m| model_id == format!("{upstream_id}/{}", m.id))
            })
        })
    };
    if !known {
        return Err(Failure::new(404, "model not found"));
    }
    let previous = if direct {
        r.model_routing.insert(model_id.clone(), registry::ModelRouting { direct: true })
    } else {
        r.model_routing.remove(&model_id)
    };
    if r.persist(&g.state_path).is_err() {
        if let Some(previous) = previous {
            r.model_routing.insert(model_id, previous);
        } else {
            r.model_routing.remove(&model_id);
        }
        return Err(Failure::new(500, "cannot persist model routing"));
    }
    Ok(Json(json!({"model_id":model_id,"direct":direct})).into_response())
}
pub(super) async fn models(g: &Gateway, u: &Upstream) -> Api<Vec<Model>> {
    configured_models(g, &mut u.clone()).await
}

async fn configured_models(g: &Gateway, u: &mut Upstream) -> Api<Vec<Model>> {
    if u.protocol == "pi" {return provider_runtime::models(g,u).await;}
    if u.protocol == "image_studio" {
        let base = u.base_url.trim_end_matches('/');
        let api = if base.ends_with("/api/v1") {
            base.to_string()
        } else {
            format!("{base}/api/v1")
        };
        let response = proxy::outgoing(
            g,
            u,
            axum::http::Method::GET,
            format!("{api}/models"),
            &HeaderMap::new(),
            None,
        )
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| Failure::new(502, "Image Studio metadata unavailable"))?;
        if !response.status().is_success() {
            return Err(Failure::new(502, "Image Studio metadata probe failed"));
        }
        return Ok(discovery::image_models(
            &read_json(response, 4 << 20).await?,
        ));
    }
    let mut next = format!("{}/models", u.base_url.trim_end_matches('/'));
    if u.protocol == "anthropic" {
        next.push_str("?limit=100");
    }
    let mut result = vec![];
    let mut probe = u.clone();
    let mut confirmed = u.detected_auth_mode.is_some();
    for page in 0..100 {
        let send = |target: &Upstream| {
            proxy::outgoing(g, target, axum::http::Method::GET, next.clone(), &HeaderMap::new(), None)
                .timeout(Duration::from_secs(10)).send()
        };
        let unavailable = |error| Failure::upstream_transport(error, &u.id);
        let mut response = send(&probe).await.map_err(unavailable)?;
        if page == 0 && u.detects_auth() && matches!(response.status().as_u16(), 401 | 403) {
            probe.detected_auth_mode = Some(match probe.effective_auth_mode() {
                Some(registry::UpstreamAuth::Bearer) => registry::UpstreamAuth::XApiKey,
                _ => registry::UpstreamAuth::Bearer,
            });
            response = send(&probe).await.map_err(unavailable)?;
            confirmed = response.status().is_success();
        } else if page == 0 && u.detects_auth() && !confirmed && response.status().is_success() {
            // A public catalog cannot prove how the inference endpoint authenticates.
            let mut anonymous = probe.clone();
            anonymous.api_key.clear();
            confirmed = proxy::outgoing(
                g, &anonymous, axum::http::Method::GET, next.clone(), &HeaderMap::new(), None,
            )
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .is_ok_and(|r| matches!(r.status().as_u16(), 401 | 403));
        }
        if !response.status().is_success() {
            if [404,405,501].contains(&response.status().as_u16()) {let mut rows=models_dev::fallback_models(g,u);provider_runtime::token_images::enrich(u,&mut rows);if !rows.is_empty(){eprintln!("provider models endpoint unsupported; Models.dev metadata retained without account verification");return Ok(rows);}}
            return Err(Failure::upstream_http(response.status(), &u.id));
        }
        let value = read_json(response, 1 << 20).await?;
        let rows = value["data"]
            .as_array()
            .or(value["models"].as_array())
            .or(value.as_array())
            .ok_or_else(|| Failure::new(502, "upstream did not return a model list"))?;
        for v in rows {
            let native = v.as_str().unwrap_or_else(|| if u.protocol == "typesafe" { text(v, "name") } else { text(v, "id") });
            if native.is_empty() || (u.protocol == "openai_decisions" && native != "gpt-6-luna") {
                continue;
            }
            let mut model = Model {
                id: native.into(),
                qualified: format!("{}/{native}", u.prefix()),
                upstream_id: u.id.clone(),
                kind: match text(v, "kind") {
                    "" => "unknown",
                    v => v,
                }
                .into(),
                capabilities: strings(&v["capabilities"]),
                endpoints: strings(&v["endpoints"]),
                reasoning_control: registry::ReasoningControl::parse(&v["reasoning_control"]),
                owned_by: text(v, "owned_by").into(),
                metadata_override: false,
                visibility: None,
            };
            if model.capabilities.is_empty()&&model.endpoints.is_empty(){models_dev::enrich_model(g,u,&mut model);}
            registry::normalize_upstream_model(&mut model, u);
            result.push(model);
        }
        if u.protocol != "anthropic" || value["has_more"] != true {
            if u.detects_auth() && confirmed {
                u.detected_auth_mode = probe.effective_auth_mode();
            }
            enrich_ollama_models(g, u, &mut result).await;
            provider_runtime::token_images::enrich(u,&mut result);
            return Ok(result);
        }
        let last = text(&value, "last_id");
        if rows.is_empty() || last.is_empty() {
            return Err(Failure::new(502, "invalid Anthropic model pagination"));
        }
        let mut target =
            reqwest::Url::parse(&format!("{}/models", u.base_url.trim_end_matches('/')))
                .map_err(|_| Failure::new(502, "invalid models endpoint"))?;
        target
            .query_pairs_mut()
            .append_pair("limit", "100")
            .append_pair("after_id", last);
        if target.as_str() == next {
            return Err(Failure::new(
                502,
                "Anthropic model pagination did not advance",
            ));
        }
        next = target.to_string();
    }
    Err(Failure::new(
        502,
        "Anthropic model pagination exceeded 100 pages",
    ))
}

/// Query the model server, not model-name heuristics. Legacy manually-added
/// OpenAI-compatible Ollama endpoints are recognized through /api/version.
async fn enrich_ollama_models(g: &Gateway, u: &Upstream, rows: &mut [Model]) {
    let native = u.base_url.trim_end_matches('/').strip_suffix("/v1").unwrap_or(u.base_url.trim_end_matches('/'));
    if u.protocol != "ollama" {
        if u.kind == "cloud" || !["openai", "chat_completions"].contains(&u.protocol.as_str()) { return; }
        let Ok(response) = proxy::outgoing(g,u,axum::http::Method::GET,format!("{native}/api/version"),&HeaderMap::new(),None).timeout(Duration::from_secs(2)).send().await else {return;};
        if !response.status().is_success() {return;}
        let Ok(value)=read_json(response,65536).await else {return;};
        if !value["version"].is_string() {return;}
    }
    let (previous, defaults) = {
        let registry = g.registry.lock().unwrap();
        (
            registry.models.get(&u.id).cloned().unwrap_or_default(),
            registry.registered_metadata_defaults.get(&u.id).cloned().unwrap_or_default(),
        )
    };
    for row in rows {
        if let Some(old) = previous.iter().find(|old| old.id == row.id) {
            row.kind = old.kind.clone();
            row.capabilities = old.capabilities.clone();
            row.endpoints = old.endpoints.clone();
            row.reasoning_control = old.reasoning_control.clone();
            if let Some(defaults) = defaults.get(&row.id) {
                defaults.apply(row, false);
            }
        }
        let Ok(response)=proxy::outgoing(g,u,axum::http::Method::POST,format!("{native}/api/show"),&HeaderMap::new(),None)
            .json(&json!({"model":row.id})).timeout(Duration::from_secs(5)).send().await else {continue;};
        if !response.status().is_success() {continue;}
        let Ok(value)=read_json(response,1<<20).await else {continue;};
        if ocr::ollama_ocr_metadata(&value) {
            ocr::set_only(row);
            continue;
        }
        let mut capabilities=strings(&value["capabilities"]);
        // Older multimodal Ollama versions may expose a projector but no list.
        if value["projector_info"].as_object().is_some_and(|p|!p.is_empty()) && !capabilities.iter().any(|c|c=="vision") {capabilities.push("vision".into());}
        if capabilities.is_empty() {
            capabilities=match u.role.as_str() {
                "embedding"|"embed"=>vec!["embedding".into()],
                "rerank"=>vec!["rerank".into()],
                _=>continue,
            };
        }
        if u.protocol == "ollama" {
            row.reasoning_control = registry::ReasoningControl::from_ollama(&value["thinking"]);
        }
        row.capabilities=capabilities;
        row.endpoints.clear();row.kind.clear();
        registry::normalize_upstream_model(row,u);
    }
}
fn probe_diagnosis(error: &Failure) -> Value {
    let reachability = if error.upstream_responded {
        "reachable"
    } else if error.code.as_deref() == Some("UPSTREAM_NETWORK_UNREACHABLE") {
        "unreachable"
    } else {
        "unknown"
    };
    json!({"code":error.code,"reachability":reachability})
}

async fn probe_model(g: &Gateway, u: &Upstream, model: &str) -> Api<()> {
    if provider_runtime::token_images::normalize(u,&mut Model{id:model.into(),..Default::default()}) {
        provider_runtime::token_images::call(g,u,model,false,json!({"prompt":"A mountain at sunrise","n":1}),&[],&[]).await?;
        return Ok(());
    }
    if u.protocol == "pi" {
        let response=provider_runtime::response(g,u,"chat",json!({"model":model,"max_tokens":1,"messages":[{"role":"user","content":"ping"}]})).await?;
        if !response.status().is_success(){return Err(provider_runtime::upstream_failure(response.status().as_u16(),"native provider model test failed"));}
        read_json(response,1<<20).await?;return Ok(());
    }
    let suffix = if u.protocol == "openai_decisions" {
        "/decisions"
    } else if u.protocol == "typesafe" {
        "/systemone"
    } else if u.protocol == "anthropic" {
        "/messages"
    } else {
        "/chat/completions"
    };
    let response = proxy::outgoing(
        g,
        u,
        axum::http::Method::POST,
        format!("{}{suffix}", u.base_url),
        &HeaderMap::new(),
        None,
    )
    .timeout(Duration::from_secs(10))
    .json(&if u.protocol == "openai_decisions" {
        json!({"model":model,"input":"This is a connection check.","questions":[
            {"name":"connected","type":"choice","instructions":"What is this message?",
             "choices":[{"value":"check","description":"Connection check"},{"value":"other","description":"Other"}]}
        ]})
    } else if u.protocol == "typesafe" {
        json!({"model":model,"state":"Connection check","questions":{"connected":{"type":"noul","instructions":"Is this a connection check?"}}})
    } else { json!({"model":model,"max_tokens":1,"messages":[{"role":"user","content":"ping"}]}) })
    .send()
    .await
    .map_err(|error| Failure::upstream_transport(error, &u.id))?;
    if !response.status().is_success() {
        let status = response.status();
        let mut failure = Failure::upstream_http(status, &u.id);
        if matches!(status.as_u16(), 400 | 404 | 409 | 422 | 503) {
            if let Ok(payload) = read_json(response, 16 << 10).await {
                let code = text(&payload["error"], "code");
                let message = payload["error"].as_str().unwrap_or(text(&payload["error"], "message")).to_ascii_lowercase();
                if matches!(code, "model_not_loaded" | "model_not_running")
                    || (message.contains("model") && ["not loaded", "not running", "unloaded"].iter().any(|term| message.contains(term))) {
                    failure.code = Some("MODEL_NOT_LOADED".into());
                }
            }
        }
        return Err(failure);
    }
    if u.protocol == "openai_decisions" {
        let value = read_json(response, 64 << 10).await?;
        let answer = super::openai_decisions::systemone_response(value)?;
        if answer["answers"]["connected"]["choice"] != "check" {
            return Err(Failure::new(502, "OpenAI Decisions connection check returned an invalid choice"));
        }
    }
    Ok(())
}
pub(super) async fn handle(g: &Arc<Gateway>, id: &Identity, request: Request) -> Api<Response> {
    if id.api_key_id.is_some() && !(request.method()=="GET" && ["/api/v1/models","/api/v1/model-domains","/api/v1/auth/me"].contains(&request.uri().path())) {
        return Err(Failure::new(403,"API keys permit inference and model discovery only"));
    }
    g.registry.lock().unwrap().prune_services(Utc::now());
    let path = request.uri().path().to_string();
    let method = request.method().as_str().to_string();
    // OIDC userinfo establishes the owner, but does not expose platform roles.
    // Reuse the controller's verified role check for these administrative APIs;
    // never infer an administrator from a username or a gateway registration.
    let mut scoped_identity = id.clone();
    if !id.admin && (matches!(path.as_str(), "/api/v1/model-residency" | "/api/v1/ollama-preload" | "/api/v1/model-lifecycle" | "/api/v1/inference-queue" | "/api/v1/auto-routing" | "/api/v1/auto-routing/candidates")
        || path.starts_with("/api/v1/inference-queue/")) {
        match crate::identity::verify(request.headers()).await {
            Ok(_) => scoped_identity.admin = true,
            Err(StatusCode::FORBIDDEN) => {}, // ordinary users retain their own queue
            Err(status) => return Err(Failure::new(status.as_u16(), if status == StatusCode::UNAUTHORIZED {
                "VOS access token is invalid or expired"
            } else { "VOS administrator verification is unavailable" })),
        }
    }
    let id = &scoped_identity;
    if path == "/api/v1/ollama-preload" && !id.admin {
        return Err(Failure::new(403, "Ollama preload management requires an administrator"));
    }
    if method=="GET" {if let Some(provider)=path.strip_prefix("/api/v1/provider-catalog/"){let value=g.models_dev.snapshot().detail(provider).ok_or_else(||Failure::new(404,"provider not found"))?;return Ok(Json(value).into_response());}}
    if path=="/api/v1/provider-catalog"&&method=="GET" {return Ok(Json(g.models_dev.snapshot().summary()).into_response());}
    if path=="/api/v1/inference-queue" && method=="GET" {
        if id.owner.is_empty() && !id.admin {return Err(Failure::new(401,"queue inspection requires a verified identity"));}
        return Ok(Json(g.queue.lock().unwrap().snapshot(id)).into_response());
    }
    if let Some(request_id)=path.strip_prefix("/api/v1/inference-queue/") {
        if method=="DELETE" {return Ok(Json(g.queue.lock().unwrap().cancel(id,request_id)?).into_response());}
    }
    if path=="/api/v1/model-lifecycle" && method=="GET" {return Ok(Json(lifecycle::snapshot(g,id).await?).into_response());}
    if path=="/api/v1/ollama-preload" && method=="GET" {
        return Ok(Json(g.preload.snapshot()).into_response());
    }
    if path=="/api/v1/model-residency" && method=="GET" {
        if !id.admin {return Err(Failure::new(403,"residency management requires an administrator"));}
        return Ok(Json(g.residency.snapshot().await).into_response());
    }
    if path=="/api/v1/auto-routing/candidates" && method=="GET" {
        if !id.admin {return Err(Failure::new(403,"Auto candidate management requires an administrator"));}
        let r=g.registry.lock().unwrap();
        let models:Vec<Value>=r.models.values().flatten().filter(|m|r.upstreams.get(&m.upstream_id).is_some_and(|u|u.visible(id))).map(|m|{let mut v=model_view(&r,m,id);v["protocol"]=json!(r.upstreams[&m.upstream_id].protocol);v["auto_endpoints"]=json!(auto::model_endpoints(&r.upstreams[&m.upstream_id],m));v["auto_capabilities"]=json!(auto::model_capabilities(&r.upstreams[&m.upstream_id],m));v}).collect();
        return Ok(Json(json!({"models":models,"domain_catalog":domains::catalog(&r),"capability_routes":auto::capability_routes()})).into_response());
    }
    if path=="/api/v1/auto-routing" && method=="GET" { return Ok(Json(auto::configuration(g,id)?).into_response()); }
    if path == "/api/v1/models" && method == "GET" {
        let (voice, image, binding) = tokio::join!(voice_catalog::models(g, id, request.headers()),
            image_catalog::models(g, id, request.headers()), sharing::binding(g,id,request.headers()));
        let r = g.registry.lock().unwrap();
        let mut models = if image_catalog::deployment_only(id) { vec![] } else { model_views(g, &r, id) };
        models.extend(voice.into_iter().chain(image).map(|row| voice_catalog::metadata(&r, id, row)));
        let shares = if id.admin && id.vos_user && id.api_key_id.is_none() {
            for m in &mut models {m["vos_can_enable"]=json!(binding["can_enable"]==true);}
            sharing::decorate(&r, &mut models)
        } else { Vec::new() };
        return Ok(Json(json!({"models":models,"vos_shares":shares,"vos_binding":binding,"domain_catalog":domains::catalog(&r)})).into_response());
    }
    if method == "GET" {
        let catalog_readiness = readiness::snapshot(g);
        let r = g.registry.lock().unwrap();
        match path.as_str() {
            "/api/v1/auth/me"=>return Ok(Json(json!({"identity":{"sub":id.owner,"username":id.username,"email":id.email,"admin":id.admin},"auth_method":if env("V_ROUTER_AUTH_DISABLED","")=="true"{"auth_disabled"}else if id.api_key_id.is_some(){"api_key"}else if id.vos_user{"vos_oidc"}else if id.admin{"gateway_key"}else{"anonymous"},"permissions":if id.api_key_id.is_some(){vec!["inference","model_discovery"]}else{vec!["inference","management","upstream_resources"]},"resource_isolation":true,"registration_scopes":["public","private"]})).into_response()),
            "/api/v1/upstreams"=>return Ok(Json(json!({"upstreams":upstream_views(&r,id)})).into_response()),
            "/api/v1/model-domains"=>return Ok(Json(json!({"domains":domains::catalog(&r)})).into_response()),
            "/api/v1/status"=>return Ok(Json(json!({"version":version(),"upstreams_total":r.upstreams.values().filter(|u|u.visible(id)).count(),"upstreams_healthy":r.upstreams.values().filter(|u|u.visible(id)&&u.live()).count(),"models":r.list_models(id).len(),"requests_total":g.usage.lock().unwrap().len(),"key_required":env("V_ROUTER_REQUIRE_KEY","")=="true","oidc_enabled":true,"user":id.username,"is_admin":id.admin,"base_urls":gateway_base_urls(),"catalog_readiness":catalog_readiness})).into_response()),
            "/api/v1/model-speed" => {
                let query = request.uri().query().unwrap_or("");
                let required = |name| usage::url_query(query, name).filter(|v| !v.is_empty())
                    .ok_or_else(|| Failure::new(400, "upstream_id and model are required"));
                let upstream = required("upstream_id")?;
                let model = required("model")?;
                let find = |upstream: &str, model: &str| {
                    let u = r.upstreams.get(upstream)?;
                    r.models.get(upstream)?.iter().find(|m| m.id == model && m.visible(u, id))
                        .or_else(|| r.model_by_id(u, model, id))
                };
                let native = if upstream == "auto" && model == "auto" {
                    model.as_str()
                } else {
                    &find(&upstream, &model).ok_or_else(|| Failure::new(404, "model not found"))?.id
                };
                let alias = |key: &str| {
                    if key.starts_with("registered-modelinfer-") { Some(key[11..].to_owned()) }
                    else if key.starts_with("modelinfer-") { Some(format!("registered-{key}")) }
                    else { None }
                };
                let usage = g.usage.lock().unwrap();
                let result = if upstream=="auto" && native=="auto" { usage.speed(&upstream, native, |p| {
                    let u=text(p,"upstream_id");
                    let m=text(p,"model");
                    find(u,m).is_some() || alias(u).is_some_and(|a|r.upstreams.get(&a).is_some_and(|x|x.is_modelinfer()) && find(&a,m).is_some())
                }) } else { usage.upstream_speed(&r.upstreams[&upstream],native) };
                let mut response = Json(result).into_response();
                response.headers_mut().insert("cache-control", "private, no-store".parse().unwrap());
                return Ok(response);
            },
            "/api/v1/usage"=>return Ok(Json(g.usage.lock().unwrap().snapshot(request.uri().query().unwrap_or(""))).into_response()),
            "/api/v1/apidoc"=>{let query=request.uri().query().unwrap_or("");let mut response=Json(documentation(query)).into_response();response.headers_mut().insert("cache-control","no-store".parse().unwrap());response.headers_mut().insert("content-language",if usage::url_query(query,"lang").is_some_and(|s|s.to_ascii_lowercase().starts_with("en")){"en"}else{"zh-CN"}.parse().unwrap());return Ok(response);},
            "/api/v1/openapi.json"=>return Ok(Json(openapi(request.uri().query().unwrap_or(""))).into_response()),
            _=>{}
        }
    }
    let auto_headers = request.headers().clone();
    let bytes = axum::body::to_bytes(request.into_body(), 1 << 20)
        .await
        .map_err(|_| Failure::new(413, "management request body too large"))?;
    let payload: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).map_err(|_| Failure::new(400, "invalid JSON request"))?
    };
    let domain_declarations=domains::declarations(&g.registry.lock().unwrap(),&payload)?;
    if path=="/api/v1/auto-routing" && method=="PUT" { return Ok(Json(auto::configure(g,id,payload)?).into_response()); }
    if path=="/api/v1/auto-routing/test" && method=="POST" { return Ok(Json(auto::resolve(g,id,&payload,&auto_headers).await?).into_response()); }
    if path=="/api/v1/ollama-preload" && method=="PUT" {
        let enabled=payload["enabled"].as_bool().ok_or_else(||Failure::new(422,"enabled must be a boolean"))?;
        g.preload.configure(text(&payload,"role"), enabled)?;
        return Ok(Json(g.preload.snapshot()).into_response());
    }
    if path=="/api/v1/model-residency" && method=="PUT" {
        if !id.admin {return Err(Failure::new(403,"residency management requires an administrator"));}
        let seconds=payload["idle_seconds"].as_u64().ok_or_else(||Failure::new(422,"idle_seconds must be 0..600"))?;
        g.residency.configure(g,seconds)?;
        return Ok(Json(g.residency.snapshot().await).into_response());
    }
    if path=="/api/v1/model-domains" && method=="POST" {return domains::create(g,id,&payload);}
    if path=="/api/v1/models/domains" && method=="PATCH" {return domains::batch(g,id,&payload);}
    if path == "/api/v1/models" && method == "PATCH" {
        if image_catalog::upstream_for(text(&payload, "model")) == Some(text(&payload, "upstream_id")) {
            return voice_catalog::update_metadata(g, id, &auto_headers, &payload).await;
        }
        return update_model(g, id, payload);
    }
    if path == "/api/v1/model-routing" && method == "PUT" {
        if payload.get("vos_shared").is_some() {
            if payload.get("direct").is_some(){return Err(Failure::new(400,"Choose either vos_shared or direct"));}
            return sharing::change(g,id,&auto_headers,&payload).await;
        }
        return model_routing(g, id, &auto_headers, payload).await;
    }
    if path == "/api/v1/registrations" && method == "POST" {
        return register(g, id, payload, false).await;
    }
    if path == "/api/v1/upstreams" && method == "POST"
        || path == "/api/v1/upstreams/probe" && method == "POST"
    {
        let probe = path.ends_with("/probe");
        let mut u = normalize(&payload)?;
        u.owner=id.owner.clone();
        if probe && !text(&payload, "upstream_id").is_empty() {
            let saved = writable(&g.registry.lock().unwrap(), text(&payload, "upstream_id"), id)?;
            if u.api_key.is_empty() && !saved.api_key.is_empty() {
                if u.base_url != saved.base_url || u.protocol != saved.protocol {
                    return Err(Failure::new(400, "upstream address or protocol changed; enter an API key to test"));
                }
                u.api_key = saved.api_key.clone();
            }
            if u.protocol == "anthropic" && u.protocol == saved.protocol && u.base_url == saved.base_url {
                if payload["auth_mode"].is_null() {
                    u.auth_mode = saved.auth_mode;
                }
                if u.auth_mode == saved.auth_mode && u.api_key == saved.api_key {
                    u.detected_auth_mode = saved.detected_auth_mode;
                }
            }
        }
        if probe && u.protocol == "pi" && !text(&payload,"upstream_id").is_empty() {
            let saved=writable(&g.registry.lock().unwrap(),text(&payload,"upstream_id"),id)?;
            u.owner=saved.owner.clone();
            let changed=u.base_url!=saved.base_url || u.provider!=saved.provider || saved.protocol!="pi";
            if changed && text(&payload,"api_key").is_empty() && u.provider_credentials.is_null() {return Err(Failure::new(400,"native provider changed; enter provider credentials to test"));}
            if !changed && u.provider_credentials.is_null(){u.provider_credentials=saved.provider_credentials;}
        }
        if u.name.is_empty() && !probe {
            return Err(Failure::new(400, "name is required"));
        }
        let fetched = if u.protocol == "paddleocr" {
            paddle_models(&payload, Vec::new()).map(|mut models| {
                for model in &mut models { registry::normalize_upstream_model(model, &u); }
                models
            })
        } else if u.protocol == "async_task" {
            let model = text(&payload, "model");
            if model.is_empty() || u.async_task.is_none() {
                return Err(Failure::new(
                    400,
                    "async_task requires model and task configuration",
                ));
            }
            Ok(async_models(&payload))
        } else {
            configured_models(g, &mut u).await
        };
        if probe {
            let details = fetched.as_ref().map(|ms| ms.iter().map(|m| json!({"id":m.id,"kind":m.kind,"capabilities":m.capabilities,"endpoints":m.endpoints,"owned_by":m.owned_by})).collect::<Vec<_>>()).unwrap_or_default();
            let mut report = json!({"ok":fetched.is_ok(),"base_url":u.base_url,"model_prefix":u.display_prefix(),"protocol":u.protocol,"auth_mode":u.auth_mode,"detected_auth_mode":u.detected_auth_mode,"effective_auth_mode":u.effective_auth_mode(),"models":fetched.as_ref().map(|ms|ms.iter().map(|m|m.id.clone()).collect::<Vec<_>>()).unwrap_or_default(),"model_details":details,"error":fetched.as_ref().err().map(|e|e.message.as_str()).unwrap_or_default()});
            if let Err(error) = &fetched {
                report["diagnosis"] = probe_diagnosis(error);
            } else if u.protocol == "paddleocr" {
                report["diagnosis"] = json!({"code":null,"reachability":"unknown"});
            } else if u.protocol != "pi" && u.protocol != "async_task" {
                report["diagnosis"] = json!({"code":null,"reachability":"reachable"});
            }
            let test = text(&payload, "test_model");
            if !test.is_empty() && u.protocol != "paddleocr" {
                match probe_model(g, &u, test).await {
                    Ok(()) => {
                        report["test_ok"] = json!(true);
                        report["test_diagnosis"] = json!({"code":null,"reachability":"reachable"});
                    }
                    Err(error) => {
                        report["test_diagnosis"] = probe_diagnosis(&error);
                        report["test_error"] = json!(error.message);
                    }

                }
            }
            return Ok(Json(report).into_response());
        }
        let models = match fetched {
            Ok(m) => {
                u.healthy = true;
                m
            }
            Err(e) if payload["allow_probe_failure"] == true && u.protocol != "paddleocr" => {
                u.healthy = true;
                u.last_error = e.message;
                if text(&payload, "test_model").is_empty() {
                    vec![]
                } else {
                    vec![Model {
                        id: text(&payload, "test_model").into(),
                        kind: "unknown".into(),
                        ..Default::default()
                    }]
                }
            }
            Err(e) => return Err(e),
        };
        let models = select_models(&payload, models)?;
        u.owner = id.owner.clone();
        u.source = "api".into();
        let mut r = g.registry.lock().unwrap();
        let slug = u
            .name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let slug = slug.trim_matches('-');
        let slug = if slug.is_empty() { "upstream" } else { slug };
        u.id = slug.into();
        let mut serial = 2;
        while r.upstreams.contains_key(&u.id) || r.registration_owners.contains_key(&u.id) {
            u.id = format!("{slug}-{serial}");
            serial += 1;
        }
        let key = u.id.clone();
        r.put(u, models);
        domains::apply(&mut r,&key,&domain_declarations);
        r.persist(&g.state_path)
            .map_err(|_| Failure::new(500, "cannot persist upstream"))?;
        return Ok((StatusCode::CREATED, Json(view(&r, &r.upstreams[&key], id))).into_response());
    }
    if let Some(tail) = path.strip_prefix("/api/v1/upstreams/") {
        let (key, action) = tail.split_once('/').unwrap_or((tail, ""));
        // Split the URL before decoding: a slash inside an ID is not an action separator.
        let decoded = percent_encoding::percent_decode_str(key)
            .decode_utf8()
            .map_err(|_| Failure::new(400, "invalid upstream ID"))?;
        let key = decoded.as_ref();
        let mut u = {
            let r = g.registry.lock().unwrap();
            writable(&r, key, id)?
        };
        if action == "routing" && method == "PUT" {
            let mut policy: registry::Routing = serde_json::from_value(payload)
                .map_err(|_| Failure::new(400, "invalid routing policy"))?;
            if !(0..=1000).contains(&policy.weight) || policy.max_inflight > 100000 {
                return Err(Failure::new(400, "invalid routing limits"));
            }
            // Direct routing also bypasses admission and model budgets for every
            // model on managed upstreams, so only administrators may enable it
            // there. API-created external upstreams remain owner-configurable.
            let already_direct = g
                .registry
                .lock()
                .unwrap()
                .routing
                .get(key)
                .is_some_and(|policy| policy.direct);
            if policy.direct && !already_direct && u.source != "api" && !id.admin {
                return Err(Failure::new(
                    403,
                    "direct routing for this upstream requires an administrator",
                ));
            }
            policy.weight = policy.weight.max(1);
            let mut r = g.registry.lock().unwrap();
            r.routing.insert(key.into(), policy.clone());
            r.persist(&g.state_path)
                .map_err(|_| Failure::new(500, "cannot persist routing"))?;
            return Ok(Json(
                json!({"routing":policy,"inflight":r.inflight.get(key).copied().unwrap_or(0)}),
            )
            .into_response());
        }
        if u.source != "api" {
            return Err(Failure::new(
                409,
                "only API-created upstreams can be changed here",
            ));
        }
        if method == "DELETE" && action.is_empty() {
            provider_runtime::forget(g,&u);
            let mut r = g.registry.lock().unwrap();
            r.upstreams.remove(key);
            r.models.remove(key);
            r.model_domains.retain(|model,_|!model.starts_with(&format!("{key}/")));
            r.resources.retain(|v| text(v, "upstream") != key);
            r.persist(&g.state_path)
                .map_err(|_| Failure::new(500, "cannot persist upstream deletion"))?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if method == "PUT" && action.is_empty() {
            let mut updated = payload.clone();
            for (key, existing) in [
                ("kind", u.kind.as_str()),
                ("visibility", u.visibility.as_str()),
            ] {
                if text(&updated, key).is_empty() {
                    updated[key] = json!(existing);
                }
            }
            let mut replacement = normalize(&updated)?;
            if replacement.name.is_empty() {
                return Err(Failure::new(400, "name is required"));
            }
            let native_target_changed=replacement.protocol=="pi" && (u.protocol!="pi" || replacement.base_url!=u.base_url || replacement.provider!=u.provider);
            if native_target_changed && replacement.api_key.is_empty() && replacement.provider_credentials.is_null() {
                return Err(Failure::new(400,"native provider changed; enter provider credentials"));
            }
            if replacement.protocol=="pi" && !native_target_changed && replacement.provider_credentials.is_null() {
                replacement.provider_credentials=u.provider_credentials.clone();
            }
            replacement.id = u.id.clone();
            replacement.owner = u.owner.clone();
            replacement.source = u.source.clone();
            replacement.created_at = u.created_at;
            let auth_target_changed = replacement.base_url != u.base_url || replacement.protocol != u.protocol;
            if replacement.api_key.is_empty() && !native_target_changed {
                if auth_target_changed && !u.api_key.is_empty()
                    && (u.protocol == "anthropic" || replacement.protocol == "anthropic")
                {
                    return Err(Failure::new(400, "upstream address or protocol changed; enter an API key"));
                }
                replacement.api_key = u.api_key.clone();
            }
            if !auth_target_changed && replacement.protocol == "anthropic" {
                if payload["auth_mode"].is_null() { replacement.auth_mode = u.auth_mode; }
                if replacement.auth_mode == u.auth_mode && replacement.api_key == u.api_key {
                    replacement.detected_auth_mode = u.detected_auth_mode;
                }
            }
            u = replacement;
        } else if !(method == "POST" && action == "refresh") {
            return Err(Failure::new(405, "method not allowed"));
        }
        let probed = if u.protocol == "paddleocr" {
            let r = g.registry.lock().unwrap();
            let previous = r.upstreams.get(key).filter(|old| old.protocol == "paddleocr")
                .and_then(|_| r.models.get(key)).cloned().unwrap_or_default();
            paddle_models(&payload, previous)?
        } else if u.protocol == "async_task" {
            if action == "refresh" {
                g.registry
                    .lock()
                    .unwrap()
                    .models
                    .get(key)
                    .cloned()
                    .unwrap_or_default()
            } else {
                async_models(&payload)
            }
        } else {
            match configured_models(g, &mut u).await {
                Ok(rows) => rows,
                Err(error) if payload["allow_probe_failure"] == true => {
                    u.last_error = error.message;
                    if text(&payload, "test_model").is_empty() {
                        vec![]
                    } else {
                        vec![Model {
                            id: text(&payload, "test_model").into(),
                            ..Default::default()
                        }]
                    }
                }
                Err(error) => return Err(error),
            }
        };
        let models = if action == "refresh" && payload.get("models").is_none() {
            let previous = g.registry.lock().unwrap().models.get(key).cloned().unwrap_or_default();
            if previous.is_empty() {
                probed
            } else {
                let ids: std::collections::BTreeSet<_> = previous.iter().map(|m| m.id.as_str()).collect();
                probed.into_iter().filter(|m| ids.contains(m.id.as_str())).map(|mut model| {
                    if let Some(old)=previous.iter().find(|old|old.id==model.id && old.metadata_override) {
                        model.kind=old.kind.clone();model.capabilities=old.capabilities.clone();model.endpoints=old.endpoints.clone();model.reasoning_control=old.reasoning_control.clone();model.metadata_override=true;
                    }
                    model
                }).collect()
            }
        } else {
            select_models(&payload, probed)?
        };
        u.healthy = true;
        if payload["allow_probe_failure"] != true {
            u.last_error.clear();
        }
        let mut r = g.registry.lock().unwrap();
        r.put(u, models);
        domains::apply(&mut r,key,&domain_declarations);
        r.persist(&g.state_path)
            .map_err(|_| Failure::new(500, "cannot persist upstream"))?;
        return Ok(Json(view(&r, &r.upstreams[key], id)).into_response());
    }
    if let Some(tail) = path.strip_prefix("/api/v1/registrations/") {
        let (key, action) = tail.split_once('/').unwrap_or((tail, ""));
        if action=="heartbeat" && method=="POST" {
            if key == ocr::V_LENS_AUTO_UPSTREAM && !id.admin {
                return Err(Failure::new(403, "V-Lens Auto registration requires an administrator"));
            }
            if payload.get("healthy").is_some_and(|v|!v.is_boolean()) {return Err(Failure::new(400,"healthy must be a boolean"));}
            if !text(&payload,"service_id").is_empty() && key!=format!("registered-{}",text(&payload,"service_id")) {return Err(Failure::new(400,"heartbeat service_id does not match registration"));}
            if let Some(response)=heartbeat(g,id,key,&payload)? {return Ok(response);}
            if payload["healthy"]==false {return Ok(Json(json!({"upstream_id":key,"status":"removed","registration_required":true})).into_response());}
            if !text(&payload,"service_id").is_empty() && !text(&payload,"base_url").is_empty() {
                return register(g,id,payload,true).await;
            }
            let mut error=Failure::new(404,"service is offline; register again or send a complete registration heartbeat");error.code=Some("REGISTRATION_REQUIRED".into());return Err(error);
        }

        let mut r = g.registry.lock().unwrap();
        let u=writable(&r,key,id).map_err(|_|Failure::new(404,"registration not found"))?;
        if u.source!="registered" {return Err(Failure::new(409,"upstream is not a registration"));}
        if action.is_empty() && method == "DELETE" {
            r.upstreams.remove(key);
            r.models.remove(key);
            r.registered_metadata_defaults.remove(key);
            r.persist(&g.state_path)
                .map_err(|_| Failure::new(500, "cannot persist registration"))?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
    }
    Err(Failure::new(404, "unknown API endpoint"))
}
fn heartbeat(g:&Gateway,id:&Identity,key:&str,payload:&Value)->Api<Option<Response>> {
    let mut r=g.registry.lock().unwrap();
    if !r.upstreams.contains_key(key) {return Ok(None);}
    let mut u=writable(&r,key,id)?;
    if u.source!="registered" {return Err(Failure::new(409,"upstream is not a registration"));}
    if payload["healthy"]==false {
        r.upstreams.remove(key);r.models.remove(key);
        r.registered_metadata_defaults.remove(key);
        return Ok(Some(Json(json!({"upstream_id":key,"status":"removed","registration_required":true})).into_response()));
    }
    let timeout=ttl(payload)?;
    u.healthy=true;u.expires_at=Some(Utc::now()+chrono::Duration::seconds(timeout));
    r.upstreams.insert(key.into(),u.clone());r.breaker.remove(key);
    Ok(Some(Json(json!({"upstream_id":key,"status":"online","expires_at":u.expires_at,"heartbeat_timeout_seconds":timeout,"heartbeat_after_seconds":timeout/3})).into_response()))
}
fn ttl(v: &Value) -> Api<i64> {
    let timeout=v.get("heartbeat_timeout_seconds").filter(|v|!v.is_null()).or_else(||v.get("ttl_seconds"));
    if timeout.is_some_and(|v|!v.is_null() && v.as_i64().is_none()) {return Err(Failure::new(400,"heartbeat_timeout_seconds must be an integer"));}
    if !v["heartbeat_timeout_seconds"].is_null() && !v["ttl_seconds"].is_null() && v["heartbeat_timeout_seconds"]!=v["ttl_seconds"] {
        return Err(Failure::new(400,"conflicting heartbeat timeout fields"));
    }
    let timeout=timeout.and_then(Value::as_i64).filter(|n|*n!=0).unwrap_or(90);
    if !(30..=3600).contains(&timeout) {Err(Failure::new(400,"heartbeat timeout must be 30..3600 seconds"))} else {Ok(timeout)}
}

async fn register(g: &Gateway, id: &Identity, p: Value, recovery: bool) -> Api<Response> {
    let domain_declarations=domains::declarations(&g.registry.lock().unwrap(),&p)?;
    let service = text(&p, "service_id");
    if service.is_empty()
        || service.len() > 96
        || !service
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        || !service.as_bytes()[0].is_ascii_alphanumeric()
    {
        return Err(Failure::new(400, "invalid service_id"));
    }
    let ttl = ttl(&p)?;
    let mut u = normalize(&p)?;
    u.id = format!("registered-{service}");
    u.name = if u.name.is_empty() {
        service.into()
    } else {
        u.name
    };
    u.kind = "registered".into();
    u.source = "registered".into();
    u.model_prefix = "registered".into();
    if service == ocr::V_LENS_AUTO_MODEL {
        if !id.admin {
            return Err(Failure::new(403, "V-Lens Auto registration requires an administrator"));
        }
        let models = p["models"].as_array();
        if u.protocol != "paddleocr" || u.base_url != ocr::V_LENS_AUTO_ORIGIN
            || u.api_key.is_empty() || !text(&p, "model").is_empty()
            || !models.is_some_and(|models| matches!(models.as_slice(), [model] if model["id"] == ocr::V_LENS_AUTO_MODEL))
        {
            return Err(Failure::new(400, "invalid V-Lens Auto OCR registration"));
        }
    }
    u.owner = id.owner.clone();
    u.healthy = true;
    u.expires_at = Some(Utc::now() + chrono::Duration::seconds(ttl));
    if u.visibility == "private" && id.owner.is_empty() {
        return Err(Failure::new(401, "private registration requires identity"));
    }
    if let Some(policy) = p.get("scheduler").filter(|p| !p.is_null()) {
        if !id.admin {
            return Err(Failure::new(
                403,
                "scheduler policy requires administrator approval",
            ));
        }
        let mut policy = policy.clone();
        if let Some(app) = policy.get("app_id") {
            if !app.as_str().is_some_and(|s| !s.is_empty() && s.len()<=128 &&
                s.bytes().all(|c|c.is_ascii_alphanumeric() || b"._-".contains(&c))) {
                return Err(Failure::new(400,"invalid scheduler app_id"));
            }
        }
        if !REGISTRATION_SCHEDULER_MODES.contains(&text(&policy, "mode")) {
            return Err(Failure::new(400, "invalid scheduler mode"));
        }
        if policy["mode"] == "permit"
            && (text(&policy, "executor_id").is_empty() || policy["completion"] != "synchronous")
        {
            return Err(Failure::new(
                400,
                "permit requires executor and synchronous completion",
            ));
        }
        policy["upstream_url"] = json!(u.base_url);
        u.scheduler = Some(policy);
    }
    {
        let r = g.registry.lock().unwrap();
        if r.registration_owners.get(&u.id).is_some_and(|owner|owner!=&id.owner) && !id.admin {
            return Err(Failure::new(409,"service_id belongs to another owner"));
        }
        if let Some(old) = r.upstreams.get(&u.id) {
            if old.source != "registered" || !old.manageable(id) {
                return Err(Failure::new(
                    409,
                    "service_id belongs to another owner or source",
                ));
            }
        }
    }
    if u.detects_auth() {
        let r = g.registry.lock().unwrap();
        if let Some(previous) = r.upstreams.get(&u.id).filter(|old|
            old.base_url == u.base_url && old.protocol == u.protocol && old.api_key == u.api_key)
        {
            if p["auth_mode"].is_null() { u.auth_mode = previous.auth_mode; }
            if u.auth_mode == previous.auth_mode { u.detected_auth_mode = previous.detected_auth_mode; }
        }
    }
    let mut items = p["models"].as_array().cloned().unwrap_or_default();
    if !text(&p, "model").is_empty() {
        items.push(json!({"id":p["model"],"model_kind":p["model_kind"]}));
    }
    if u.protocol == "paddleocr" && items.len() != 1 {
        return Err(Failure::new(400, "PaddleOCR Serving requires exactly one model per upstream"));
    }
    let explicit = !items.is_empty();
    let mut models = if explicit {
        items
            .iter()
            .map(|m| Model {
                id: if text(m, "id").is_empty() {
                    text(m, "model")
                } else {
                    text(m, "id")
                }
                .into(),
                kind: if text(m, "model_kind").is_empty() {
                    text(&p, "model_kind")
                } else {
                    text(m, "model_kind")
                }
                .into(),
                capabilities: strings(&m["capabilities"]),
                endpoints: strings(&m["endpoints"]),
                reasoning_control: registry::ReasoningControl::parse(&m["reasoning_control"]),
                owned_by: text(m, "owned_by").into(),
                ..Default::default()
            })
            .collect()
    } else {
        configured_models(g, &mut u).await?
    };
    if explicit && u.detects_auth() && u.detected_auth_mode.is_none() {
        // Explicit declarations still work when the server has no model-list API.
        let _ = configured_models(g, &mut u).await;
    }
    let declared = models.clone();
    if explicit && u.protocol == "ollama" {
        enrich_ollama_models(g, &u, &mut models).await;
    }
    for m in &mut models {
        if m.id.is_empty() {
            return Err(Failure::new(400, "registered model id is required"));
        }
        if m.capabilities.is_empty() && m.endpoints.is_empty() {
            models_dev::enrich_model(g, &u, m);
        }
        // Explicit declarations override discovery, with per-model maps last.
        // A capability override without endpoints must infer a fresh interface.
        let own = declared.iter().find(|row| row.id == m.id);
        let mut caps_override = false;
        let mut endpoints_override = false;
        if p["capabilities"].as_array().is_some_and(|v| !v.is_empty()) {
            m.capabilities = strings(&p["capabilities"]);
            caps_override = true;
        }
        if p["endpoints"].as_array().is_some_and(|v| !v.is_empty()) {
            m.endpoints = strings(&p["endpoints"]);
            endpoints_override = true;
        }
        if explicit {
            if let Some(own) = own {
                if !own.capabilities.is_empty() { m.capabilities = own.capabilities.clone(); caps_override = true; }
                if !own.endpoints.is_empty() { m.endpoints = own.endpoints.clone(); endpoints_override = true; }
                if !own.kind.is_empty() { m.kind = own.kind.clone(); }
            }
        }
        if p["model_capabilities"][&m.id].as_array().is_some_and(|v| !v.is_empty()) {
            m.capabilities = strings(&p["model_capabilities"][&m.id]);
            caps_override = true;
        }
        if p["model_endpoints"][&m.id].as_array().is_some_and(|v| !v.is_empty()) {
            m.endpoints = strings(&p["model_endpoints"][&m.id]);
            endpoints_override = true;
        }
        if caps_override && !endpoints_override { m.endpoints.clear(); m.kind.clear(); }
        m.endpoints = m.endpoints.iter().map(|s| registry::endpoint(s)).collect();
        m.endpoints.sort();
        m.endpoints.dedup();
        m.capabilities.sort();
        m.capabilities.dedup();
        registry::normalize_upstream_model(m, &u);
        if explicit && m.endpoints.is_empty() {
            return Err(Failure::new(
                400,
                "registered models must declare endpoints",
            ));
        }
        if m.kind.is_empty() {
            m.kind = "unknown".into();
        }
        if !["chat", "embedding", "unknown"].contains(&m.kind.as_str()) {
            return Err(Failure::new(400, "invalid registered model kind"));
        }
    }
    // A recovery snapshot restores discovery, not an old configuration over
    // persisted UI/API edits (including a generated model key).
    let restoring = recovery && g.registry.lock().unwrap().registration_owners.contains_key(&u.id);
    let mut access_settings=vec![];
    for model in models.iter().filter(|_| !restoring) {
        if let Some(value)=p.get("model_access_keys").and_then(|keys|keys.get(&model.id)).or_else(||p.get("access_key")) {
            access_settings.push((format!("{}/{}",u.id,model.id),value.clone()));
        }
    }
    if !access_settings.is_empty() {
        if !id.vos_user {return Err(Failure::new(403,"registering access keys requires a VOS account token"));}
        api_keys::owner(g,&id.owner).await?;
    }
    let mut r = g.registry.lock().unwrap();
    // Recheck ownership after discovery and account verification, which await I/O.
    if r.registration_owners.get(&u.id).is_some_and(|owner|owner!=&id.owner) && !id.admin {
        return Err(Failure::new(409,"service_id belongs to another owner"));
    }
    let access=if access_settings.is_empty(){json!({})}else{api_keys::configure_models(g,&id.owner,access_settings)?};
    let key = u.id.clone();
    // An explicit registration scheduling choice updates the same flag edited
    // by PUT upstreams/{id}/routing. An omitted choice retains that flag.
    if !(recovery && r.routing.contains_key(&key)) {
        if let Some(policy) = p.get("scheduler").filter(|p| !p.is_null()) {
            r.routing.entry(key.clone()).or_default().direct = policy["mode"] == "direct";
        }
    }
    if u.scheduler.as_ref().is_some_and(|policy| policy["mode"] == "direct") {
        u.scheduler = None;
    }
    r.put(u, models);
    if !restoring {domains::apply(&mut r,&key,&domain_declarations);}
    r.breaker.remove(&key);
    r.persist(&g.state_path).map_err(|_|Failure::new(500,"cannot persist service ownership"))?;
    let mut response=Json(json!({"upstream":view(&r,&r.upstreams[&key],id),"upstream_id":key,"status":"online","heartbeat_timeout_seconds":ttl,"heartbeat_after_seconds":ttl/3,"model_access_keys":access["model_access_keys"]})).into_response();
    response.headers_mut().insert("cache-control","no-store".parse().unwrap());
    Ok(response)
}
fn gateway_base_urls() -> Value {
    json!({
        "internal": "http://v-scheduler:8080/v1",
        "compatibility_aliases": ["http://v-scheduler-gateway:8080/v1", "http://v-router:8080/v1", "http://v-router-backend:8080/v1"],
        "lan": format!("http://<vos-host>:{}/v1", env("V_ROUTER_HOST_PORT", "22888")),
        "same_origin": "/api/com.ictrek.v-scheduler/v1"
    })
}
fn documentation(query: &str) -> Value {
    let english =
        usage::url_query(query, "lang").is_some_and(|s| s.to_ascii_lowercase().starts_with("en"));
    let source = if english {
        include_str!("../../../api/router-documentation-en.json")
    } else {
        include_str!("../../../api/router-documentation-zh-CN.json")
    };
    let mut doc: Value = serde_json::from_str(source).expect("validated gateway documentation");
    doc["version"] = json!(version());
    doc["base_urls"] = gateway_base_urls();
    doc["key_required"] = json!(env("V_ROUTER_REQUIRE_KEY", "") == "true");
    doc["oidc_enabled"] = json!(env("V_ROUTER_AUTH_DISABLED", "") != "true");
    doc
}
fn openapi(query: &str) -> Value {
    let english =
        usage::url_query(query, "lang").is_some_and(|s| s.to_ascii_lowercase().starts_with("en"));
    let mut document: Value = serde_json::from_str(if english {
        include_str!("../../../api/router-openapi-en.json")
    } else {
        include_str!("../../../api/router-openapi-zh-CN.json")
    })
    .expect("validated Router OpenAPI");
    document["info"]["version"] = json!(version());
    document
}
