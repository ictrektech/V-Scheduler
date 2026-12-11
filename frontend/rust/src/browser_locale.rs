use crate::field;
use serde_json::{Value, json};

const LOCALES: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ru", "Русский"),
    ("fr", "Français"),
];

fn normalize(value: &Value) -> Option<&'static str> {
    let tag = value
        .as_str()?
        .trim()
        .replace('_', "-")
        .to_ascii_lowercase();
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if language == "zh" {
        return Some(
            if parts.any(|part| matches!(part, "tw" | "hk" | "mo" | "hant")) {
                "zh-TW"
            } else {
                "zh-CN"
            },
        );
    }
    LOCALES
        .iter()
        .find(|(id, _)| *id == language)
        .map(|(id, _)| *id)
}
fn preferences(value: &Value) -> &'static str {
    LOCALES
        .iter()
        .find(|(id, _)| value == *id)
        .map(|(id, _)| *id)
        .unwrap_or("auto")
}
fn locales(items: &Value) -> impl Iterator<Item = &Value> {
    items.as_array().into_iter().flatten()
}
fn legacy(items: &Value) -> Option<&'static str> {
    for raw in locales(items) {
        if let Some(value) = raw.as_str()
            && let Ok(decoded) = serde_json::from_str::<Value>(value)
        {
            if let Some(locale) = normalize(decoded.get("value").unwrap_or(&decoded)) {
                return Some(locale);
            }
        } else if let Some(locale) = normalize(raw) {
            return Some(locale);
        }
    }
    None
}
pub(crate) fn execute(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    match field(&input["operation"]) {
        "options" => json!(LOCALES),
        "normalize" => json!(normalize(&input["value"])),
        "preference" => json!(preferences(&input["value"])),
        _ => {
            let preference = preferences(&input["preferred"]);
            let locale = if preference == "auto" {
                normalize(&input["platform"])
                    .or_else(|| legacy(&input["legacy"]))
                    .or_else(|| locales(&input["browser"]).find_map(normalize))
                    .unwrap_or("en")
            } else {
                preference
            };
            json!({"locale":locale,"preference":preference})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_platform_then_legacy_and_honors_manual_choice() {
        let mut input = json!({"preferred":"auto","platform":"zh-Hant-HK","legacy":["{\"value\":\"fr-FR\"}"],"browser":["ja"]});
        assert_eq!(execute(input.to_string().as_bytes())["locale"], "zh-TW");
        input["platform"] = Value::Null;
        assert_eq!(execute(input.to_string().as_bytes())["locale"], "fr");
        input["preferred"] = json!("ru");
        assert_eq!(execute(input.to_string().as_bytes())["locale"], "ru");
    }
}
