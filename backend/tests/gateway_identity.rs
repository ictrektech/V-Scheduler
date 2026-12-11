//! Isolated Controller, PostgreSQL and gateway acceptance with a Rust VOS/HybRAG fixture.
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    fs::{self, File, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

const APP: &str = "com.ictrek.hybrag";
const BINDING: &str = "/api/v1/scheduler/gateway-binding";
const SCOPE: &str = "gateway-inference-v1";
const CONTEXT: &str = "fixture-context";

struct Peer {
    installed: bool,
    backend: String,
    binding: Option<Value>,
}

type PeerState = State<Arc<Mutex<Peer>>>;

fn fixture_authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|value| value == "Bearer fixture-context")
}

async fn user_info(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if fixture_authorized(&headers) {
        (
            StatusCode::OK,
            Json(json!({"sub":"com.ictrek.v-scheduler","enable":1})),
        )
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({})))
    }
}

async fn installation(
    State(peer): PeerState,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    if query.get("app_id").is_some_and(|id| id == APP) && peer.lock().unwrap().installed {
        Json(json!({"code":0,"data":{"state":"installed"}}))
    } else {
        Json(json!({"code":10067}))
    }
}

async fn discovery(State(peer): PeerState) -> Json<Value> {
    let peer = peer.lock().unwrap();
    Json(
        json!({"protocol_version":1,"app_id":APP,"capabilities":[SCOPE],
        "binding_endpoint":BINDING,"backend":peer.backend,"configured":peer.binding.is_some()}),
    )
}

async fn bind(
    State(peer): PeerState,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if !fixture_authorized(&headers)
        || body["app_id"] != APP
        || body["url"] != "http://v-scheduler-gateway:8080/v1"
        || body["scope"] != SCOPE
    {
        return (StatusCode::FORBIDDEN, Json(json!({})));
    }
    let revision = body["binding_revision"].clone();
    peer.lock().unwrap().binding = Some(body);
    (
        StatusCode::OK,
        Json(json!({"configured":true,"binding_revision":revision})),
    )
}

async fn fixture_state(State(peer): PeerState) -> Json<Value> {
    let peer = peer.lock().unwrap();
    Json(json!({"installed":peer.installed,"backend":peer.backend,"binding":peer.binding}))
}

async fn update_fixture(State(peer): PeerState, Json(body): Json<Value>) -> Json<Value> {
    {
        let mut peer = peer.lock().unwrap();
        if let Some(installed) = body["installed"].as_bool() {
            peer.installed = installed;
        }
        if let Some(backend) = body["backend"].as_str() {
            peer.backend = backend.to_owned();
        }
        if body["clear_binding"] == true {
            peer.binding = None;
        }
    }
    fixture_state(State(peer)).await
}

