//! Database upgrade, node inventory, real agents and four-way permit verification.
use reqwest::{Client, Method};
use serde_json::{Value, json};
use std::{env, fs, future::Future, path::PathBuf, time::Duration};

#[path = "node_management/fixture.rs"]
mod fixture;
#[path = "support/scheduler_api.rs"]
mod scheduler_api;
mod support;
use scheduler_api::Api;
use support::{Lab, docker, fixture_secret, mount, wait_status};

const INFER: &str = "v-router.cluster.infer";
const TASK: &str = "fixture.async";
const ANSWER: &str = "Four-node admission verified";
const LEGACY: &str = "swr.cn-southwest-2.myhuaweicloud.com/ictrek/v-scheduler:amd_20261015";

fn worker(i: u32) -> String {
    format!("spark-{i:02}")
}
fn capacity() -> Value {
    json!({"cpu_millicores":4000,"memory_mib":8192,"gpu_slots":0,"gpu_memory_mib":0})
}
fn resources() -> Value {
    json!({"cpu_millicores":100,"memory_mib":128,"gpu_slots":0,"gpu_memory_mib":0})
}
fn entries(value: &Value) -> &[Value] {
    value.as_array().expect("protocol list")
}
fn entry<'a>(value: &'a Value, field: &str, id: &Value) -> &'a Value {
    entries(value)
        .iter()
        .find(|row| row[field] == *id)
        .unwrap_or(&Value::Null)
}
fn string(value: &Value) -> &str {
    value.as_str().expect("protocol string")
}
fn token(value: &Value) -> &str {
    string(&value["token"])
}
fn is_fresh(node: &Value) -> bool {
    node["heartbeat"]
        .as_str()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .is_some_and(|value| {
            chrono::Utc::now()
                .signed_duration_since(value)
                .num_seconds()
                < 12
        })
}

