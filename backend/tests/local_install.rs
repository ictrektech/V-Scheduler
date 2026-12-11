//! Isolated installed-app acceptance for the embedded hardware collector.
#![cfg(target_os = "linux")]

mod support;

use reqwest::Client;
use serde_json::{Value, json};
use std::{
    env, fs,
    net::TcpListener,
    path::{Path, PathBuf},
    time::Duration,
};
use support::{Lab, fixture_secret};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};

async fn collected_node(client: &Client, url: &str, token: &str, controller: &mut Child) -> Value {
    timeout(Duration::from_secs(45), async {
        loop {
            assert!(
                controller.try_wait().unwrap().is_none(),
                "controller exited during collection"
            );
            if let Ok(response) = client.get(url).bearer_auth(token).send().await {
                if let Ok(body) = response.error_for_status() {
                    let value: Value = body.json().await.unwrap();
                    let nodes = value["data"].as_array().expect("nodes list");
                    if let [node] = nodes.as_slice() {
                        let measured =
                            node["report"]["cpu_cores"].as_array().is_some_and(|cores| {
                                !cores.is_empty()
                                    && cores
                                        .iter()
                                        .all(|core| core["utilization_percent"].is_number())
                            });
                        if node["health_state"] == "ready" && measured {
                            return node.clone();
                        }
                    }
                }
            }
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("embedded collector did not report usable hardware")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "requires Docker, a local PostgreSQL image, and host hardware collection"]
async fn local_install_collects_hardware_and_preserves_worker_identity() {
    let mut lab = Lab::create("local-install");
    let (database, password) = lab.postgres().await;
    let database_ip = lab.ip(&database);
    let admin = fixture_secret();
    let config = lab.private_file(
        "controller.json",
        json!({
            "principals":[{"token":admin,"role":"admin","app_id":"admin"}],
            "nodes":[],"executors":[]
        })
        .to_string(),
    );
    let controller_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let router_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = controller_port.local_addr().unwrap();
    let router = router_port.local_addr().unwrap();
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let start = || {
        let log = fs::File::options()
            .append(true)
            .open(lab.root.join("controller.log"))
            .unwrap();
        Command::new(&binary)
            .args([
                "controller",
                "--config",
                config.to_str().unwrap(),
                "--listen",
                &address.to_string(),
            ])
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("TMPDIR", &lab.root)
            .env("SCHEDULER_EMBEDDED_AGENT", "true")
            .env("SCHEDULER_EMBEDDED_MODEL_HUB", "false")
            .env(
                "SCHEDULER_DATABASE_URL",
                format!("postgres://postgres:{password}@{database_ip}:5432/test"),
            )
            .env("V_ROUTER_ADDR", router.to_string())
            .env("V_ROUTER_STATE_PATH", lab.root.join("gateway.json"))
            .env("V_ROUTER_USAGE_PATH", lab.root.join("usage.jsonl"))
            .env("SCHEDULER_GATEWAY_DATA", &lab.root)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .expect("start controller with embedded hardware collector")
    };
    lab.private_file("controller.log", "");
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("http://{address}/api/v1/nodes");
    drop((controller_port, router_port));
    let mut controller = start();
    let node = collected_node(&client, &url, &admin, &mut controller).await;
    assert_eq!(node["id"], "local");
    let report = &node["report"];
    assert_eq!(
        report["cpu_cores"].as_array().unwrap().len() as u64,
        report["cpu_logical_count"].as_u64().unwrap()
    );
    assert!(report["memory_total_mib"].as_u64().unwrap() > 0);
    if let Ok(gpu) = env::var("SCHEDULER_EXPECT_GPU") {
        assert_eq!(report["gpus"][0]["memory_type"], gpu);
    }
    let saved = read_json(&config);
    assert_eq!(saved["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(
        saved["principals"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|principal| principal["role"] == "worker")
            .count(),
        1
    );
    let worker_path = lab.root.join("local-agent.json");
    let worker = read_json(&worker_path);
    assert!(
        worker["token"]
            .as_str()
            .is_some_and(|token| !token.is_empty())
    );
    controller.kill().await.unwrap();

    let mut controller = start();
    let node = collected_node(&client, &url, &admin, &mut controller).await;
    assert_eq!(node["id"], "local");
    assert!(
        read_json(&worker_path)["token"] == worker["token"],
        "worker identity changed on restart"
    );
    controller.kill().await.unwrap();
    println!("LOCAL_INSTALL_HARDWARE_ACCEPTANCE_PASSED");
}
