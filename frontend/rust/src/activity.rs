use serde_json::{Value, json};

const RESOURCES: [&str; 4] = [
    "cpu_millicores",
    "memory_mib",
    "gpu_slots",
    "gpu_memory_mib",
];

pub(super) fn budget(permit: &Value) -> Value {
    let parent = permit["parent_task_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty());
    let base = if parent && permit["delegated_resources"].is_object() {
        &permit["delegated_resources"]
    } else {
        &permit["resources"]
    };
    let Some(placements) = permit["placements"]
        .as_array()
        .filter(|placements| !placements.is_empty())
    else {
        return base.clone();
    };
    // This is a display total. Admission still checks the resources on each node.
    Value::Object(
        RESOURCES
            .into_iter()
            .map(|key| {
                let base = base[key].as_f64().unwrap_or_default();
                let additional: f64 = placements
                    .iter()
                    .map(|placement| placement["resources"][key].as_f64().unwrap_or_default())
                    .sum();
                (key.to_owned(), json!(base + additional))
            })
            .collect(),
    )
}

pub(super) fn occupancy(value: &Value) -> Option<f64> {
    let start = value["createdMs"].as_f64()?;
    // A lease deadline does not stand in for an actual release time.
    let end = match value["state"].as_str()? {
        "released" => value["releasedMs"].as_f64()?,
        "active" | "suspect" => value["nowMs"].as_f64()?,
        _ => return None,
    };
    (end >= start).then_some(end - start)
}

pub(super) fn duration(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|value| value.is_finite() && *value >= 0.0) else {
        return "—".into();
    };
    if ms < 1000.0 {
        return format!("{:.0} ms", ms.round());
    }
    if ms < 60_000.0 {
        let seconds = ms / 1000.0;
        return if ms >= 10_000.0 {
            format!("{:.0} s", seconds.round())
        } else if matches!(seconds.fract(), 0.25 | 0.75) {
            // Match the browser's decimal tie handling for the existing display.
            format!("{:.1} s", (seconds * 10.0).round() / 10.0)
        } else {
            format!("{seconds:.1} s")
        };
    }
    if ms < 3_600_000.0 {
        return format!(
            "{:.0} m {:.0} s",
            (ms / 60_000.0).floor(),
            (ms % 60_000.0 / 1000.0).floor()
        );
    }
    format!(
        "{:.0} h {:.0} m",
        (ms / 3_600_000.0).floor(),
        (ms % 3_600_000.0 / 60_000.0).floor()
    )
}

pub(crate) fn calculate(bytes: &[u8]) -> Value {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    match value["kind"].as_str() {
        Some("budget") => budget(&value["permit"]),
        Some("occupancy") => json!(occupancy(&value)),
        Some("elapsed") => json!(duration(occupancy(&value))),
        Some("duration") => json!(duration(value["ms"].as_f64())),
        _ => {
            let items = value["items"].as_array().map_or(&[][..], Vec::as_slice);
            json!(
                items
                    .iter()
                    .map(|item| json!({
                        "budget":budget(&item["permit"]),"duration":duration(occupancy(item))
                    }))
                    .collect::<Vec<_>>()
            )
        }
    }
}
