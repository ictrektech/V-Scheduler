use serde_json::{Value, json};

pub fn series(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return json!({"invalid":true});
    };
    let Some(points) = input["points"].as_array() else {
        return json!({"invalid":true});
    };
    let Some(metric) = input["metric"].as_str() else {
        return json!({"invalid":true});
    };
    let width = input["width"].as_f64().unwrap_or(700.0);
    let height = input["height"].as_f64().unwrap_or(130.0);
    let max = points
        .iter()
        .filter_map(|point| point[metric].as_f64())
        .fold(0.0_f64, f64::max);
    let mut dots = Vec::new();
    let mut segments = Vec::new();
    let mut segment = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let Some(value) = point[metric].as_f64() else {
            if !segment.is_empty() {
                segments.push(std::mem::take(&mut segment));
            }
            continue;
        };
        let x = if points.len() == 1 {
            width / 2.0
        } else {
            8.0 + index as f64 / (points.len() - 1) as f64 * (width - 16.0)
        };
        let ratio = if max > 0.0 { value / max } else { 0.0 };
        let y = height - 8.0 - ratio * (height - 16.0);
        let dot =
            json!({"x":format!("{x:.2}"), "y":format!("{y:.2}"), "index":index, "value":value});
        dots.push(dot.clone());
        segment.push(dot);
    }
    if !segment.is_empty() {
        segments.push(segment);
    }
    json!({"dots":dots,"segments":segments,"max":max})
}
