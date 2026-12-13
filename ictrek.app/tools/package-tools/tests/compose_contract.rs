use serde_yaml::Value;
use std::collections::{BTreeMap, BTreeSet};

const PROFILES: [&str; 7] = [
    "amd-cuda",
    "amd-cpu",
    "arm-cuda",
    "arm-cpu",
    "jetson-orin",
    "jetson-thor",
    "dgx-spark",
];

fn contains_yaml_merge(value: &Value) -> bool {
    match value {
        Value::Mapping(mapping) => {
            mapping.contains_key("<<") || mapping.values().any(contains_yaml_merge)
        }
        Value::Sequence(sequence) => sequence.iter().any(contains_yaml_merge),
        _ => false,
    }
}

fn compose() -> Value {
    let mut compose: Value =
        serde_yaml::from_str(include_str!("../../../src/docker-compose.yml")).unwrap();
    // A service alias can introduce another merge into its environment mapping.
    while contains_yaml_merge(&compose) {
        compose.apply_merge().unwrap();
    }
    compose
}

fn contains(sequence: &Value, expected: &str) -> bool {
    sequence
        .as_sequence()
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(expected)))
}

fn values(sequence: &Value) -> BTreeSet<&str> {
    sequence
        .as_sequence()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect()
}

#[test]
fn installed_services_start_offline_for_every_profile() {
    let compose = compose();
    for (name, service) in compose["services"].as_mapping().unwrap() {
        let path = "/var/run/vos/apps/com.ictrek.v-scheduler";
        let mounts: Vec<_> = service["volumes"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter(|mount| mount["target"] == path)
            .collect();
        assert_eq!(mounts.len(), 1, "{name:?}");
        let mount = mounts[0];
        assert_eq!(mount["type"], "bind");
        assert_eq!(mount["source"], path);
        assert_eq!(mount["bind"]["create_host_path"], true);
        assert_eq!(service["restart"], "unless-stopped");
        assert_eq!(service["pull_policy"].as_str(), Some("missing"), "{name:?}");
    }
}

#[test]
fn model_hub_configuration_preserves_options_and_shared_storage_hint() {
    let configs: Value = serde_yaml::from_str(include_str!("../../../src/configs.yml")).unwrap();
    let configs: BTreeMap<_, _> = configs["configs"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|config| (config["name"].as_str().unwrap(), config))
        .collect();
    for name in [
        "MODEL_HUB_SHARED_MODELS_PATH",
        "MODEL_HUB_BACKEND_HOST_PORT",
        "HF_MIRROR_ENABLED",
        "HF_ENDPOINT",
        "OLLAMA_PULL_MAX_ATTEMPTS",
        "OLLAMA_PULL_RETRY_DELAY_SECONDS",
        "OLLAMA_PULL_RETRY_MAX_DELAY_SECONDS",
        "OLLAMA_PULL_SLOW_WINDOW_SECONDS",
        "OLLAMA_PULL_MIN_SPEED_BYTES_PER_SECOND",
        "OLLAMA_CONTEXT_LENGTH",
        "OLLAMA_KEEP_ALIVE",
        "OLLAMA_EMBEDDING_CONTEXT_LENGTH",
        "OLLAMA_RERANK_CONTEXT_LENGTH",
    ] {
        assert!(configs.contains_key(name), "missing {name}");
    }
    for role in ["QA", "EMBEDDING", "RERANK"] {
        for suffix in ["MODEL", "NUM_PARALLEL", "PRELOAD_ENABLED"] {
            assert!(configs.contains_key(format!("OLLAMA_{role}_{suffix}").as_str()));
        }
        assert_eq!(
            configs[format!("OLLAMA_{role}_PRELOAD_ENABLED").as_str()]["default"].as_bool(),
            Some(false)
        );
    }
    assert_eq!(
        configs["MODEL_HUB_BACKEND_HOST_PORT"]["default"].as_i64(),
        Some(36005)
    );
    assert!(contains(
        &configs["MODEL_HUB_SHARED_MODELS_PATH"]["hints"],
        "com.ictrek.model.storage"
    ));
}

#[test]
fn every_profile_keeps_node_storage_router_aliases_proxy_ports_and_three_ollama_roles() {
    let compose = compose();
    let services = compose["services"].as_mapping().unwrap();
    assert!(
        !services
            .keys()
            .any(|name| name.as_str().unwrap().starts_with("gateway-"))
    );
    assert_eq!(
        services
            .values()
            .filter(|service| service["command"][0].as_str() == Some("controller"))
            .count(),
        6
    );
    for profile in PROFILES {
        let selected: Vec<_> = services
            .values()
            .filter(|service| contains(&service["profiles"], profile))
            .collect();
        assert_eq!(selected.len(), 3, "{profile}");
        let service = |command| {
            selected
                .iter()
                .copied()
                .find(|service| service["command"][0].as_str() == Some(command))
                .unwrap()
        };
        let controller = service("controller");
        let node = service("node-backend");
        let ollama: Vec<_> = selected
            .iter()
            .copied()
            .filter(|service| {
                service["image"]
                    .as_str()
                    .unwrap()
                    .starts_with("${OLLAMA_SERVER_")
            })
            .collect();
        assert_eq!(ollama.len(), 1);
        let ollama = ollama[0];
        let node_aliases = values(&node["networks"]["vos_default"]["aliases"]);
        for alias in [
            "v-scheduler-node-backend",
            "v-scheduler-model-hub",
            "v-scheduler-model-hub-backend",
        ] {
            assert!(node_aliases.contains(alias));
        }
        let model_hub_port = "${MODEL_HUB_BACKEND_HOST_PORT:-36005}:6005";
        assert!(contains(&node["ports"], model_hub_port));
        assert!(!contains(&controller["ports"], model_hub_port));
        assert_eq!(
            node["environment"]["SCHEDULER_OLLAMA_ALIAS_PROXY"].as_str(),
            Some("true")
        );
        for key in node["environment"].as_mapping().unwrap().keys() {
            let key = key.as_str().unwrap();
            assert!(!key.starts_with("VOS_POSTGRES_") && !key.starts_with("SCHEDULER_PGV_"));
        }
        assert_eq!(
            ollama["environment"]["MODEL_HUB_REGISTER_URL"].as_str(),
            Some("http://v-scheduler:6005")
        );
        assert_eq!(
            ollama["environment"]["OLLAMA_PRELOAD_ENABLED"].as_str(),
            Some("false")
        );
        for mount in ollama["volumes"].as_sequence().unwrap() {
            assert!(node["volumes"].as_sequence().unwrap().contains(mount));
            assert!(controller["volumes"].as_sequence().unwrap().contains(mount));
        }
        assert_eq!(values(&ollama["ports"]).len(), 6);
        assert_eq!(
            ollama["runtime"].as_str() == Some("nvidia"),
            !matches!(profile, "amd-cpu" | "arm-cpu")
        );

        let aliases = values(&controller["networks"]["vos_default"]["aliases"]);
        for alias in [
            "v-router",
            "v-router-backend",
            "v-scheduler-gateway",
            "v-scheduler",
        ] {
            assert!(aliases.contains(alias));
        }
        let mapping = "${SCHEDULER_LOCAL_PROXY_PORT_RANGE:-31000-31100}";
        for port in [
            "${V_ROUTER_HOST_PORT:-22888}:8080",
            "${SCHEDULER_HOST_PORT:-38120}:38120",
            &format!("{mapping}:31000-31100/tcp"),
        ] {
            assert!(contains(&controller["ports"], port));
        }
        let env = &controller["environment"];
        for (key, value) in [
            ("V_ROUTER_MODEL_HUB_URL", ""),
            ("V_ROUTER_ADDR", ":8080"),
            ("V_ROUTER_STATE_PATH", "/gateway-data/state.json"),
            ("SCHEDULER_MODEL_HUB_COMPAT_LISTEN", "0.0.0.0:6005"),
            ("MODELINFER_LOCAL_PROXY_PUBLISHED_RANGE", mapping),
        ] {
            assert_eq!(env[key].as_str(), Some(value), "{profile}: {key}");
        }
        for (index, role) in ["QA", "EMBEDDING", "RERANK"].iter().enumerate() {
            assert!(
                node_aliases
                    .contains(format!("v-scheduler-ollama-{}", role.to_ascii_lowercase()).as_str())
            );
            let native = 11434 + index;
            let gateway = 11535 + index;
            assert!(
                ollama["command"][0]
                    .as_str()
                    .unwrap()
                    .contains(&format!("run {native} {gateway} "))
            );
            assert!(contains(
                &ollama["ports"],
                &format!("${{OLLAMA_{role}_HOST_PORT:-{}}}:{native}", 12434 + index)
            ));
            assert!(contains(
                &ollama["ports"],
                &format!(
                    "${{OLLAMA_{role}_GATEWAY_HOST_PORT:-{}}}:{gateway}",
                    12535 + index
                )
            ));
            for (key, port) in [
                (format!("V_SCHEDULER_OLLAMA_{role}_URL"), gateway),
                (format!("OLLAMA_{role}_API_URL"), native),
                (format!("OLLAMA_{role}_GATEWAY_URL"), gateway),
            ] {
                assert_eq!(
                    env[key.as_str()].as_str(),
                    Some(format!("http://v-scheduler-ollama:{port}").as_str())
                );
            }
        }
    }
}

#[test]
fn primary_host_access_defaults_to_privileged_controller_only() {
    let configs: Value = serde_yaml::from_str(include_str!("../../../src/configs.yml")).unwrap();
    let default = |key: &str| {
        &configs["configs"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|item| item["name"] == key)
            .unwrap()["default"]
    };
    assert_eq!(
        default("SCHEDULER_MODELINFER_HOST_ACCESS").as_bool(),
        Some(true)
    );
    assert_eq!(default("SCHEDULER_MODELINFER_PID_MODE"), "host");
    for (name, service) in compose()["services"].as_mapping().unwrap() {
        if name.as_str().unwrap().starts_with("controller-") {
            for (key, field, value) in [
                (
                    "SCHEDULER_MODELINFER_HOST_ACCESS",
                    "privileged",
                    "${SCHEDULER_MODELINFER_HOST_ACCESS:-true}",
                ),
                (
                    "SCHEDULER_MODELINFER_PID_MODE",
                    "pid",
                    "${SCHEDULER_MODELINFER_PID_MODE-host}",
                ),
            ] {
                assert_eq!(service[field], value);
                assert_eq!(service["environment"][key], value);
            }
        } else {
            assert!(service["privileged"].is_null() && service["pid"].is_null());
        }
    }
}