async fn until<F: Future<Output = bool>>(message: &str, mut condition: impl FnMut() -> F) {
    tokio::time::timeout(Duration::from_secs(80), async {
        loop {
            if condition().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{message}"));
}

fn sql(database: &str, query: &str) -> String {
    docker(&[
        "exec",
        "-u",
        "postgres",
        database,
        "psql",
        "-U",
        "postgres",
        "-d",
        "test",
        "-v",
        "ON_ERROR_STOP=1",
        "-Atc",
        query,
    ])
}

fn task(app_task_id: &str, executor: &str) -> Value {
    json!({"protocol_version":1,"app_task_id":app_task_id,"executor":{
        "id":executor,"contract_version":"1","task_type":"fixture.run"
    },"parameters":{},"inputs":[]})
}

async fn invitation(admin: Api<'_>, id: &str, source: Option<u32>) -> Value {
    let mut body = json!({"node_id":id,"ttl_seconds":900});
    if let Some(source) = source {
        body["discovery_source"] = json!("modelinfer");
        body["discovery_id"] = json!(format!("modelinfer-{source}"));
    }
    admin.post("/enrollments", body, 200).await
}

struct Agent {
    config: Value,
    index: u32,
    container: String,
}

impl Agent {
    fn start(&mut self, lab: &mut Lab, runtime: &Runtime, generation: u32) {
        let dirname = format!("agent-{}", self.index);
        let config = lab.private_file(
            &format!("{dirname}/pass-{generation}.json"),
            self.config.to_string(),
        );
        self.container = lab.start(
            &format!("{dirname}-{generation}"),
            &[
                "--user",
                &runtime.identity,
                "-v",
                &mount(config.parent().unwrap(), "/agent"),
                "-v",
                &mount(&runtime.binary, "/scheduler:ro"),
                "--entrypoint",
                "/scheduler",
                &runtime.image,
                "agent",
                "--config",
                &format!("/agent/pass-{generation}.json"),
            ],
        );
    }
    fn journal(&self, lab: &Lab, file: &str) -> Value {
        serde_json::from_slice(
            &fs::read(lab.root.join(format!("agent-{}/{file}", self.index))).unwrap(),
        )
        .unwrap()
    }
}

struct Runtime {
    image: String,
    binary: PathBuf,
    identity: String,
}
impl Runtime {
    fn current() -> Self {
        Self {
            image: env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME"),
            binary: env::var_os("SCHEDULER_TEST_BINARY")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler"))),
            identity: format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
                libc::getegid()
            }),
        }
    }
}

async fn legacy_history(
    lab: &mut Lab,
    database: &str,
    client: &Client,
    config: &std::path::Path,
    dsn: &str,
    legacy_auth: &str,
    legacy_image: &str,
) -> String {
    let settings = lab.private_file(
        "legacy.env",
        format!("SCHEDULER_DATABASE_URL={dsn}\nSCHEDULER_EMBEDDED_AGENT=false\n"),
    );
    let config_mount = mount(config.parent().unwrap(), "/config:ro");
    let mut options = vec![
        "--runtime",
        "runc",
        "--env-file",
        settings.to_str().unwrap(),
        "-v",
        &config_mount,
    ];
    let binary = env::var_os("SCHEDULER_TEST_LEGACY_BINARY")
        .map(|path| mount(&PathBuf::from(path), "/legacy-scheduler:ro"));
    if let Some(binary) = &binary {
        options.extend(["-v", binary, "--entrypoint", "/legacy-scheduler"]);
    }
    options.extend([
        legacy_image,
        "controller",
        "--config",
        "/config/controller.json",
        "--listen",
        "0.0.0.0:38120",
    ]);
    let previous = lab.start("previous", &options);
    let origin = format!("http://{}:38120", lab.ip(&previous));
    wait_status(client, &format!("{origin}/health"), None, 200).await;
    assert_eq!(
        sql(
            database,
            "SELECT count(*) FROM information_schema.columns WHERE table_name='vrs_nodes' AND column_name='management_enabled'"
        ),
        "0",
        "the legacy fixture must execute v0.0.19 before the node management migration"
    );
    let base = format!("{origin}/api/v1");
    let prior = Api {
        client,
        base: &base,
        auth: legacy_auth,
    };
    let submitted = prior
        .submit(
            "/tasks",
            &task("legacy-history", "legacy.task"),
            202,
            "legacy-history",
        )
        .await;
    let id = string(&submitted["task_id"]);
    prior
        .post(&format!("/tasks/{id}/cancel"), json!({}), 200)
        .await;
    docker(&["stop", &previous]);
    id.to_owned()
}

async fn discovery(admin: Api<'_>, platform: Api<'_>, fixture: Api<'_>, db: &str) {
    let nodes = platform.get("/nodes").await;
    assert_eq!(
        entries(&nodes)
            .iter()
            .filter(|node| node["managed"] == false)
            .count(),
        4
    );
    assert_eq!(
        entries(&nodes)
            .iter()
            .filter(|node| node["managed"] != false)
            .count(),
        1
    );
    assert!(!nodes.to_string().contains("must-not-copy"));
    assert_eq!(
        admin.get("/management").await["modelinfer_discovery"]["node_count"],
        4
    );
    let flags = |unavailable| {
        fixture.request(
            Method::POST,
            "/fixture-state",
            Some(json!({"unavailable":unavailable})),
            None,
        )
    };
    flags(true).await.error_for_status().unwrap();
    let expire = "UPDATE vrs_observations SET observed_at=now()-interval '2 minutes' WHERE id='modelinfer:status'";
    sql(db, expire);
    let stale = platform.get("/nodes").await;
    assert_eq!(
        entries(&stale)
            .iter()
            .filter(|node| node["modelinfer_source"]["fresh"] == false)
            .count(),
        4
    );
    flags(false).await.error_for_status().unwrap();
    sql(db, expire);
    platform.get("/nodes").await;
    let plan = json!({"version":0,"display_name":"VOS source fixture","capacities":capacity(),
        "resident_baseline":{},"safety_reserve":{}});
    let source = "/node-sources/modelinfer/modelinfer-1";
    assert_eq!(
        admin.post(source, plan.clone(), 200).await["execution_enabled"],
        false
    );
    admin.post(source, plan.clone(), 409).await;
    admin
        .post("/node-sources/modelinfer/missing-source", plan, 404)
        .await;
    admin
        .post(&format!("{source}/control"), json!({"action":"pause"}), 501)
        .await;
    admin
        .post(&format!("{source}/control"), json!({"action":"shell"}), 422)
        .await;
    let nodes = platform.get("/nodes").await;
    let discovered = entry(&nodes, "discovery_id", &json!("modelinfer-1"));
    assert_eq!(discovered["managed"], false);
    assert_eq!(discovered["source_settings"]["version"], 1);
    assert_eq!(discovered["source_control"]["execution_enabled"], false);
    assert_eq!(
        discovered["modelinfer_source"]["node"]["telemetry"]["measurements"]["cpu_usage"][0]["value"],
        12.5
    );
    println!(
        "Read-only ModelInfer inventory, stale observations, telemetry and source-plan isolation passed."
    );
}

async fn agent_enrollment(
    admin: Api<'_>,
    submitter: Api<'_>,
    db: &str,
    runtime: &Runtime,
    lab: &mut Lab,
    definition: &Value,
    inference: &Value,
    adapter_auth: &str,
) -> Vec<Agent> {
    Api { auth: "", ..admin }
        .check(Method::GET, "/management", None, 401, None)
        .await;
    submitter
        .post("/enrollments", json!({"node_id":"forbidden"}), 403)
        .await;
    submitter
        .post(
            "/node-sources/modelinfer/modelinfer-1",
            json!({
                "version":0,"display_name":"Unauthorized plan","capacities":capacity(),
                "resident_baseline":{},"safety_reserve":{}
            }),
            403,
        )
        .await;
    let expired = invitation(admin, "expired-node", None).await;
    sql(
        db,
        &format!(
            "UPDATE vrs_enrollments SET expires_at=now()-interval '1 second' WHERE id='{}'",
            string(&expired["id"])
        ),
    );
    let mut registration = json!({
        "protocol_version":1,"node_id":"expired-node","display_name":"Expired","instance_id":"expired",
        "boot_id":"expired-boot","session_id":"expired-session","worker_token":fixture_secret()
    });
    Api {
        auth: string(&expired["enrollment_token"]),
        ..admin
    }
    .post("/workers/register", registration.clone(), 401)
    .await;
    let revoked = invitation(admin, "revoked-invite", None).await;
    admin
        .post(
            &format!("/enrollments/{}/revoke", string(&revoked["id"])),
            json!({}),
            200,
        )
        .await;
    registration["node_id"] = json!("revoked-invite");
    Api {
        auth: string(&revoked["enrollment_token"]),
        ..admin
    }
    .post("/workers/register", registration, 401)
    .await;
    let mut agents = Vec::new();
    for index in 1..=4 {
        let id = worker(index);
        let invite = invitation(admin, &id, Some(index)).await;
        let mut config = json!({
            "controller":"http://controller:38120/api/v1","node_id":id,"display_name":id,
            "enrollment_token":invite["enrollment_token"],
            "journal":"/agent/journal.json","executors":[],"registrations":[],
        });
        if index == 1 {
            config["executors"] = json!([{"id":TASK,"url":"http://fixture:8080",
                "health_url":"http://fixture:8080/health","token":adapter_auth}]);
            config["registrations"] = json!([definition, inference]);
        }
        let mut agent = Agent {
            config,
            index,
            container: String::new(),
        };
        agent.start(lab, runtime, 1);
        agents.push(agent);
    }
    until("four agents failed to enroll", || async {
        let management = admin.get("/management").await;
        entries(&management["nodes"])
            .iter()
            .filter(|node| node["state"] == "pending")
            .count()
            == 4
    })
    .await;
    let identity = agents[0].journal(lab, "journal.identity.json");
    let journal = agents[0].journal(lab, "journal.json");
    let worker_api = Api {
        auth: token(&identity),
        ..admin
    };
    let heartbeat = json!({"session_id":journal["session_id"],"report":{}});
    worker_api
        .post("/workers/spark-01/heartbeat", heartbeat.clone(), 401)
        .await;
    let enrollment_api = Api {
        auth: string(&agents[0].config["enrollment_token"]),
        ..admin
    };
    let mut retry = json!({
        "protocol_version":1,"node_id":"spark-01","display_name":"spark-01",
        "instance_id":journal["session_id"],"boot_id":"retry-boot","session_id":journal["session_id"],
        "worker_token":identity["token"],
    });
    enrollment_api
        .post("/workers/register", retry.clone(), 200)
        .await;
    retry["worker_token"] = json!(fixture_secret());
    enrollment_api.post("/workers/register", retry, 409).await;
    for index in 1..=4 {
        let id = worker(index);
        let management = admin.get("/management").await;
        let node = entry(&management["nodes"], "id", &json!(id));
        admin.post(&format!("/nodes/{id}/approve"),json!({
            "version":node["version"],"display_name":id,"capacities":capacity(),"resident_baseline":{},"safety_reserve":{}
        }),200).await;
    }
    until("approved agents did not report", || async {
        entries(&admin.get("/nodes").await)
            .iter()
            .filter(|node| node["managed"] != false && is_fresh(node))
            .count()
            == 5
    })
    .await;
    assert_eq!(entries(&admin.get("/nodes").await).len(), 5);
    worker_api
        .post("/workers/spark-02/heartbeat", heartbeat, 403)
        .await;
    worker_api
        .check(Method::GET, "/workers/spark-02/resources", None, 403, None)
        .await;
    Api {
        auth: &fixture_secret(),
        ..admin
    }
    .check(Method::GET, "/workers/spark-01/resources", None, 401, None)
    .await;
    let idle = worker_api.get("/workers/spark-01/resources").await;
    assert_eq!(idle["telemetry_fresh"], true);
    assert!(idle["report"]["memory_available_mib"].is_number());
    assert_eq!(idle["remaining_budget"], capacity());
    until("agent executor proposals did not arrive", || async {
        entries(&admin.get("/management").await["executors"])
            .iter()
            .filter(|entry| entry["state"] == "pending")
            .count()
            == 2
    })
    .await;
    for id in [TASK, INFER] {
        let management = admin.get("/management").await;
        let entry = entry(&management["executors"], "id", &json!(id));
        admin
            .post(
                &format!("/executors/{id}"),
                json!({
                    "version":entry["version"],"enabled":true,"definition":entry["definition"]
                }),
                200,
            )
            .await;
    }
    println!(
        "Four real agents enrolled, received own-node scope and waited for explicit executor approval."
    );
    agents
}

fn permit_resources<'a>(reservations: &'a Value, permit: &Value) -> Vec<&'a Value> {
    entries(reservations)
        .iter()
        .filter(|row| row["attempt_id"] == *permit)
        .collect()
}

