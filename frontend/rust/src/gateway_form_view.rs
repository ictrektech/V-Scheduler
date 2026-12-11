use crate::{escape_markup as esc, field, model_options};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn choices(options: &Value, values: &Value, labels: &Value) -> String {
    let selected: HashSet<_> = items(values).iter().map(field).collect();
    let known: HashSet<_> = items(options)
        .iter()
        .map(|option| field(&option[0]))
        .collect();
    let rows = items(options)
        .iter()
        .map(|row| (field(&row[0]), field(&row[1]), false))
        .chain(
            items(values)
                .iter()
                .map(field)
                .filter(|id| !known.contains(id))
                .map(|id| (id, id, true)),
        );
    let mut html = String::new();
    for (id, key, disabled) in rows {
        let checked = if selected.contains(id) {
            " checked"
        } else {
            ""
        };
        let disabled = if disabled { " disabled" } else { "" };
        let label = labels.get(key).and_then(Value::as_str).unwrap_or(key);
        write!(html,r#"<label class="check"><input type="checkbox" value="{}"{checked}{disabled}/><span data-option-label="{}">{}</span></label>"#,esc(id),esc(key),esc(label)).unwrap();
    }
    html
}

const KINDS: &[(&str, &str)] = &[
    ("", "自动（按接口/能力推断）"),
    ("chat", "对话"),
    ("embedding", "Embedding"),
    ("unknown", "由上游决定"),
];

fn kinds(active: &str, labels: &Value) -> String {
    let mut html = String::new();
    for &(kind, key) in KINDS {
        let selected = if kind == active { " selected" } else { "" };
        let label = labels.get(key).and_then(Value::as_str).unwrap_or(key);
        write!(
            html,
            r#"<option value="{kind}"{selected}>{}</option>"#,
            esc(label)
        )
        .unwrap();
    }
    html
}

fn models(input: &Value) -> Value {
    let previous: HashMap<_, _> = items(&input["previous"])
        .iter()
        .map(|model| (field(&model["id"]), model))
        .collect();
    let preserve = input["preserve"] == true
        && (previous.is_empty() || previous.values().any(|model| model["selected"] != true));
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    let mut html = String::new();
    let labels = &input["labels"];
    let label = |key: &str| esc(labels.get(key).and_then(Value::as_str).unwrap_or(key));
    for raw in items(&input["models"]) {
        let id = raw.as_str().unwrap_or_else(|| field(&raw["id"]));
        if id.is_empty() || !seen.insert(id) {
            continue;
        }
        let prior = previous.get(id).copied();
        let effective = prior.unwrap_or(raw);
        let mut draft = json!({"kind":effective["kind"],"capabilities":effective["capabilities"],"endpoints":effective["endpoints"]});
        if prior.is_none() && draft["kind"] == "unknown" {
            draft["kind"] = json!("");
        }
        let mut model = model_options::metadata(&draft, field(&input["protocol"]));
        model["id"] = json!(id);
        model["metadata_override"] = json!(effective["metadata_override"] == true);
        let checked = if !preserve || prior.is_some_and(|previous| previous["selected"] == true) {
            " checked"
        } else {
            ""
        };
        let id = esc(id);
        write!(html,r#"<div class="model-choice" data-model="{id}"><label class="check"><input data-model-select type="checkbox" value="{id}"{checked}/><span class="mono">{id}</span></label>
            <div class="model-meta"><select class="uf-model-kind" title="{}">{}</select>
                <details><summary>{}</summary><div class="uf-model-caps metadata-choices">{}</div></details>
                <details><summary>{}</summary><div class="uf-model-endpoints metadata-choices">{}</div></details></div></div>"#,
            label("模型类型"),kinds(field(&model["kind"]),labels),
            label("模型能力"),choices(&input["capabilities"],&model["capabilities"],labels),
            label("支持接口"),choices(&input["endpoints"],&model["endpoints"],labels)).unwrap();
        models.push(model);
    }
    json!({"models":models,"html":html})
}

fn providers(input: &Value) -> Value {
    let mut html = format!(
        "<option value=\"\">{}</option>",
        esc(field(&input["custom"]))
    );
    let registration = input["register"] == true;
    for provider in items(&input["providers"]) {
        if registration
            && provider["protocol"] == "pi"
            && field(&provider["registrationProtocol"]).is_empty()
        {
            continue;
        }
        let name = esc(field(&provider["name"]));
        let label = if provider["nativeOnly"] == true {
            format!("{name} · {}", esc(field(&input["native"])))
        } else {
            name
        };
        write!(
            html,
            r#"<option value="{}">{label}</option>"#,
            esc(field(&provider["id"]))
        )
        .unwrap();
    }
    json!(html)
}

pub(crate) fn render(bytes: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(bytes).unwrap_or_default();
    match field(&input["operation"]) {
        "choices" => json!(choices(
            &input["options"],
            &input["values"],
            &input["labels"]
        )),
        "kinds" => json!(kinds(field(&input["kind"]), &input["labels"])),
        "models" => models(&input),
        "providers" => providers(&input),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprobe_retains_selection_metadata_and_escapes_model_names() {
        let result = models(&json!({
            "models":["renamed",{"id":"<test>","kind":"unknown"}],"protocol":"openai","preserve":true,
            "previous":[{"id":"renamed","kind":"embedding","endpoints":["embeddings"],"selected":false},
                {"id":"<test>","selected":true,"kind":"chat","capabilities":["chat"],"metadata_override":true}],
        }));
        assert_eq!(result["models"][0]["kind"], "embedding");
        assert_eq!(result["models"][1]["metadata_override"], true);
        let html = field(&result["html"]);
        assert!(html.contains("value=\"renamed\"/>"));
        assert!(html.contains("value=\"&lt;test&gt;\" checked/>"));
        assert!(!html.contains("<test>"));
    }
}
