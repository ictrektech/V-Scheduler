#[cfg(any(target_arch = "wasm32", test))]
mod about;
#[cfg(any(target_arch = "wasm32", test))]
mod workspace;
#[cfg(any(target_arch = "wasm32", test))]
mod activity;
#[cfg(any(target_arch = "wasm32", test))]
mod api_contract;
#[cfg(any(target_arch = "wasm32", test))]
mod api_keys;
#[cfg(any(target_arch = "wasm32", test))]
mod app_connection;
#[cfg(any(target_arch = "wasm32", test))]
mod application_backends;
#[cfg(any(target_arch = "wasm32", test))]
mod application_integrations;
#[cfg(any(target_arch = "wasm32", test))]
mod auto_routing;
#[cfg(any(target_arch = "wasm32", test))]
mod browser_locale;
#[cfg(any(target_arch = "wasm32", test))]
mod deployment_examples;
#[cfg(any(target_arch = "wasm32", test))]
mod diagnostics;
#[cfg(any(target_arch = "wasm32", test))]
mod gateway_overview;
#[cfg(any(target_arch = "wasm32", test))]
mod gateway_catalog_view;
#[cfg(any(target_arch = "wasm32", test))]
mod gateway_forms;
#[cfg(any(target_arch = "wasm32", test))]
mod gateway_form_view;
#[cfg(any(test, target_arch = "wasm32"))]
mod gateway_examples;
#[cfg(target_arch = "wasm32")]
mod gateway_docs;
#[cfg(target_arch = "wasm32")]
mod gateway_speed;
#[cfg(any(target_arch = "wasm32", test))]
mod icons;
#[cfg(any(target_arch = "wasm32", test))]
mod image_catalog;
#[cfg(any(target_arch = "wasm32", test))]
mod image_hub;
#[cfg(any(target_arch = "wasm32", test))]
mod inference_queue;
#[cfg(any(target_arch = "wasm32", test))]
mod inference_deployments;

// Text inputs preserve browser selection across renders. Convert only at submit.
fn deployment_port(value: &serde_json::Value) -> Option<u16> {
    match value.as_str() {
        Some(s) if s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
        _ => value.as_u64().and_then(|n| u16::try_from(n).ok()),
    }.filter(|n| *n > 0)
}
#[cfg(any(target_arch = "wasm32", test))]
mod inference_cards;
#[cfg(any(target_arch = "wasm32", test))]
mod inference_detail;
#[cfg(any(target_arch = "wasm32", test))]
mod inference_nodes;
#[cfg(any(target_arch = "wasm32", test))]
mod inference_settings;
#[cfg(any(target_arch = "wasm32", test))]
mod integration_guide;
#[cfg(any(target_arch = "wasm32", test))]
mod managed_nodes;
#[cfg(target_arch = "wasm32")]
mod model_catalog;
#[cfg(any(target_arch = "wasm32", test))]
mod model_downloads;
#[cfg(any(target_arch = "wasm32", test))]
mod model_hub_docs;
#[cfg(any(target_arch = "wasm32", test))]
mod model_inventory;
#[cfg(any(target_arch = "wasm32", test))]
mod model_lifecycle;
#[cfg(any(target_arch = "wasm32", test))]
mod model_options;
#[cfg(any(target_arch = "wasm32", test))]
mod model_test;
#[cfg(any(target_arch = "wasm32", test))]
mod model_references;
#[cfg(any(target_arch = "wasm32", test))]
mod model_runtime;
#[cfg(any(target_arch = "wasm32", test))]
mod node_identity;
#[cfg(any(target_arch = "wasm32", test))]
mod node_management;
#[cfg(any(target_arch = "wasm32", test))]
mod node_telemetry;
#[cfg(any(target_arch = "wasm32", test))]
mod playground;
#[cfg(any(target_arch = "wasm32", test))]
mod playground_routes;
#[cfg(any(target_arch = "wasm32", test))]
mod registry_api_docs;
#[cfg(any(target_arch = "wasm32", test))]
mod remote_ollama;
#[cfg(any(target_arch = "wasm32", test))]
mod resource_board;
#[cfg(any(target_arch = "wasm32", test))]
mod runtime_workspace;
#[cfg(any(target_arch = "wasm32", test))]
mod scheduler_docs;
#[cfg(any(target_arch = "wasm32", test))]
mod scheduling_activity;
#[cfg(any(target_arch = "wasm32", test))]
mod shell_chrome;
#[cfg(target_arch = "wasm32")]
mod speed;
#[cfg(any(target_arch = "wasm32", test))]
mod task_detail;
#[cfg(any(target_arch = "wasm32", test))]
mod task_experience;

