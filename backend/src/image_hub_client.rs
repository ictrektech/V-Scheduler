use axum::{
    extract::OriginalUri,
    http::{HeaderMap, StatusCode, Uri, header, uri::Authority},
    response::{IntoResponse, Response},
};
use std::path::Path;

fn forwarded<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let first = headers.get(name)?.to_str().ok()?.split(',').next()?.trim();
    (!first.is_empty()).then_some(first)
}

fn download_base(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    let host: Authority = forwarded(headers, "x-forwarded-host")
        .or_else(|| forwarded(headers, "host"))
        .or_else(|| uri.authority().map(Authority::as_str))?
        .parse()
        .ok()?;
    if !host
        .as_str()
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    {
        return None;
    }
    let scheme = forwarded(headers, "x-forwarded-proto")
        .or_else(|| uri.scheme_str())
        .filter(|scheme| matches!(*scheme, "http" | "https"))
        .unwrap_or("http");
    let path = uri.path().strip_suffix("/image-hub.sh")?;
    let prefix = forwarded(headers, "x-forwarded-prefix")
        .unwrap_or_default()
        .trim_end_matches('/');
    let prefix_valid = prefix.is_empty() || prefix.starts_with('/');
    if !prefix_valid
        || !prefix
            .bytes()
            .chain(path.bytes())
            .all(|byte| byte.is_ascii_alphanumeric() || b"/%._~-".contains(&byte))
        || prefix
            .split('/')
            .chain(path.split('/'))
            .any(|segment| matches!(segment, "." | ".."))
    {
        return None;
    }
    let include_prefix = !prefix.is_empty() && !path.starts_with(&format!("{prefix}/"));
    Some(format!(
        "{scheme}://{host}{}{path}",
        if include_prefix { prefix } else { "" }
    ))
}

pub async fn bootstrap(path: &Path, OriginalUri(uri): OriginalUri, headers: HeaderMap) -> Response {
    let Ok(source) = tokio::fs::read_to_string(path).await else {
        return (StatusCode::NOT_FOUND, "image-hub.sh not found\n").into_response();
    };
    let base = download_base(&headers, &uri).unwrap_or_default();
    (
        [
            (header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        source.replace("__IMAGE_HUB_CLIENT_BASE__", &base),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_uses_the_public_embedded_path_and_rejects_shell_metacharacters() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "internal:38120".parse().unwrap());
        headers.insert("x-forwarded-host", "vos.example:8443".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        headers.insert(
            "x-forwarded-prefix",
            "/app/com.ictrek.v-scheduler".parse().unwrap(),
        );
        for path in [
            "/image-hub/image-hub.sh",
            "/app/com.ictrek.v-scheduler/image-hub/image-hub.sh",
        ] {
            assert_eq!(
                download_base(&headers, &path.parse().unwrap()).as_deref(),
                Some("https://vos.example:8443/app/com.ictrek.v-scheduler/image-hub")
            );
        }
        headers.insert("x-forwarded-prefix", "/bad'prefix".parse().unwrap());
        assert_eq!(
            download_base(&headers, &"/image-hub/image-hub.sh".parse().unwrap()),
            None
        );
    }
}
