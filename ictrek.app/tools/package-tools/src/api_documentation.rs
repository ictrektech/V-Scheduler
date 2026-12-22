use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
const GATEWAY_EN: &str = "api/router-openapi-en.json";
const GATEWAY_ZH: &str = "api/router-openapi-zh-CN.json";
const CONTROLLER: &str = "api/openapi-v1.json";
const WEIGHTS: &str = "api/model-management.openapi.json";
type Operations = BTreeSet<(String, String)>;

fn members(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn operations(spec: &Value) -> Operations {
    members(&spec["paths"])
        .flat_map(|(path, verbs)| {
            members(verbs).filter_map(move |(method, _)| {
                METHODS
                    .contains(&method.as_str())
                    .then(|| (method.clone(), path.replace("...}", "}")))
            })
        })
        .collect()
}

fn documented(endpoints: impl Iterator<Item = Value>) -> Result<Operations> {
    endpoints
        .map(|row| {
            Ok((
                row["method"]
                    .as_str()
                    .context("missing method")?
                    .to_ascii_lowercase(),
                row["path"]
                    .as_str()
                    .context("missing path")?
                    .replace("...}", "}"),
            ))
        })
        .collect()
}

fn source_routes(source: &str) -> Operations {
    let route = Regex::new(r#"\.route\(\s*"([^"]+)"\s*,"#).unwrap();
    let token = Regex::new(r#""(?:\\.|[^"\\])*"|[a-zA-Z_][a-zA-Z_0-9]*|[()]"#).unwrap();
    let mut routes = Operations::new();
    for route_match in route.captures_iter(source) {
        let path = &route_match[1];
        let expression = &source[route_match.get(0).unwrap().end()..];
        let mut depth = 0;
        let mut tokens = token.find_iter(expression).peekable();
        while let Some(item) = tokens.next() {
            match item.as_str() {
                "(" => depth += 1,
                ")" if depth == 0 => break,
                ")" => depth -= 1,
                method if depth == 0 && METHODS.contains(&method) => {
                    if let Some(next) = tokens.peek()
                        && next.as_str() == "("
                        && expression[item.end()..next.start()].trim().is_empty()
                    {
                        routes.insert((method.into(), path.into()));
                    }
                }
                _ => {}
            }
        }
    }
    routes
}

fn structural(value: &Value) -> Value {
    match value {
        Value::Object(_) => Value::Object(
            members(value)
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "description" | "summary" | "example" | "examples"
                    )
                })
                .map(|(k, v)| (k.clone(), structural(v)))
                .collect(),
        ),
        Value::Array(children) => Value::Array(children.iter().map(structural).collect()),
        _ => value.clone(),
    }
}

fn verify_refs(document: &Value, value: &Value) -> Result<()> {
    if let Some(pointer) = value["$ref"].as_str().and_then(|r| r.strip_prefix('#'))
        && pointer.starts_with('/')
    {
        ensure!(
            document.pointer(pointer).is_some(),
            "unresolved schema reference {pointer}"
        );
    }
    for child in members(value).map(|(_, v)| v).chain(items(value)) {
        verify_refs(document, child)?;
    }
    Ok(())
}

fn verify_routes(label: &str, actual: &Operations, expected: &Operations) -> Result<()> {
    ensure!(
        actual == expected,
        "{label}: missing {:?}, extra {:?}",
        expected.difference(actual).collect::<Vec<_>>(),
        actual.difference(expected).collect::<Vec<_>>()
    );
    Ok(())
}

fn json_schema(response: &Value) -> &Value {
    &response["content"]["application/json"]["schema"]
}

fn has_fields(value: &Value) -> bool {
    value.as_object().is_some_and(|object| !object.is_empty())
}

