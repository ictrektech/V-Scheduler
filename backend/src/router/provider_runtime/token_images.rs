use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
const HOST: &str = "token-plan.cn-beijing.maas.aliyuncs.com";
const MODELS: [&str; 5] = [
    "qwen-image-3.0-pro",
    "wan2.7-image",
    "wan2.7-image-pro",
    "qwen-image-2.0",
    "qwen-image-2.0-pro",
];
pub(in crate::router) fn supports(u: &Upstream) -> bool {
    (u.protocol == "pi" && u.provider == "qwen-token-plan-cn")
        || (matches!(u.protocol.as_str(), "openai" | "chat_completions" | "pi")
            && reqwest::Url::parse(&u.base_url)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .as_deref()
                == Some(HOST))
}
pub(in crate::router) fn normalize(u: &Upstream, m: &mut Model) -> bool {
    if !supports(u) || !MODELS.contains(&m.id.as_str()) || m.metadata_override {
        return false;
    }
    m.kind = "unknown".into();
    m.capabilities = vec!["image_generation".into(), "image_edit".into()];
    m.endpoints = vec!["images/generations".into(), "images/edits".into()];
    m.reasoning_control = None;
    true
}
pub(in crate::router) fn enrich(u: &Upstream, rows: &mut Vec<Model>) {
    if !supports(u) {
        return;
    }
    for id in MODELS {
        if !rows.iter().any(|m| m.id == id) {
            rows.push(Model {
                id: id.into(),
                ..Default::default()
            });
        }
    }
    for m in rows {
        normalize(u, m);
    }
}
fn payload(
    model: &str,
    edit: bool,
    mut v: Value,
    bytes: &[u8],
    parts: &[proxy::Part],
) -> Api<Value> {
    let mut images = Vec::new();
    if !parts.is_empty() {
        v = json!({});
        for p in parts {
            let data = &bytes[p.start..p.end];
            let key = p.name.as_str();
            if matches!(key, "image" | "image[]" | "images" | "images[]") {
                let header = String::from_utf8_lossy(&p.header).to_ascii_lowercase();
                let mime = header
                    .lines()
                    .find_map(|l| l.strip_prefix("content-type:").map(str::trim))
                    .unwrap_or("");
                let mime = match mime {
                    "image/jpeg" | "image/png" | "image/webp" | "image/bmp" | "image/gif" => mime,
                    _ if data.starts_with(b"\x89PNG") => "image/png",
                    _ if data.starts_with(b"\xff\xd8") => "image/jpeg",
                    _ if data.get(8..12) == Some(b"WEBP") => "image/webp",
                    _ => "",
                };
                if data.is_empty() {
                    return Err(Failure::new(400, "empty reference image"));
                }
                images.push(if mime.is_empty() {
                    String::from_utf8_lossy(data).to_string()
                } else {
                    format!("data:{mime};base64,{}", STANDARD.encode(data))
                });
            } else {
                let s = std::str::from_utf8(data)
                    .map_err(|_| Failure::new(400, "invalid form field"))?;
                v[key] = match key {
                    "parameters" | "n" | "seed" | "watermark" | "prompt_extend" | "stream"
                    | "enable_interleave" => serde_json::from_str(s)
                        .map_err(|_| Failure::new(400, "invalid image parameter"))?,
                    _ => json!(s),
                };
            }
        }
    }
    let prompt = text(&v, "prompt");
    if prompt.trim().is_empty() {
        return Err(Failure::new(400, "prompt is required"));
    }
    if v["stream"] == true
        || v.get("mask").is_some()
        || !matches!(v["response_format"].as_str(), None | Some("url"))
    {
        return Err(Failure::new(
            400,
            "Token Plan supports non-streaming URL output and unmasked edits",
        ));
    }
    for key in ["image", "images"] {
        if let Some(img) = v.get(key) {
            for item in img
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(img))
            {
                images.push(
                    item.as_str()
                        .ok_or_else(|| Failure::new(400, "expected image URL or data URI"))?
                        .to_owned(),
                );
            }
        }
    }
    if edit == images.is_empty() {
        return Err(Failure::new(
            400,
            "use /images/edits with at least one image, /images/generations without images",
        ));
    }
    let mut content = Vec::new();
    for image in images {
        if !(image.starts_with("https://")
            || image.starts_with("http://")
            || image.starts_with("data:image/") && image.contains(";base64,"))
        {
            return Err(Failure::new(400, "invalid image URL or data URI"));
        }
        content.push(json!({"image":image}));
    }
    content.push(json!({"text":prompt}));
    let mut params = v.get("parameters").cloned().unwrap_or(json!({}));
    if !params.is_object() {
        return Err(Failure::new(400, "parameters must be an object"));
    }
    for k in [
        "size",
        "n",
        "seed",
        "negative_prompt",
        "watermark",
        "prompt_extend",
        "enable_interleave",
        "max_images",
        "thinking_mode",
    ] {
        if let Some(x) = v.get(k) {
            params[k] = x.clone()
        }
    }
    if let Some(size) = params["size"].as_str() {
        if size == "auto" {
            params.as_object_mut().unwrap().remove("size");
        } else {
            params["size"] = json!(size.replace(['x', 'X', '×'], "*"));
        }
    }
    Ok(
        json!({"model":model,"input":{"messages":[{"role":"user","content":content}]},"parameters":params}),
    )
}
pub(in crate::router) async fn call(
    g: &Gateway,
    u: &Upstream,
    model: &str,
    edit: bool,
    v: Value,
    bytes: &[u8],
    parts: &[proxy::Part],
) -> Api<reqwest::Response> {
    let body = payload(model, edit, v, bytes, parts)?;
    let base = u.base_url.trim_end_matches('/');
    let base = if base.is_empty() {
        "https://token-plan.cn-beijing.maas.aliyuncs.com"
    } else {
        ["/compatible-mode/v1", "/api/v1", "/v1"]
            .iter()
            .find_map(|s| base.strip_suffix(s))
            .unwrap_or(base)
    };
    let response = g
        .client
        .post(format!(
            "{base}/api/v1/services/aigc/multimodal-generation/generation"
        ))
        .bearer_auth(provider_key_from_env(u, &["QWEN_TOKEN_PLAN_CN_API_KEY"])?)
        .json(&body)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| {
            Failure::new(
                if e.is_timeout() { 504 } else { 502 },
                "Token Plan image request failed",
            )
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(upstream_failure(
            status.as_u16(),
            "Token Plan image request rejected; check plan, model, inputs and quota",
        ));
    }
    let reply = read_json(response, 4 << 20).await?;
    let mut data = vec![];
    for c in reply["output"]["choices"].as_array().into_iter().flatten() {
        for item in c["message"]["content"].as_array().into_iter().flatten() {
            if let Some(url) = item["image"]
                .as_str()
                .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            {
                data.push(json!({"url":url}));
            }
        }
    }
    if data.is_empty() {
        return Err(Failure::new(502, "Token Plan returned no image URL"));
    }
    Ok(native_stream::response(200,"application/json",json!({"created":Utc::now().timestamp(),"data":data,"usage":reply["usage"],"request_id":reply["request_id"]}).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_scope_and_edit_validation() {
        let mut u = Upstream {
            protocol: "openai".into(),
            base_url: format!("https://{HOST}/compatible-mode/v1"),
            ..Default::default()
        };
        assert!(supports(&u));
        u.base_url = format!("https://{HOST}.example.org/v1");
        assert!(!supports(&u));
        for bad in [
            json!({}),
            json!({"prompt":"paint"}),
            json!({"prompt":"paint","image":"file:///tmp/a"}),
            json!({"prompt":"paint","image":"https://example.org/i","mask":"x"}),
            json!({"prompt":"paint","image":"https://example.org/i","parameters":[]}),
        ] {
            assert!(payload("m", true, bad, &[], &[]).is_err());
        }
        let v=payload("m",true,json!({"prompt":"paint","images":["data:image/png;base64,YQ==","https://example.org/i"],"parameters":{"n":1,"watermark":false},"n":2}),&[],&[]).unwrap();
        assert_eq!(v["parameters"], json!({"n":2,"watermark":false}));
        assert_eq!(v["input"]["messages"][0]["content"][2]["text"], "paint");
    }
}
