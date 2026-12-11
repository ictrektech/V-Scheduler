use crate::{escape_markup, field};
use serde_json::{Map, Value, json};
use std::fmt::Write;

const REPOSITORY: &str = "registry.example.com/team/backend";
const PROFILES: [(&str, &str); 6] = [
    ("jetson-orin", "linux/arm64"),
    ("jetson-thor", "linux/arm64"),
    ("dgx-spark", "linux/arm64"),
    ("arm-cpu", "linux/arm64"),
    ("amd-cuda", "linux/amd64"),
    ("amd-cpu", "linux/amd64"),
];

fn image(profile: &str) -> String {
    format!("{REPOSITORY}:{profile}-v1")
}

fn request(kind: &str, target: &str, profile: &str, key: &str, host_port: Option<u16>) -> String {
    let mut request = json!({"request_key":key,"target":{"kind":kind,"id":target,"profile":profile},
        "image":image(profile),"container_port":8080,"cpu_millicores":1500,"memory_mib":2048,
        "config":{"workers":2,"batch_size":4}});
    if let Some(port) = host_port {
        request["host_port"] = json!(port);
    }
    escape_markup(&serde_json::to_string_pretty(&request).unwrap())
}

pub(crate) fn render(bytes: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(bytes) else {
        return Value::Null;
    };
    let label = |key: &str| escape_markup(field(&input["labels"][key]));
    let only_transfer = input["onlyTransfer"] == true;
    let mut html = String::from(r#"<section class="section panel backend-examples">"#);
    if !only_transfer {
        write!(html, r#"<h2>{}</h2><p>{}</p><div class="example-table"><table><thead><tr><th>Profile</th><th>{}</th><th>{}</th></tr></thead><tbody>"#,
            label("heading"),label("preparation"),label("platform"),label("example")).unwrap();
        let mut images = Map::new();
        for (profile, platform) in PROFILES {
            let image = image(profile);
            write!(html,"<tr><td><code>{profile}</code></td><td><code>{platform}</code></td><td><code>{image}</code></td></tr>").unwrap();
            images.insert(profile.to_owned(), json!(image));
        }
        write!(html, r#"</tbody></table></div><p>{}</p><details><summary>{}</summary><pre class="code-block">x-v-scheduler-backend-images: {}</pre></details><p>{}</p>"#,
            label("registered"),label("catalog"),escape_markup(&Value::Object(images).to_string()),label("deploy")).unwrap();
        write!(html, r#"<div class="example-requests"><details><summary>{}</summary><pre class="code-block">{}</pre></details><details><summary>{}</summary><pre class="code-block">{}</pre></details></div><p>{}</p>"#,
            label("ssh"),request("ssh","node-orin","jetson-orin","image-worker-orin",None),
            label("cluster"),request("cluster","member-thor","jetson-thor","image-worker-thor",Some(42080)),label("configuration")).unwrap();
    }
    let heading = if only_transfer { "h2" } else { "h3" };
    write!(html, r#"<{heading}>{}</{heading}><p>{}</p><p>{}</p><a href="{}" download="model-weight-transfer.md">{}</a></section>"#,
        label("transfer"),label("nfs"),label("fallback"),escape_markup(field(&input["guide"])),label("download")).unwrap();
    json!(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_only_and_backend_request_examples_cover_different_workflows() {
        let mut input = json!({"guide":"/asset/a?x=1&y=2","labels":{"transfer":"Weight transfer"}});
        let body = render(input.to_string().as_bytes());
        let body = body.as_str().unwrap();
        assert!(body.contains("<h3>Weight transfer</h3>"));
        assert_eq!(body.matches("<td><code>linux/").count(), 6);
        assert!(body.contains("&quot;host_port&quot;: 42080"));
        assert!(body.contains("x-v-scheduler-backend-images:"));
        input["onlyTransfer"] = json!(true);
        let body = render(input.to_string().as_bytes());
        let body = body.as_str().unwrap();
        assert!(body.contains("<h2>Weight transfer</h2>"));
        assert!(body.contains("/asset/a?x=1&amp;y=2"));
        assert!(!body.contains("42080"));
    }
}
