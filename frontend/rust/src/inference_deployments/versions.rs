use super::{State, Value, field, json, pretty, values};
use std::collections::BTreeSet;

pub(super) fn reference(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| field(&v["name"]))
}

pub(super) fn current(form: &Value, manifest: &Value) -> Option<Vec<Value>> {
    let base = manifest["images"].as_array()?;
    let overrides: Vec<Value> = serde_json::from_str(field(&form["image_overrides_text"])).ok()?;
    if overrides.is_empty() {
        return Some(base.clone());
    }
    (overrides.len() == base.len() && overrides.iter().all(|v| !reference(v).is_empty()))
        .then_some(overrides)
}

pub(super) fn choices<'a>(catalog: &'a Value, original: &Value) -> (&'a str, Vec<&'a str>) {
    let name = reference(original);
    let versions = |e: &'a Value| values(&e["versions"]).iter().filter_map(Value::as_str);
    let columns = |image: &str| {
        values(catalog)
            .iter()
            .filter(|e| versions(e).any(|v| v == image))
            .map(|e| field(&e["column"]))
            .collect::<BTreeSet<_>>()
    };
    let matched = columns(name);
    if matched.len() != 1 || matched.contains("") {
        return ("", vec![]);
    }
    let col = *matched.first().unwrap();
    let refs = values(catalog)
        .iter()
        .filter(|e| e["column"] == col)
        .flat_map(versions)
        .filter(|s| columns(s).len() == 1)
        .collect::<BTreeSet<_>>();
    (col, refs.into_iter().collect())
}

pub(super) fn choose(s: &mut State, i: usize, next: &str) {
    let m = s.manifest();
    let Some(mut images) = current(&s.form, &m) else {
        return;
    };
    let Some(item) = images.get_mut(i) else {
        return;
    };
    if !choices(&s.catalog, &m["images"][i]).1.contains(&next) {
        return;
    }
    let old = reference(item).to_string();
    if item.is_object() {
        item["name"] = json!(next)
    } else {
        *item = json!(next)
    }
    let original = reference(&m["images"][i]);
    for spec in values(&m["configs"]) {
        let k = field(&spec["name"]);
        if spec["default"] == original && s.form["configs"][k] == old && !original.is_empty() {
            s.form["configs"][k] = json!(next);
        }
    }
    s.form["image_overrides_text"] = if images == values(&m["images"]) {
        json!("[]")
    } else {
        pretty(&json!(images), "[]")
    };
}

#[test]
fn exact_column_only() {
    let mut data =
        json!([{"column":"E","versions":["r:a","r:b"]},{"column":"F","versions":["r:x","r:y"]}]);
    assert_eq!(choices(&data, &json!("r:a")), ("E", vec!["r:a", "r:b"]));
    assert_eq!(choices(&data, &json!("other:a")).0, "");
    data[1]["versions"] = json!(["r:a", "r:z"]);
    assert_eq!(choices(&data, &json!("r:a")).0, "");
    assert_eq!(choices(&data, &json!("r:b")).1, vec!["r:b"]);
}

#[test]
fn preserves_manual_config_and_arch_after_reopening() {
    let mut s = State::default();
    let manifest = json!({"images":[{"name":"r:a","arch":"arm64"},"other:x"],
        "configs":[{"name":"IMAGE","default":"r:a"},{"name":"CUSTOM","default":"r:a"}]});
    s.cards = vec![
        json!({"model_id":"c","versions":[{"version":"1","manifest_json":manifest.to_string()}]}),
    ];
    s.form = json!({"card_id":"c","version":"1","image_overrides_text":"[]","configs":{"IMAGE":"r:a","CUSTOM":"own:v"}});
    s.catalog = json!([{"column":"B","versions":["r:a","r:b"]},{"column":"E","versions":["r:x"]}]);
    choose(&mut s, 0, "r:x");
    assert_eq!(s.form["image_overrides_text"], "[]");
    choose(&mut s, 0, "r:b");
    let mut restored: State = serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
    assert_eq!(
        current(&restored.form, &manifest).unwrap(),
        vec![json!({"name":"r:b","arch":"arm64"}), json!("other:x")]
    );
    assert_eq!(
        restored.form["configs"],
        json!({"IMAGE":"r:b","CUSTOM":"own:v"})
    );
    choose(&mut restored, 0, "r:a");
    assert_eq!(restored.form["image_overrides_text"], "[]");
}