async fn permit_checks(
    admin: Api<'_>,
    router: Api<'_>,
    worker_api: Api<'_>,
    db: &str,
    body: &Value,
    task_id: &str,
) {
    let held = router.submit("/permits", body, 200, "all-four-hold").await;
    let permit = &held["permit_id"];
    let reservations = admin.get("/reservations").await;
    let reserved = permit_resources(&reservations, permit);
    assert_eq!(reserved.len(), 4);
    let nodes = reserved
        .into_iter()
        .map(|row| string(&row["node_id"]))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(nodes.len(), 4);
    let snapshot = worker_api.get("/workers/spark-01/resources").await;
    assert_eq!(snapshot["reserved"], resources());
    assert_eq!(snapshot["remaining_budget"]["memory_mib"], 8064);
    admin.post("/nodes/spark-04/revoke", json!({}), 409).await;
    let management = admin.get("/management").await;
    let peer = entry(&management["nodes"], "id", &json!("spark-04"));
    let mut edit = peer["definition"].clone();
    edit["version"] = peer["version"].clone();
    edit["display_name"] = peer["display_name"].clone();
    admin.post("/nodes/spark-04", edit, 409).await;
    let path = format!("/permits/{}", string(permit));
    router
        .post(
            &format!("{path}/delegate"),
            json!({"task_id":task_id,"app_task_id":"dynamic-completion"}),
            409,
        )
        .await;
    router
        .post(
            &format!("{path}/release"),
            json!({"stopped":true,"evidence":"fixture_never_started"}),
            200,
        )
        .await;
    assert!(permit_resources(&admin.get("/reservations").await, permit).is_empty());
    assert_eq!(
        worker_api.get("/workers/spark-01/resources").await["remaining_budget"],
        capacity()
    );
    admin
        .post("/nodes/spark-03/drain", json!({"draining":true}), 200)
        .await;
    let before = sql(db, "SELECT count(*) FROM vrs_permits");
    router
        .submit("/permits", body, 429, "one-peer-draining")
        .await;
    assert_eq!(sql(db, "SELECT count(*) FROM vrs_permits"), before);
    admin
        .post("/nodes/spark-03/drain", json!({"draining":false}), 200)
        .await;
    let suspect = router
        .submit("/permits", body, 200, "all-four-unknown")
        .await;
    let id = &suspect["permit_id"];
    let path = format!("/permits/{}", string(id));
    router
        .post(
            &format!("{path}/release"),
            json!({"stopped":false,"evidence":"fixture_unknown_stop"}),
            200,
        )
        .await;
    assert_eq!(
        permit_resources(&admin.get("/reservations").await, id)
            .iter()
            .filter(|row| row["state"] == "suspect")
            .count(),
        4
    );
    admin
        .post(
            &format!("{path}/confirm-stopped"),
            json!({"stopped":true,"evidence":"fixture_no_compute"}),
            200,
        )
        .await;
    println!(
        "Four resource pools reserve atomically, reject a draining peer and quarantine an unconfirmed stop."
    );
}

