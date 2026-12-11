use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde_json::{Value, json};
use std::{
    fs,
    net::{SocketAddr, TcpListener},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{process::Command, time::sleep};

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn create() -> Self {
        let path = std::env::var_os("SCHEDULER_TEST_BUILD_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("vs-startup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).expect("create startup fixture directory");
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Ollama {
    available: AtomicBool,
    cold: AtomicBool,
}

impl Ollama {
    fn response(&self, body: Value) -> (StatusCode, Json<Value>) {
        let status = if self.available.load(Ordering::Relaxed) {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        (status, Json(body))
    }
}

fn reserve() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").expect("reserve test port")
}

async fn wait_for(
    client: &reqwest::Client,
    base: &str,
    path: &str,
    status: StatusCode,
    scheduler: &mut tokio::process::Child,
) {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            if client
                .get(format!("{base}{path}"))
                .send()
                .await
                .is_ok_and(|response| response.status() == status)
            {
                break;
            }
            assert!(
                scheduler.try_wait().unwrap().is_none(),
                "scheduler exited during cold start"
            );
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{path} did not reach {status}"));
}

#[tokio::test]
async fn gateway_discovery_recovers_without_restarting_the_scheduler() {
    let ollama = Arc::new(Ollama {
        available: AtomicBool::new(true),
        cold: AtomicBool::new(true),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ollama_url = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new()
        .route(
            "/api/tags",
            get(|State(ollama): State<Arc<Ollama>>| async move {
                while ollama.cold.load(Ordering::Acquire) {
                    sleep(Duration::from_millis(20)).await;
                }
                ollama.response(
                    json!({"models":[{"name":"fixture:2b","capabilities":["completion"]}]}),
                )
            }),
        )
        .route(
            "/v1/models",
            get(|State(ollama): State<Arc<Ollama>>| async move {
                ollama.response(json!({"data":[{"id":"fixture:2b"}]}))
            }),
        )
        .with_state(ollama.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let root = FixtureDir::create();
    let config = root.0.join("config.json");
    fs::write(&config, r#"{"principals":[],"nodes":[],"executors":[]}"#).unwrap();
    let gateway = reserve();
    let controller = reserve();
    let database = reserve();
    let address = |listener: &TcpListener| -> SocketAddr { listener.local_addr().unwrap() };
    let gateway_address = address(&gateway);
    let controller_address = address(&controller);
    let database_url = format!("postgres://fixture:fixture@{}/fixture", address(&database));
    let log = fs::File::create(root.0.join("process.log")).unwrap();
    let mut process = Command::new(env!("CARGO_BIN_EXE_v-scheduler"));
    process
        .arg("controller")
        .arg("--config")
        .arg(&config)
        .arg("--listen")
        .arg(controller_address.to_string())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .env("V_ROUTER_ADDR", gateway_address.to_string())
        .env("V_ROUTER_STATE_PATH", root.0.join("state.json"))
        .env("V_ROUTER_USAGE_PATH", root.0.join("usage.jsonl"))
        .env("V_ROUTER_AUTH_DISABLED", "true")
        .env("V_ROUTER_DISCOVERY_INTERVAL", "1s")
        .env("SCHEDULER_DATABASE_URL", database_url)
        .env("SCHEDULER_EMBEDDED_AGENT", "false")
        .env("SCHEDULER_EMBEDDED_MODEL_HUB", "false")
        .env("V_SCHEDULER_OLLAMA_QA_URL", ollama_url)
        .env("V_SCHEDULER_OLLAMA_EMBEDDING_URL", "")
        .env("V_SCHEDULER_OLLAMA_RERANK_URL", "")
        .kill_on_drop(true);
    for name in [
        "IMAGE_STUDIO",
        "ML_SERVER",
        "VIDEO_STRUCTURE",
        "VIDEO_STRUCTURE_DETECT",
        "V_VOICE",
        "V_MUSIC",
        "V_SUB",
    ] {
        process
            .env(format!("V_ROUTER_{name}_URL"), "")
            .env(format!("V_ROUTER_{name}_URLS"), "");
    }
    drop((gateway, controller, database));
    let mut scheduler = process.spawn().expect("start fixture scheduler");
    let gateway = format!("http://{gateway_address}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    wait_for(
        &client,
        &gateway,
        "/healthz",
        StatusCode::OK,
        &mut scheduler,
    )
    .await;
    let initial = client
        .get(format!("{gateway}/readyz"))
        .send()
        .await
        .unwrap();
    assert_eq!(initial.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(initial.headers()["retry-after"], "1");
    assert_eq!(
        initial.json::<Value>().await.unwrap()["backends"]["qa"],
        "initializing"
    );
    let models = || client.get(format!("{gateway}/v1/models"));
    assert_eq!(
        models()
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["data"][0]["id"],
        "auto"
    );
    let early = client.post(format!("{gateway}/v1/chat/completions"))
        .json(&json!({"model":"v-scheduler/ollama-qa/fixture:2b","messages":[{"role":"user","content":"hello"}]}))
        .send().await.unwrap();
    assert_eq!(early.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(early.headers()["retry-after"], "1");
    assert_eq!(
        early.json::<Value>().await.unwrap()["error"]["code"],
        "MODEL_CATALOG_INITIALIZING"
    );

    ollama.cold.store(false, Ordering::Release);
    wait_for(&client, &gateway, "/readyz", StatusCode::OK, &mut scheduler).await;
    let discovered = models()
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        discovered["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|model| model["id"] == "v-scheduler/ollama-qa/fixture:2b")
    );

    ollama.available.store(false, Ordering::Relaxed);
    wait_for(
        &client,
        &gateway,
        "/readyz",
        StatusCode::SERVICE_UNAVAILABLE,
        &mut scheduler,
    )
    .await;
    let readiness = client
        .get(format!("{gateway}/readyz"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(readiness["backends"]["qa"], "unavailable");
    assert_eq!(
        client
            .get(format!("{gateway}/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    ollama.available.store(true, Ordering::Relaxed);
    wait_for(&client, &gateway, "/readyz", StatusCode::OK, &mut scheduler).await;

    scheduler.kill().await.unwrap();
    server.abort();
}
