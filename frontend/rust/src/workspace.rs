// Snapshot totals are intentionally read-only. Only task state cards change filters.
use crate::escape_markup;
use std::fmt::Write;

pub(crate) fn metrics(html: &mut String, entries: &[(&str, Option<usize>, &str)]) {
    html.push_str(r#"<dl class="workspace-metrics">"#);
    for &(label, count, tone) in entries {
        let value = count.map_or_else(|| "—".to_owned(), |n| n.to_string());
        write!(
            html,
            r#"<div data-tone="{tone}"><dt>{}</dt><dd>{value}</dd></div>"#,
            escape_markup(label)
        )
        .unwrap();
    }
    html.push_str("</dl>");
}

#[cfg(test)]
mod tests {
    #[test]
    fn unavailable_is_distinct_from_zero() {
        let mut html = String::new();
        super::metrics(
            &mut html,
            &[("A&B", Some(0), "total"), ("Host", None, "muted")],
        );
        assert!(html.contains("A&amp;B</dt><dd>0</dd>"));
        assert!(html.contains("Host</dt><dd>—</dd>"));
    }
}