#[tokio::test]
#[ignore = "isolated Docker fixture with the current runtime, a legacy image and PostgreSQL"]
async fn node_management_acceptance() {
    let runtime = Runtime::current();
    let legacy_image = env::var("SCHEDULER_TEST_LEGACY_IMAGE").unwrap_or_else(|_| LEGACY.into());
    let mut lab = Lab::create("node-management");
    let (db, db_password) = lab.postgres().await;
    let dsn = format!("postgres://postgres:{db_password}@pg:5432/test");
    let [
        admin_auth,
        legacy_auth,
        router_auth,
        worker_auth,
        adapter_auth,
        platform_auth,
        gateway_auth,
        guard,
    ] = std::array::from_fn(|_| fixture_secret());
    let config=lab.private_file("config/controller.json",json!({
        "principals":[
            {"role":"admin","app_id":"admin","token":admin_auth},
            {"role":"submitter","app_id":"legacy","token":legacy_auth},
            {"role":"submitter","app_id":"v-router","token":router_auth},
            {"role":"worker","app_id":"embedded","node_id":"control","token":worker_auth},
        ],
        "nodes":[{"id":"control","capacities":capacity()}],
        "executors":[{"id":"legacy.task","app_id":"legacy","node_id":"control","task_type":"fixture.run",
            "contract_version":"1","resources":resources()}],
        "local_agent":{"node_id":"control","executors":[],"automatic_capacity":false},
    }).to_string());
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let history = legacy_history(
        &mut lab,
        &db,
        &client,
        &config,
        &dsn,
        &legacy_auth,
        &legacy_image,
    )
    .await;
    let fixture_env=lab.private_file("fixture.env",format!(
        "FIXTURE_PLATFORM={platform_auth}\nFIXTURE_ADAPTER={adapter_auth}\nFIXTURE_GUARD={guard}\n"
    ));
    let fixture = lab.start(
        "fixture",
        &[
            "--network-alias",
            "fixture",
            "--user",
            &runtime.identity,
            "--env-file",
            fixture_env.to_str().unwrap(),
            "-v",
            &mount(&env::current_exe().unwrap(), "/fixture:ro"),
            "--entrypoint",
            "/fixture",
            &runtime.image,
            "--exact",
            "fixture::node_fixture",
            "--ignored",
        ],
    );
    let fixture_origin = format!("http://{}:8080", lab.ip(&fixture));
    wait_status(&client, &format!("{fixture_origin}/ready"), None, 200).await;
    let upstream = format!("{fixture_origin}/v1");
    let fixture_api = Api {
        client: &client,
        base: &fixture_origin,
        auth: &guard,
    };

    let data = lab.root.join("data");
    lab.private_file("data/scheduler.local.json",json!({
        "url":"http://127.0.0.1:38120/api/v1","token":router_auth,"require_model_policy":true,
        "models":{"registered-vllm-cluster/cluster-chat":{"mode":"permit","executor_id":INFER,
            "completion":"synchronous","max_input_bytes":1048576,"limits":{"max_tokens":64,"n":1}}}
    }).to_string());
    let ui = if let Some(dist) = env::var_os("SCHEDULER_TEST_UI_DIR") {
        let mount_path = lab.root.join("ui");
        fs::create_dir(&mount_path).unwrap();
        assert!(
            std::process::Command::new("cp")
                .arg("-a")
                .arg(PathBuf::from(dist).join("."))
                .arg(&mount_path)
                .status()
                .unwrap()
                .success()
        );
        let index = mount_path.join("index.html");
        let html = fs::read_to_string(&index).unwrap().replacen(
            "<head>",
            &format!(
                "<head><script>window.__VOS_ACCESS_TOKEN__={};</script>",
                json!(platform_auth)
            ),
            1,
        );
        fs::write(index, html).unwrap();
        mount(&mount_path, "/ui:ro")
    } else {
        fs::create_dir(lab.root.join("ui")).unwrap();
        mount(&lab.root.join("ui"), "/ui:ro")
    };
    let controller_env=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL={dsn}\nSCHEDULER_EMBEDDED_AGENT=true\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nSCHEDULER_VOS_URL={fixture_origin}\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={gateway_auth}\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_CONTROLLER_URL=http://127.0.0.1:38120\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_MODEL_HUB_URL=\nV_SCHEDULER_OLLAMA_QA_URL=\nV_SCHEDULER_OLLAMA_EMBEDDING_URL=\nV_SCHEDULER_OLLAMA_RERANK_URL=\n"
    ));
    let controller = lab.start(
        "controller",
        &[
            "--network-alias",
            "controller",
            "--user",
            &runtime.identity,
            "--env-file",
            controller_env.to_str().unwrap(),
            "-v",
            &mount(config.parent().unwrap(), "/config"),
            "-v",
            &mount(&data, "/data"),
            "-v",
            &ui,
            "-v",
            &mount(&runtime.binary, "/scheduler:ro"),
            "--entrypoint",
            "/scheduler",
            &runtime.image,
            "controller",
            "--config",
            "/config/controller.json",
            "--listen",
            "0.0.0.0:38120",
            "--ui-dir",
            "/ui",
        ],
    );
    let ip = lab.ip(&controller);
    let control = format!("http://{ip}:38120");
    let gateway = format!("http://{ip}:8080");
    wait_status(&client, &format!("{control}/health"), None, 200).await;
    wait_status(&client, &format!("{gateway}/healthz"), None, 200).await;
    let base = format!("{control}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_auth,
    };
    let legacy = Api {
        auth: &legacy_auth,
        ..admin
    };
    let router = Api {
        auth: &router_auth,
        ..admin
    };
    let platform = Api {
        auth: &platform_auth,
        ..admin
    };
    let gateway_api = Api {
        base: &gateway,
        auth: &gateway_auth,
        ..admin
    };
    assert_eq!(
        legacy.get(&format!("/tasks/{history}")).await["status"],
        "cancelled"
    );
    println!("Legacy PostgreSQL migrated with task history preserved.");
    discovery(admin, platform, fixture_api, &db).await;
    let definition = json!({"id":TASK,"node_id":"spark-01","app_id":"dynamic-app","contract_version":"1",
        "task_type":"fixture.run","resources":resources(),"upstream_urls":[],"retry_mode":"idempotent","max_attempts":2});
    let inference = json!({"id":INFER,"node_id":"spark-01","app_id":"v-router","contract_version":"1",
        "task_type":"model.infer","resources":resources(),"upstream_urls":[upstream],"retry_mode":"none","max_attempts":1,
        "placements":(2..=4).map(|index| json!({"node_id":worker(index),"resources":resources()})).collect::<Vec<_>>()});
    let mut agents = agent_enrollment(
        admin,
        legacy,
        &db,
        &runtime,
        &mut lab,
        &definition,
        &inference,
        &adapter_auth,
    )
    .await;
    let worker_identity = agents[0].journal(&lab, "journal.identity.json");
    let worker_api = Api {
        auth: token(&worker_identity),
        ..admin
    };
    let (identity, headers) = admin
        .check(
            Method::POST,
            "/service-identities",
            Some(json!({"app_id":"dynamic-app"})),
            200,
            None,
        )
        .await;
    let identity = &identity["data"];
    assert_eq!(headers["cache-control"], "no-store");
    let application = Api {
        auth: token(identity),
        ..admin
    };
    let backend = admin
        .post(
            "/service-identities",
            json!({"app_id":"vllm-backend","permit_executors":[INFER]}),
            200,
        )
        .await;
    fixture_api
        .request(
            Method::POST,
            "/fixture-state",
            Some(json!({"backend":backend["token"],"upstream":upstream})),
            None,
        )
        .await
        .error_for_status()
        .unwrap();
    let overview = admin.get("/management").await.to_string();
    assert!(!overview.contains("token_hash"));
    for secret in [
        admin_auth.as_str(),
        legacy_auth.as_str(),
        router_auth.as_str(),
        worker_auth.as_str(),
        adapter_auth.as_str(),
        platform_auth.as_str(),
        gateway_auth.as_str(),
        guard.as_str(),
        token(&worker_identity),
        token(identity),
        token(&backend),
    ] {
        assert!(!overview.contains(secret));
    }
    application
        .check(Method::GET, "/management", None, 403, None)
        .await;
    application
        .post("/enrollments", json!({"node_id":"no-admin"}), 403)
        .await;
    let task = task("dynamic-completion", TASK);
    let submitted = application
        .submit("/tasks", &task, 202, "dynamic-completion")
        .await;
    let id = string(&submitted["task_id"]);
    let task_path = format!("/tasks/{id}");
    legacy.check(Method::GET, &task_path, None, 404, None).await;
    until("dynamic task failed to complete", || async {
        application.get(&task_path).await["status"] == "succeeded"
    })
    .await;
    assert_eq!(
        fixture_api
            .request(Method::GET, "/fixture-state", None, None)
            .await
            .json::<Value>()
            .await
            .unwrap()["jobs"],
        1
    );
    assert_eq!(
        application
            .submit("/tasks", &task, 200, "dynamic-completion")
            .await["task_id"],
        id
    );

    let permit = json!({"executor_id":INFER,"upstream_url":upstream,"model_id":"cluster-chat"});
    permit_checks(admin, router, worker_api, &db, &permit, id).await;
    gateway_checks(
        admin,
        router,
        gateway_api,
        fixture_api,
        &inference,
        &upstream,
    )
    .await;
    restart_and_revoke(
        admin,
        router,
        application,
        gateway_api,
        &mut lab,
        &mut agents,
        &runtime,
        &controller,
        &db,
        &permit,
        &task_path,
        identity,
    )
    .await;
    if env::var("KEEP_TEST_SERVICES").as_deref() == Ok("1") {
        println!("Browser acceptance fixture at {gateway}/#nodes");
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.unwrap(),
            _ = terminate.recv() => {},
        }
    }
    println!("Node management acceptance passed within the isolated test network.");
}