pub(super) fn verify(root: &Path) -> Result<()> {
    let load = |path: &str| -> Result<Value> {
        serde_json::from_slice(&fs::read(root.join(path)).with_context(|| path.to_owned())?)
            .with_context(|| format!("invalid JSON in {path}"))
    };
    let controller = load(CONTROLLER)?;
    let weights = load(WEIGHTS)?;
    let en = load(GATEWAY_EN)?;
    let zh = load(GATEWAY_ZH)?;
    let gateway = documented(items(&load("api/router-routes.json")?).cloned())?;
    let en_guide = load("api/router-documentation-en.json")?;
    let zh_guide = load("api/router-documentation-zh-CN.json")?;
    for (lang, spec, guide) in [("en", &en, &en_guide), ("zh-CN", &zh, &zh_guide)] {
        verify_routes(lang, &operations(spec), &gateway)?;
        let guide = documented(
            items(&guide["groups"])
                .flat_map(|group| items(&group["endpoints"]))
                .cloned(),
        )?;
        verify_routes(&format!("{lang} guide"), &guide, &gateway)?;
    }
    for (path, verbs) in members(&en["paths"]) {
        for (method, operation) in members(verbs).filter(|(m, _)| METHODS.contains(&m.as_str())) {
            for field in ["requestBody", "responses"] {
                ensure!(
                    structural(&operation[field]) == structural(&zh["paths"][path][method][field]),
                    "bilingual {field} mismatch for {method} {path}"
                );
            }
        }
    }
    ensure!(
        structural(&en["components"]["schemas"]) == structural(&zh["components"]["schemas"]),
        "bilingual component schema mismatch"
    );
    for path in [
        "/v1/models",
        "/v1/chat/completions",
        "/v1/messages",
        "/v1/responses",
        "/v1/completions",
        "/v1/embeddings",
        "/v1/rerank",
        "/v1/decisions",
        "/v1/systemone",
    ] {
        let method = if path == "/v1/models" { "get" } else { "post" };
        let operation = &en["paths"][path][method];
        ensure!(
            has_fields(json_schema(&operation["responses"]["200"])),
            "missing native protocol response for {method} {path}"
        );
        if method == "post" {
            let request = &operation["requestBody"];
            ensure!(
                request["required"] == true && json_schema(request)["$ref"].as_str().is_some(),
                "missing typed inference request for {path}"
            );
        }
    }
    ensure!(
        en["paths"]["/v1/messages"]["post"]["responses"]["200"]["content"]
            .get("text/event-stream")
            .is_some(),
        "messages must declare SSE"
    );
    for spec in [&en, &zh, &controller, &weights] {
        verify_refs(spec, spec)?;
    }
    let management = items(&en_guide["groups"])
        .find(|g| g["id"] == "manage")
        .context("missing management API group")?;
    for row in items(&management["endpoints"]) {
        let method = row["method"]
            .as_str()
            .context("missing management method")?
            .to_ascii_lowercase();
        let path = row["path"].as_str().context("missing management path")?;
        let mut success = members(&en["paths"][path][&method]["responses"])
            .filter(|(code, _)| code.starts_with('2'))
            .peekable();
        ensure!(
            success.peek().is_some(),
            "missing success response for {method} {path}"
        );
        for (code, response) in success {
            if code == "204" {
                ensure!(
                    !has_fields(&response["content"]),
                    "204 must not declare a body for {method} {path}"
                );
            } else {
                ensure!(
                    has_fields(json_schema(response)),
                    "missing management response schema for {method} {path}"
                );
            }
        }
    }
    for path in ["/api/v1/upstreams/{id}", "/api/v1/registrations/{id}"] {
        ensure!(
            en["paths"][path]["delete"]["responses"]
                .get("204")
                .is_some(),
            "deletion must document 204 for {path}"
        );
    }
    ensure!(
        en["paths"]["/api/v1/upstreams"]["post"]["responses"]
            .get("201")
            .is_some(),
        "upstream creation must document 201"
    );
    let bootstrap = "/image-hub/image-hub.sh";
    let controller_source = "backend/src/controller.rs";
    let index = fs::read_to_string(root.join("docs/api-reference.md"))?;
    ensure!(
        source_routes(&fs::read_to_string(root.join(controller_source))?)
            .contains(&("get".into(), bootstrap.into()))
            && index.contains(&format!("| GET | `{bootstrap}` |")),
        "Image Registry bootstrap must have both a registered route and a download contract"
    );
    for (source, spec, excluded) in [
        (
            controller_source,
            &controller,
            &["/setup", "/openapi.json", "/health", bootstrap][..],
        ),
        (
            "backend/src/modelhub/mod.rs",
            &weights,
            &["/health", "/openapi.json", "/docs"][..],
        ),
    ] {
        let public = |routes: Operations| {
            routes
                .into_iter()
                .filter(|(_, p)| !excluded.contains(&p.as_str()))
                .collect()
        };
        verify_routes(
            source,
            &public(source_routes(&fs::read_to_string(root.join(source))?)),
            &public(operations(spec)),
        )?;
        for (method, path) in operations(spec) {
            let responses = &spec["paths"][&path][&method]["responses"];
            let mut success = members(responses)
                .filter(|(code, _)| code.starts_with('2'))
                .peekable();
            if path == "/node-sources/modelinfer/{id}/control" {
                ensure!(
                    responses.get("501").is_some() && success.peek().is_none(),
                    "reserved control must not advertise execution"
                );
            }
            for (code, response) in success.filter(|(code, _)| *code != "204") {
                if path == "/backups/{id}" && method == "get" { ensure!(response["content"]["application/octet-stream"]["schema"]["format"] == "binary", "backup download must be binary"); continue; }
                let schema = json_schema(response);
                ensure!(
                    has_fields(schema)
                        && schema != &serde_json::json!({"$ref":"#/components/schemas/Envelope"}),
                    "missing operation-specific {code} response for {method} {path}"
                );
            }
        }
    }
    for document in [&en, &controller, &weights] {
        for (method, path) in operations(document) {
            ensure!(
                index.contains(&format!("| {} | `{path}` |", method.to_ascii_uppercase())),
                "reference index missing {method} {path}"
            );
        }
    }
    println!(
        "API documentation: {} gateway operations, controller and weights routes, and bilingual schemas agree.",
        gateway.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chained_handlers_are_counted_without_treating_nested_calls_as_methods() {
        let source = r#"Router::new().route("/x", get(make_handler(post(a, ")"))).post(b)).route("/y", put(c))"#;
        assert_eq!(
            source_routes(source),
            BTreeSet::from([
                ("get".into(), "/x".into()),
                ("post".into(), "/x".into()),
                ("put".into(), "/y".into()),
            ])
        );
    }
}
