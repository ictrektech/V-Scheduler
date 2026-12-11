use serde_json::{Value, json};
use std::fmt::Write;

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn field(value: &Value) -> String {
    escape(value.as_str().unwrap_or_default())
}

pub(crate) fn render(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let labels = &input["labels"];
    let label = |key: &str| field(&labels[key]);
    if input["view"] == "panel" {
        return json!(format!(
            r#"<section class="panel diagnostic-logs"><div class="section-head"><h2>{}</h2><div><button type="button" class="quiet" data-diagnostic-copy>{}</button><button type="button" class="quiet" data-diagnostic-clear>{}</button></div></div><p>{}</p><div data-diagnostic-rows></div></section>"#,
            label("heading"),
            label("copy"),
            label("clear"),
            label("description"),
        ));
    }
    let rows = input["rows"].as_array();
    if rows.is_none_or(Vec::is_empty) {
        return json!(format!(r#"<p class="empty">{}</p>"#, label("empty")));
    }
    let mut html = format!(
        r#"<div class="diagnostic-scroll"><table><thead><tr><th>{}</th><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>"#,
        label("time"),
        label("event"),
        label("stage"),
        label("count"),
    );
    for row in rows.unwrap().iter().rev() {
        write!(
            html,
            "<tr><td>{}</td><td>{}<small>{}</small></td><td><code>{}</code></td><td>{}</td></tr>",
            field(&row["time"]),
            field(&row["event"]),
            field(&row["code"]),
            field(&row["stage"]),
            row["count"].as_u64().unwrap_or_default(),
        )
        .unwrap();
    }
    html.push_str("</tbody></table></div>");
    json!(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_latest_events_first_and_escapes_text() {
        let input = json!({"rows":[
            {"time":"early","event":"first","code":"A","stage":"a","count":1},
            {"time":"recent","event":"<test> & data","code":"B","stage":"b","count":2},
        ]});
        let markup = render(input.to_string().as_bytes());
        let markup = markup.as_str().unwrap();
        assert!(markup.find("recent").unwrap() < markup.find("early").unwrap());
        assert!(markup.contains("&lt;test&gt; &amp; data"));
        assert!(markup.contains("<td><code>b</code></td><td>2</td>"));
    }
}