async fn chat(gateway: Api<'_>, expected: u16) -> Value {
    gateway
        .check(
            Method::POST,
            "/v1/chat/completions",
            Some(json!({
                "model":"registered/cluster-chat","messages":[{"role":"user","content":"fixture"}],
                "max_tokens":64,"n":1,
            })),
            expected,
            None,
        )
        .await
        .0
}

fn registration(upstream: &str) -> Value {
    json!({"service_id":"vllm-cluster","base_url":upstream,"protocol":"chat_completions",
        "visibility":"public","model":"cluster-chat","model_kind":"chat",
        "endpoints":["chat/completions"],"ttl_seconds":3600})
}

async fn gateway_checks(
    admin: Api<'_>,
    router: Api<'_>,
    gateway: Api<'_>,
    fixture: Api<'_>,
    inference: &Value,
    upstream: &str,
) {
    gateway
        .post("/api/v1/registrations", registration(upstream), 200)
        .await;
    let answer = chat(gateway, 200).await;
    assert_eq!(answer["choices"][0]["message"]["content"], ANSWER);
    let mut hold = inference.clone();
    hold["id"] = json!("fixture.peer-hold");
    hold["node_id"] = json!("spark-03");
    hold["placements"] = json!([]);
    hold["resources"]["cpu_millicores"] = json!(4000);
    admin
        .post(
            "/executors/fixture.peer-hold",
            json!({"version":0,"enabled":true,"definition":hold}),
            200,
        )
        .await;
    let blocker = router
        .submit(
            "/permits",
            &json!({"executor_id":"fixture.peer-hold","upstream_url":upstream,
        "model_id":"cluster-chat"}),
            200,
            "busy-third-peer",
        )
        .await;
    chat(gateway, 429).await;
    let calls = fixture
        .request(Method::GET, "/fixture-state", None, None)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(calls["calls"], 1);
    router
        .post(
            &format!("/permits/{}/release", string(&blocker["permit_id"])),
            json!({"stopped":true,"evidence":"fixture_budget_only"}),
            200,
        )
        .await;
    println!(
        "Gateway and backend claimed the same four-node permit; saturation of a non-head node blocked forwarding."
    );
}