#[tokio::test]
#[ignore = "private HTTP fixture launched by gateway_identity_acceptance"]
async fn gateway_identity_fixture() {
    assert_eq!(env::var("SCHEDULER_IDENTITY_PEER").as_deref(), Ok("1"));
    let state = Arc::new(Mutex::new(Peer {
        installed: true,
        backend: "scheduler".into(),
        binding: None,
    }));
    let app = Router::new()
        .route("/v1000/oauth2/userinfo", get(user_info))
        .route("/v1000/app/detail", get(installation))
        .route(BINDING, get(discovery).post(bind))
        .route("/fixture-state", get(fixture_state).post(update_fixture))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

fn docker(args: &[&str]) -> String {
    let command = Command::new("docker")
        .args(args)
        .output()
        .expect("run Docker");
    assert!(
        command.status.success(),
        "Docker {} failed: {}",
        args[0],
        String::from_utf8_lossy(&command.stderr)
    );
    String::from_utf8(command.stdout).unwrap().trim().to_owned()
}

struct Lab {
    root: PathBuf,
    network: String,
    containers: Vec<String>,
}

impl Lab {
    fn create() -> Self {
        let root = env::var_os("SCHEDULER_TEST_BUILD_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").expect("HOME or SCHEDULER_TEST_BUILD_ROOT"))
                    .join("dev/build/V-Scheduler")
            });
        let network = format!(
            "vs-gateway-id-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        );
        let root = root.join(&network);
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, Permissions::from_mode(0o700)).unwrap();
        docker(&["network", "create", "--internal", &network]);
        Self {
            root,
            network,
            containers: Vec::new(),
        }
    }

    fn private_file(&self, relative: &str, value: impl AsRef<[u8]>) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap()
            .write_all(value.as_ref())
            .unwrap();
        path
    }

    fn start(&mut self, role: &str, options: &[&str]) -> String {
        let name = format!("{}-{role}", self.network);
        let mut args = vec![
            "run",
            "--detach",
            "--pull",
            "never",
            "--name",
            &name,
            "--network",
            &self.network,
        ];
        args.extend_from_slice(options);
        self.containers.push(name.clone());
        docker(&args);
        name
    }

    fn ip(&self, container: &str) -> String {
        docker(&[
            "inspect",
            "--format",
            &format!(
                "{{{{(index .NetworkSettings.Networks \"{}\").IPAddress}}}}",
                self.network
            ),
            container,
        ])
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for name in self.containers.iter().rev() {
            let _ = Command::new("docker")
                .args(["rm", "-f", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = Command::new("docker")
            .args(["network", "rm", &self.network])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn mount(path: &Path, destination: &str) -> String {
    format!("{}:{destination}", path.display())
}

async fn wait_binding(client: &Client, peer: &str, after: u64) -> Value {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(response) = client.get(format!("{peer}/fixture-state")).send().await {
                if let Ok(state) = response.json::<Value>().await {
                    let value = &state["binding"];
                    if value["binding_revision"]
                        .as_u64()
                        .is_some_and(|revision| revision > after)
                    {
                        return value.clone();
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("fixture never received a new binding")
}

async fn wait_status(client: &Client, url: &str, token: Option<&str>, expected: u16) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let request = client.get(url);
            let request = match token {
                Some(token) => request.bearer_auth(token),
                None => request,
            };
            if request
                .send()
                .await
                .is_ok_and(|response| response.status().as_u16() == expected)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{url} did not reach HTTP {expected}"));
}

async fn set_peer(client: &Client, peer: &str, state: Value) {
    client
        .post(format!("{peer}/fixture-state"))
        .json(&state)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

// The current gateway exposes a public model catalog. An unknown inference
// model distinguishes valid credentials (404) from rejected credentials (401).
async fn wait_inference_status(client: &Client, ip: &str, token: &str, expected: u16) {
    let url = format!("http://{ip}:8080/v1/chat/completions");
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            if client
                .post(&url)
                .bearer_auth(token)
                .json(&json!({
                    "model":"fixture-absent","messages":[{"role":"user","content":"Fixture"}]
                }))
                .send()
                .await
                .is_ok_and(|response| response.status().as_u16() == expected)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("fixture inference did not reach HTTP {expected}"));
}

fn fixture_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

#[tokio::test]
#[ignore = "requires Docker with a preloaded PostgreSQL and Scheduler runtime image"]
async fn gateway_identity_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME")
        .expect("set SCHEDULER_TEST_RUNTIME to a compatible local image");
    let postgres =
        env::var("SCHEDULER_TEST_PG_IMAGE").unwrap_or_else(|_| "postgres:17-bookworm".into());
    let mut lab = Lab::create();
    let password = fixture_secret();
    let pg_env = lab.private_file(
        "postgres.env",
        format!("POSTGRES_DB=test\nPOSTGRES_PASSWORD={password}\n"),
    );
    let database = lab.start(
        "pg",
        &[
            "--network-alias",
            "pg",
            "--env-file",
            pg_env.to_str().unwrap(),
            &postgres,
        ],
    );
    tokio::time::timeout(Duration::from_secs(25), async {
        while !Command::new("docker")
            .args(["exec", &database, "pg_isready", "-U", "postgres"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("isolated PostgreSQL did not become ready");
    let fixture = env::current_exe().unwrap();
    let peer = lab.start(
        "peer",
        &[
            "--network-alias",
            "hybrag-app",
            "--env",
            "SCHEDULER_IDENTITY_PEER=1",
            "-v",
            &mount(&fixture, "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime,
            "--ignored",
            "--exact",
            "gateway_identity_fixture",
        ],
    );
    let peer = format!("http://{}:8080", lab.ip(&peer));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    wait_status(&client, &format!("{peer}/fixture-state"), None, 200).await;
    let config = lab.private_file(
        "config/controller.json",
        json!({
            "principals":[{"token":fixture_secret(),"role":"admin","app_id":"test"}],
            "nodes":[{"id":"local","capacities":{"cpu_millicores":1000,"memory_mib":8192}}],
            "executors":[]
        })
        .to_string(),
    );
    let context = lab.private_file("context/access-token", CONTEXT);
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let controller_env = lab.private_file("controller.env", format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nSCHEDULER_VOS_URL=http://hybrag-app:8080\nVOS_APP_VERSION=isolated-identity-test\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_MODEL_HUB_URL=\nV_SCHEDULER_OLLAMA_QA_URL=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"
    ));
    let scheduler = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let controller = lab.start(
        "controller",
        &[
            "--user",
            &user,
            "--env-file",
            controller_env.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config"),
            "-v",
            &mount(context.parent().unwrap(), "/var/lib/vos-context:ro"),
            "-v",
            &mount(&data, "/data"),
            "-v",
            &mount(&scheduler, "/scheduler:ro"),
            "--entrypoint",
            "/scheduler",
            &runtime,
            "controller",
            "--config",
            "/config/controller.json",
            "--listen",
            "0.0.0.0:38120",
        ],
    );
    let ip = lab.ip(&controller);
    let health = format!("http://{ip}:38120/health");
    wait_status(&client, &health, None, 200).await;
    let first = wait_binding(&client, &peer, 0).await;
    let token = first["token"].as_str().unwrap();
    let models = format!("http://{ip}:8080/v1/models");
    wait_status(&client, &models, Some(token), 200).await;
    wait_inference_status(&client, &ip, token, 404).await;
    wait_status(
        &client,
        &format!("http://{ip}:8080/api/v1/status"),
        Some(token),
        403,
    )
    .await;
    assert_eq!(
        client
            .post(format!("http://{ip}:8080/v1/images/generations"))
            .bearer_auth(token)
            .json(&json!({"model":"unknown"}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    wait_inference_status(&client, &ip, &format!("vs-app-{}", fixture_secret()), 401).await;
    let persisted: Value = serde_json::from_str(&docker(&[
        "exec",
        &controller,
        "cat",
        "/config/gateway-bindings/hybrag.json",
    ]))
    .unwrap();
    assert!(
        persisted["binding"] == first,
        "persisted credential differs from delivered credential"
    );
    let digest: Value = serde_json::from_str(&docker(&[
        "exec",
        &controller,
        "cat",
        "/data/app-identities/hybrag.json",
    ]))
    .unwrap();
    assert!(digest.get("token").is_none());

    docker(&["stop", &controller]);
    set_peer(&client, &peer, json!({"clear_binding":true})).await;
    docker(&["start", &controller]);
    let ip = lab.ip(&controller);
    wait_status(&client, &format!("http://{ip}:38120/health"), None, 200).await;
    let models = format!("http://{ip}:8080/v1/models");
    assert!(
        wait_binding(&client, &peer, 0).await == first,
        "restart changed the identity"
    );
    wait_status(&client, &models, Some(token), 200).await;
    wait_inference_status(&client, &ip, token, 404).await;
    set_peer(&client, &peer, json!({"installed":false})).await;
    wait_inference_status(&client, &ip, token, 401).await;
    set_peer(&client, &peer, json!({"installed":true})).await;
    let next = wait_binding(&client, &peer, first["binding_revision"].as_u64().unwrap()).await;
    let rotated = next["token"].as_str().unwrap();
    assert!(rotated != token, "reinstall must rotate the credential");
    wait_inference_status(&client, &ip, rotated, 404).await;
    wait_inference_status(&client, &ip, token, 401).await;
    set_peer(&client, &peer, json!({"backend":"model-hub"})).await;
    wait_inference_status(&client, &ip, rotated, 401).await;
    println!("GATEWAY_IDENTITY_PROTOCOL_ACCEPTANCE_PASSED");
}