use serde_json::{Value, json};

#[cfg(any(target_arch = "wasm32", test))]
fn escape_markup(text: &str) -> String {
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

#[cfg(any(target_arch = "wasm32", test))]
fn encode_path_segment(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

fn field(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn first_nonempty<'a>(first: &'a Value, second: &'a Value) -> &'a str {
    let first = field(first);
    if first.is_empty() {
        field(second)
    } else {
        first
    }
}

fn parse(input: &[u8]) -> Value {
    let Some(separator) = input.iter().position(|&byte| byte == b'\n') else {
        return json!({"invalid":true});
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&input[separator + 1..]) else {
        return json!({"invalid":true});
    };
    let endpoint = &input[..separator];
    let error = &payload["error"];
    if !error.is_null() && error != false && error != "" && error.as_f64() != Some(0.0) {
        let message = error
            .as_str()
            .or_else(|| error["message"].as_str())
            .filter(|message| !message.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| error.to_string());
        return json!({ "message": message, "code": error["code"] });
    }
    let (text, reasoning) = match endpoint {
        b"responses" if payload["type"] == "response.output_text.delta" => {
            (field(&payload["delta"]), "")
        }
        b"responses" => ("", ""),
        b"messages" => (
            first_nonempty(&payload["delta"]["text"], &payload["content_block"]["text"]),
            field(&payload["delta"]["thinking"]),
        ),
        b"completions" => (field(&payload["choices"][0]["text"]), ""),
        _ => {
            let delta = &payload["choices"][0]["delta"];
            (
                field(&delta["content"]),
                first_nonempty(&delta["reasoning_content"], &delta["thinking"]),
            )
        }
    };
    json!({ "text": text, "reasoning": reasoning })
}

// The synchronous browser adapter writes to the input buffer after prepare.
// The packed result carries its address in the high word and its length below.
#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::cell::RefCell;

    thread_local! {
        static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn browser_locale() -> u64 {
        run(super::browser_locale::execute)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn pkce_challenge() -> u64 {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};

        run(|verifier| serde_json::json!(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn prepare(len: u32) -> *mut u8 {
        BUFFER.with_borrow_mut(|buffer| {
            buffer.resize(len as usize, 0);
            buffer.as_mut_ptr()
        })
    }

    fn run(operation: impl FnOnce(&[u8]) -> serde_json::Value) -> u64 {
        BUFFER.with_borrow_mut(|buffer| {
            *buffer = operation(buffer).to_string().into_bytes();
            ((buffer.as_ptr() as u64) << 32) | buffer.len() as u64
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn playground() -> u64 {
        run(super::playground::execute)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn normalize() -> u64 {
        run(super::parse)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn speed_series() -> u64 {
        run(super::speed::series)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn diagnostic_view() -> u64 {
        run(super::diagnostics::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn deployment_examples() -> u64 {
        run(super::deployment_examples::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn app_connection() -> u64 {
        run(super::app_connection::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_catalog_view() -> u64 {
        run(super::gateway_catalog_view::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_layout() -> u64 {
        run(|_| serde_json::json!({
            "markup":include_str!("../../src/gateway/markup.html"),
            "css":include_str!("../../src/gateway/style.css"),
        }))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_form_view() -> u64 {
        run(super::gateway_form_view::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_forms() -> u64 {
        run(super::gateway_forms::execute)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_test() -> u64 {
        run(super::model_test::run)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_speed() -> u64 {
        run(super::gateway_speed::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_docs() -> u64 {
        run(super::gateway_docs::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_examples() -> u64 {
        run(|input| {
            let value = serde_json::from_slice(input).unwrap_or_default();
            super::gateway_examples::render(&value)
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn gateway_overview() -> u64 {
        run(super::gateway_overview::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_cards() -> u64 {
        run(super::inference_cards::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_nodes() -> u64 {
        run(super::inference_nodes::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_detail() -> u64 {
        run(super::inference_detail::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_deployments() -> u64 {
        run(super::inference_deployments::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_settings() -> u64 {
        run(super::inference_settings::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn image_hub() -> u64 {
        run(super::image_hub::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn shell_layout() -> u64 {
        run(super::shell_chrome::layout)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn shell_chrome() -> u64 {
        run(super::shell_chrome::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn scheduler_docs() -> u64 {
        run(super::scheduler_docs::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn api_contract() -> u64 {
        run(super::api_contract::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn activity() -> u64 {
        run(super::activity::calculate)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn scheduling_activity() -> u64 {
        run(super::scheduling_activity::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn node_identity() -> u64 {
        run(super::node_identity::display)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn about() -> u64 {
        run(super::about::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn api_keys() -> u64 {
        run(super::api_keys::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn image_catalog() -> u64 {
        run(super::image_catalog::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn integration_guide() -> u64 {
        run(super::integration_guide::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn inference_queue() -> u64 {
        run(super::inference_queue::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn runtime_workspace() -> u64 {
        run(super::runtime_workspace::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn auto_routing() -> u64 {
        run(super::auto_routing::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn application_backends() -> u64 {
        run(super::application_backends::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn application_integrations() -> u64 {
        run(super::application_integrations::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn registry_api_docs() -> u64 {
        run(super::registry_api_docs::render)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_lifecycle() -> u64 {
        run(super::model_lifecycle::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_hub_tabs() -> u64 {
        run(super::model_hub_docs::tabs)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_hub_guide() -> u64 {
        run(super::model_hub_docs::guide)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn weight_layout() -> u64 {
        run(super::model_hub_docs::weight_layout)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_references() -> u64 {
        run(super::model_references::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn node_management() -> u64 {
        run(super::node_management::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn remote_ollama() -> u64 {
        run(super::remote_ollama::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn resource_board() -> u64 {
        run(super::resource_board::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn managed_nodes() -> u64 {
        run(super::managed_nodes::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_runtime() -> u64 {
        run(super::model_runtime::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_inventory() -> u64 {
        run(super::model_inventory::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_downloads() -> u64 {
        run(super::model_downloads::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_catalog() -> u64 {
        run(super::model_catalog::operation)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn model_options() -> u64 {
        run(super::model_options::execute)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn task_detail() -> u64 {
        run(super::task_detail::update)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn task_experience() -> u64 {
        run(super::task_experience::calculate)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn node_telemetry() -> u64 {
        run(super::node_telemetry::render)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_protocol_specific_fields() {
        for (endpoint, payload, text, reasoning) in [
            (
                "messages",
                json!({"delta":{"thinking":"analysis"},"content_block":{"text":"answer"}}),
                "answer",
                "analysis",
            ),
            (
                "responses",
                json!({"type":"response.reasoning_summary_text.delta","delta":"hidden"}),
                "",
                "",
            ),
            (
                "completions",
                json!({"choices":[{"text":"completion"}]}),
                "completion",
                "",
            ),
            (
                "chat",
                json!({"choices":[{"delta":{"content":"你好","thinking":"分析"}}]}),
                "你好",
                "分析",
            ),
        ] {
            let input = format!("{endpoint}\n{payload}");
            assert_eq!(
                parse(input.as_bytes()),
                json!({"text":text,"reasoning":reasoning})
            );
        }
    }
}