#[allow(clippy::too_many_arguments)]
async fn restart_and_revoke(
    admin: Api<'_>,
    router: Api<'_>,
    application: Api<'_>,
    gateway: Api<'_>,
    lab: &mut Lab,
    agents: &mut [Agent],
    runtime: &Runtime,
    controller: &str,
    db: &str,
    permit: &Value,
    task_path: &str,
    identity: &Value,
) {
    let management = admin.get("/management").await;
    let existing = entry(&management["nodes"], "id", &json!("spark-02"));
    let mut edit = existing["definition"].clone();
    edit["capacities"]["cpu_millicores"] = json!(3500);
    edit["display_name"] = existing["display_name"].clone();
    edit["version"] = existing["version"].clone();
    admin.post("/nodes/spark-02", edit.clone(), 200).await;
    admin.post("/nodes/spark-02", edit, 409).await;
    let before = agents[1].journal(lab, "journal.identity.json");
    docker(&["restart", controller]);
    let origin = admin.base.trim_end_matches("/api/v1");
    wait_status(admin.client, &format!("{origin}/health"), None, 200).await;
    wait_status(
        gateway.client,
        &format!("{}/healthz", gateway.base),
        None,
        200,
    )
    .await;
    until("agent sessions did not recover after restart", || async {
        entries(&admin.get("/nodes").await)
            .iter()
            .filter(|node| is_fresh(node))
            .count()
            == 5
    })
    .await;
    let management = admin.get("/management").await;
    assert_eq!(
        entry(&management["nodes"], "id", &json!("spark-02"))["definition"]["capacities"]["cpu_millicores"],
        3500
    );
    assert!(agents[1].journal(lab, "journal.identity.json") == before);
    assert_eq!(application.get(task_path).await["status"], "succeeded");
    let heartbeat = "/api/v1/registrations/registered-vllm-cluster/heartbeat";
    let missing = gateway
        .check(
            Method::POST,
            heartbeat,
            Some(json!({"heartbeat_timeout_seconds":3600})),
            404,
            None,
        )
        .await
        .0;
    assert_eq!(missing["code"], "REGISTRATION_REQUIRED");
    gateway
        .post(
            heartbeat,
            registration(string(&permit["upstream_url"])),
            200,
        )
        .await;

    assert_eq!(
        chat(gateway, 200).await["choices"][0]["message"]["content"],
        ANSWER
    );
    let node_list = admin.get("/nodes").await;
    let node = entries(&node_list)
        .iter()
        .find(|node| node["modelinfer_source"]["node"]["id"] == "modelinfer-1")
        .unwrap();
    assert_eq!(node["source_settings"]["version"], 1);
    let uncertain = router.submit("/permits", permit, 200, "lost-peer").await;
    let id = &uncertain["permit_id"];
    struct PausedPeer<'a>(&'a str);
    impl Drop for PausedPeer<'_> {
        fn drop(&mut self) {
            let _ = std::process::Command::new("docker")
                .args(["unpause", self.0])
                .output();
        }
    }
    docker(&["pause", &agents[2].container]);
    let paused = PausedPeer(&agents[2].container);
    sql(
        db,
        "UPDATE vrs_nodes SET heartbeat=now()-interval '1 minute' WHERE id='spark-03'",
    );
    until("lost peer did not quarantine its permit", || async {
        entry(&router.get("/permits").await["items"], "permit_id", id)["state"] == "suspect"
    })
    .await;
    assert_eq!(
        permit_resources(&admin.get("/reservations").await, id)
            .iter()
            .filter(|row| row["state"] == "suspect")
            .count(),
        4
    );
    router
        .submit("/permits", permit, 429, "stale-third-peer")
        .await;
    admin
        .post(
            &format!("/permits/{}/confirm-stopped", string(id)),
            json!({
        "stopped":true,"evidence":"fixture_no_execution_started"}),
            200,
        )
        .await;
    drop(paused);
    until("third peer did not recover", || async {
        is_fresh(entry(&admin.get("/nodes").await, "id", &json!("spark-03")))
    })
    .await;
    admin
        .post(
            &format!("/service-identities/{}/revoke", string(&identity["id"])),
            json!({}),
            200,
        )
        .await;
    application
        .check(Method::GET, "/executors", None, 401, None)
        .await;
    admin.post("/nodes/spark-04/revoke", json!({}), 200).await;
    let old = agents[3].journal(lab, "journal.identity.json");
    docker(&["stop", &agents[3].container]);
    let fresh = invitation(admin, "spark-04", Some(4)).await;
    agents[3].config["enrollment_token"] = fresh["enrollment_token"].clone();
    agents[3].start(lab, runtime, 2);
    until("fourth peer did not return pending approval", || async {
        entry(
            &admin.get("/management").await["nodes"],
            "id",
            &json!("spark-04"),
        )["state"]
            == "pending"
    })
    .await;
    Api {
        auth: token(&old),
        ..admin
    }
    .post(
        "/workers/spark-04/heartbeat",
        json!({"session_id":"old","report":{}}),
        401,
    )
    .await;
    println!(
        "Restart, durable budgets, lost-peer quarantine, revocations and fresh re-enrollment passed."
    );
}
