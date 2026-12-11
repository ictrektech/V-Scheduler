use serde_json::{Value, json};

pub(crate) fn display(bytes: &[u8]) -> Value {
    let node = serde_json::from_slice::<Value>(bytes).unwrap_or(Value::Null);
    identity(&node)
}

pub(crate) fn identity(node: &Value) -> Value {
    let source = &node["modelinfer_source"]["node"];
    let vos = &node["vos_node"];
    let metrics = &node["vos_metrics"]["data"];
    let name = [
        &source["name"],
        &node["name"],
        &node["display_name"],
        &vos["display_name"],
        &source["hostname"],
        &node["hostname"],
        &metrics["hostname"],
        &metrics["device_name"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .map(str::trim)
    .find(|value| !value.is_empty())
    .unwrap_or_default();
    let address = [
        &source["address"],
        &node["address"],
        &node["host"],
        &vos["node_ip"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|value| !value.is_empty())
    .unwrap_or_default();
    let profile = [&source["profile"], &node["profile"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    json!({"name":name,"address":address,"profile":profile})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_configured_name_and_retains_network_identity() {
        let node = json!({"name":" thor-125  ","hostname":"jetson-thor","host":"worker.example",
            "modelinfer_source":{"node":{"hostname":"scanned-hostname","profile":"jetson-thor"}}});
        assert_eq!(
            display(node.to_string().as_bytes()),
            json!({
                "name":"thor-125","address":"worker.example","profile":"jetson-thor"
            })
        );
        assert_eq!(
            display(br#"{"vos_node":{"display_name":"registered","node_ip":"192.0.2.4"}}"#),
            json!({"name":"registered","address":"192.0.2.4","profile":""})
        );
    }
}
