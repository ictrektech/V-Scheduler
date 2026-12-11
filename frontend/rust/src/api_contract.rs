use crate::{escape_markup, field};
use serde_json::{Value, json};
use std::{collections::HashSet, fmt::Write};

fn resolve<'a>(spec: &'a Value, value: &'a Value) -> &'a Value {
    value["$ref"]
        .as_str()
        .and_then(|reference| reference.strip_prefix('#'))
        .filter(|reference| reference.starts_with('/'))
        .and_then(|reference| spec.pointer(reference))
        .unwrap_or(value)
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

struct Row {
    path: String,
    required: bool,
    kind: String,
    description: String,
}

fn rows(
    spec: &Value,
    value: &Value,
    path: &str,
    required: bool,
    known: &mut HashSet<String>,
    result: &mut Vec<Row>,
) {
    let reference = value["$ref"].as_str();
    if let Some(reference) = reference {
        if !known.insert(reference.to_owned()) {
            result.push(Row {
                path: path.into(),
                required,
                kind: reference.into(),
                description: String::new(),
            });
            return;
        }
    }
    let schema = resolve(spec, value);
    let choices = schema.get("oneOf").or_else(|| schema.get("anyOf"));
    let kind = match &schema["type"] {
        Value::String(kind) => kind.clone(),
        Value::Array(kinds) => kinds.iter().map(field).collect::<Vec<_>>().join(" | "),
        _ if schema["properties"].is_object() => "object".into(),
        _ if choices.is_some() => "union".into(),
        _ => "JSON".into(),
    };
    let mut description: Vec<String> = schema["description"]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .into_iter()
        .collect();
    for key in [
        "enum",
        "const",
        "default",
        "minimum",
        "maximum",
        "minLength",
        "maxLength",
        "format",
    ] {
        if let Some(value) = schema.get(key) {
            description.push(format!("{key}={value}"));
        }
    }
    result.push(Row {
        path: path.into(),
        required,
        kind,
        description: description.join(" · "),
    });
    for (name, value) in entries(&schema["properties"]) {
        let required = array(&schema["required"])
            .iter()
            .any(|item| item == name.as_str());
        rows(
            spec,
            value,
            &format!("{path}.{name}"),
            required,
            known,
            result,
        );
    }
    if let Some(item) = schema
        .get("items")
        .filter(|item| !item.is_null() && *item != false)
    {
        rows(spec, item, &format!("{path}[*]"), false, known, result);
    }
    if schema["additionalProperties"].is_object() {
        rows(
            spec,
            &schema["additionalProperties"],
            &format!("{path}.{{key}}"),
            false,
            known,
            result,
        );
    }
    for (index, branch) in array(choices.unwrap_or(&schema["allOf"]))
        .iter()
        .enumerate()
    {
        rows(
            spec,
            branch,
            &format!("{path} [{}]", index + 1),
            required,
            known,
            result,
        );
    }
    if let Some(reference) = reference {
        known.remove(reference);
    }
}

fn schema_rows(spec: &Value, schema: &Value, required: bool) -> Vec<Row> {
    let mut result = Vec::new();
    rows(
        spec,
        schema,
        "$",
        required,
        &mut HashSet::new(),
        &mut result,
    );
    result
}

fn example(output: &mut String, value: &Value) {
    let json = serde_json::to_string_pretty(value).unwrap();
    write!(
        output,
        r#"<pre class="ep-example">{}</pre>"#,
        escape_markup(&json)
    )
    .unwrap();
}

pub(crate) fn operation(spec: &Value, operation: &Value, zh: bool) -> String {
    if operation.is_null() {
        return String::new();
    }
    let labels = if zh {
        [
            "字段",
            "类型",
            "要求",
            "说明",
            "必填",
            "可选",
            "请求字段",
            "响应字段",
            "无响应正文",
            "完整操作契约（JSON）",
        ]
    } else {
        [
            "Field",
            "Type",
            "Requirement",
            "Description",
            "Required",
            "Optional",
            "Request fields",
            "Response fields",
            "No response body",
            "Complete operation contract (JSON)",
        ]
    };
    let required = |value: bool| if value { labels[4] } else { labels[5] };
    let escape = |value: &Value| escape_markup(field(value));
    let table = |output: &mut String, schema: &Value, necessary: bool| {
        output.push_str(r#"<table class="fields"><thead><tr>"#);
        for label in &labels[..4] {
            write!(output, "<th>{label}</th>").unwrap();
        }
        output.push_str("</tr></thead><tbody>");
        for row in schema_rows(spec, schema, necessary) {
            write!(
                output,
                "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_markup(&row.path),
                escape_markup(&row.kind),
                required(row.required),
                escape_markup(&row.description)
            )
            .unwrap();
        }
        output.push_str("</tbody></table>");
    };
    let mut output = String::from(r#"<div class="api-contract">"#);
    for parameter in array(&operation["parameters"]) {
        let parameter = resolve(spec, parameter);
        let necessary = parameter["required"] == true;
        write!(
            output,
            "<p><code>{} · {}</code> {} ({})</p>",
            escape(&parameter["in"]),
            escape(&parameter["name"]),
            escape(&parameter["description"]),
            required(necessary)
        )
        .unwrap();
        table(&mut output, &parameter["schema"], necessary);
    }
    let body = resolve(spec, &operation["requestBody"]);
    for (media, value) in entries(&body["content"]) {
        write!(
            output,
            "<details><summary>{} · {}</summary>",
            labels[6],
            escape_markup(media)
        )
        .unwrap();
        table(&mut output, &value["schema"], body["required"] == true);
        if let Some(value) = value.get("example") {
            example(&mut output, value);
        }
        output.push_str("</details>");
    }
    for (status, response) in entries(&operation["responses"]) {
        let response = resolve(spec, response);
        let description = escape(&response["description"]);
        write!(
            output,
            "<details><summary>{} · {}</summary><p>{description}</p>",
            labels[7],
            escape_markup(status)
        )
        .unwrap();
        if response["content"]
            .as_object()
            .is_none_or(|content| content.is_empty())
        {
            let content = if status == "204" {
                labels[8]
            } else {
                &description
            };
            write!(output, "<p>{content}</p>").unwrap();
        }
        for (media, value) in entries(&response["content"]) {
            write!(output, "<p><code>{}</code></p>", escape_markup(media)).unwrap();
            table(&mut output, &value["schema"], true);
            if let Some(value) = value.get("example") {
                example(&mut output, value);
            }
        }
        output.push_str("</details>");
    }
    write!(output, "<details><summary>{}</summary>", labels[9]).unwrap();
    example(&mut output, operation);
    output.push_str("</details></div>");
    output
}

pub(crate) fn render(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let spec = &input["spec"];
    let zh = field(&input["language"])
        .to_ascii_lowercase()
        .starts_with("zh");
    match field(&input["mode"]) {
        "resolve" => resolve(spec, &input["schema"]).clone(),
        "rows" => json!(schema_rows(spec,&input["schema"],true).into_iter().map(|row| json!({
            "path":row.path,"required":row.required,"type":row.kind,"description":row.description
        })).collect::<Vec<_>>()),
        "paths" => Value::Object(
            entries(&spec["paths"])
                .map(|(path, methods)| {
                    let operations = entries(methods)
                        .filter(|(method, _)| {
                            matches!(
                                method.as_str(),
                                "get"
                                    | "put"
                                    | "post"
                                    | "patch"
                                    | "delete"
                                    | "head"
                                    | "options"
                                    | "trace"
                            )
                        })
                        .map(|(method, contract)| {
                            (method.clone(), json!(operation(spec, contract, zh)))
                        })
                        .collect();
                    (path.clone(), Value::Object(operations))
                })
                .collect(),
        ),
        _ => json!(operation(spec, &input["operation"], zh)),
    }
}
