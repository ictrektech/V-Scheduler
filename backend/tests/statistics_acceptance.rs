//! PostgreSQL history migration and statistics through a real Scheduler controller.
#![cfg(target_os = "linux")]

mod support;

use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    migrate::{Migrate, Migrator},
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};
use support::{Lab, fixture_secret, mount, wait_status};

static MIGRATIONS: Migrator = sqlx::migrate!("./migrations");
const NODE: &str = "statistics-node";
const MODEL_URL: &str = "http://127.0.0.1:39999";

struct Api {
    client: Client,
    base: String,
}

impl Api {
    async fn call(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
        key: Option<&str>,
    ) -> (u16, Value) {
        let mut request = self
            .client
            .request(method, format!("{}/api/v1{path}", self.base));
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        let result = request.send().await.unwrap();
        let status = result.status().as_u16();
        (status, result.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str, token: &str) -> Value {
        let (status, data) = self.call(Method::GET, path, token, None, None).await;
        assert_eq!(status, 200, "GET {path}");
        data["data"].clone()
    }

    async fn post(
        &self,
        path: &str,
        token: &str,
        body: Value,
        key: Option<&str>,
        expected: u16,
    ) -> Value {
        let (status, data) = self.call(Method::POST, path, token, Some(body), key).await;
        assert_eq!(status, expected, "POST {path}");
        data["data"].clone()
    }

    async fn rejected(&self, path: &str, token: &str, status: u16) {
        assert_eq!(
            self.call(Method::GET, path, token, None, None).await.0,
            status,
            "GET {path}"
        );
    }

    async fn permits(&self, token: &str, id: &str) -> Value {
        self.get("/permits", token).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|permit| permit["permit_id"] == id)
            .cloned()
            .unwrap()
    }
}

fn near(value: &Value, expected: f64) {
    let value = value.as_f64().unwrap();
    assert!((value - expected).abs() < 0.001, "{value} != {expected}");
}

async fn sql(db: &PgPool, query: &str) {
    sqlx::raw_sql(query).execute(db).await.unwrap();
}

fn task(id: &str, app: &str, created: i32, assigned: i32, stopped: i32, status: &str) -> String {
    format!("
        INSERT INTO vrs_tasks(id,app,idem,hash,body,status,node,created_at,updated_at)
        VALUES('{id}','{app}','{id}','fixture','{{}}','{status}','{NODE}',now()+interval '{created} seconds',now()+interval '{stopped} seconds');
        INSERT INTO vrs_reservations(attempt,task,node,resources,state,created_at,stopped_at)
        VALUES('{id}-attempt','{id}','{NODE}','{{}}','released',now()+interval '{assigned} seconds',now()+interval '{stopped} seconds');
        INSERT INTO vrs_attempts(id,task,fence,node,status,created_at,stopped_at)
        VALUES('{id}-attempt','{id}',1,'{NODE}','{status}',now()+interval '{assigned} seconds',now()+interval '{stopped} seconds');
    ")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let out = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &out);
        } else {
            fs::copy(entry.path(), out).unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires Docker with PostgreSQL and Scheduler runtime images"]
async fn statistics_history_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let mut lab = Lab::create("statistics");
    let (postgres, password) = lab.postgres().await;
    let db = PgPool::connect(&format!(
        "postgres://postgres:{password}@{}:5432/test",
        lab.ip(&postgres)
    ))
    .await
    .unwrap();
    let admin = fixture_secret();
    let alpha = fixture_secret();
    let beta = fixture_secret();
    let worker = fixture_secret();
    let node_token = fixture_secret();
    let resources = json!({"cpu_millicores":100,"memory_mib":128,"gpu_slots":0,"gpu_memory_mib":0});
    let config=lab.private_file("config/controller.json",json!({
        "principals":[
            {"role":"admin","app_id":"admin","token":admin},
            {"role":"submitter","app_id":"alpha","token":alpha,"delegated_executors":["alpha-async"]},
            {"role":"submitter","app_id":"beta","token":beta},
            {"role":"worker","app_id":"timeline-agent","node_id":"timeline-node","token":worker},
            {"role":"worker","app_id":"statistics-agent","node_id":NODE,"token":node_token}],
        "nodes":[
            {"id":NODE,"capacities":{"cpu_millicores":8000,"memory_mib":16384}},
            {"id":"timeline-node","capacities":{"cpu_millicores":4000,"memory_mib":8192}}],
        "executors":[
            {"id":"alpha-model","app_id":"alpha","node_id":NODE,"task_type":"model.infer","contract_version":"1","resources":resources,"upstream_urls":[MODEL_URL]},
            {"id":"beta-model","app_id":"beta","node_id":NODE,"task_type":"model.infer","contract_version":"1","resources":resources,"upstream_urls":[MODEL_URL]},
            {"id":"alpha-async","app_id":"alpha","node_id":NODE,"task_type":"test.generate","contract_version":"1","resources":resources},
            {"id":"alpha-timeline","app_id":"alpha","node_id":"timeline-node","task_type":"test.timeline",
                "contract_version":"1","resources":resources,"retry_mode":"idempotent","max_attempts":3}],
        "local_agent":{"node_id":NODE,"automatic_capacity":false,"executors":[]}
    }).to_string());
    let config = mount(config.parent().unwrap(), "/config");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let data = lab.root.join("data");
    fs::create_dir(&data).unwrap();
    let data_mount = mount(&data, "/data");
    let mut environment = format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nSCHEDULER_GATEWAY_DATA=/data\n"
    );
    let ui = lab.root.join("ui");
    if let Some(source) = env::var_os("SCHEDULER_UI_DIR") {
        copy_tree(Path::new(&source), &ui);
        let index = ui.join("index.html");
        let html = fs::read_to_string(&index).unwrap();
        let token = serde_json::to_string(&admin).unwrap();
        fs::write(
            index,
            html.replacen(
                "<head>",
                &format!("<head><script>window.__VOS_ACCESS_TOKEN__={token};</script>"),
                1,
            ),
        )
        .unwrap();
        environment.push_str("SCHEDULER_UI_DIR=/ui\n");
    } else {
        fs::create_dir(&ui).unwrap();
    }
    let env = lab.private_file("controller.env", environment);
    let identity = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    if let Ok(image) = env::var("SCHEDULER_LEGACY_IMAGE") {
        let legacy = lab.start(
            "legacy",
            &[
                "--user",
                &identity,
                "--env-file",
                env.to_str().unwrap(),
                "-v",
                &config,
                "-v",
                &data_mount,
                &image,
                "controller",
                "--config",
                "/config/controller.json",
                "--listen",
                "0.0.0.0:38120",
            ],
        );
        wait_status(
            &Client::new(),
            &format!("http://{}:38120/health", lab.ip(&legacy)),
            None,
            200,
        )
        .await;
        support::docker(&["rm", "-f", &legacy]);
    } else {
        let mut connection = db.acquire().await.unwrap();
        connection.ensure_migrations_table().await.unwrap();
        for migration in MIGRATIONS.iter().filter(|migration| migration.version < 10) {
            connection.apply(migration).await.unwrap();
        }
    }
    let legacy:u64=sqlx::query_scalar::<_,i64>(
        "SELECT count(*) FROM information_schema.columns WHERE table_name='vrs_permits' AND column_name='released_at'",
    ).fetch_one(&db).await.unwrap() as u64;
    assert_eq!(legacy, 0);
    sqlx::query("INSERT INTO vrs_nodes(id,capacities) VALUES($1,$2) ON CONFLICT(id) DO NOTHING")
        .bind(NODE)
        .bind(json!({"cpu_millicores":8000,"memory_mib":16384,"gpu_slots":0,"gpu_memory_mib":0}))
        .execute(&db)
        .await
        .unwrap();
    sql(&db,"INSERT INTO vrs_permits(id,app,idem,executor,node,resources,state,evidence,created_at,lease_until)
    VALUES('legacy-release','alpha','legacy-release','alpha-model','statistics-node','{}','released','legacy_stop',now()-interval '2 hours',now()+interval '1 hour')").await;
    let controller = lab.start(
        "controller",
        &[
            "--user",
            &identity,
            "--network-alias",
            "statistics",
            "--env-file",
            env.to_str().unwrap(),
            "-v",
            &config,
            "-v",
            &mount(&binary, "/scheduler:ro"),
            "-v",
            &data_mount,
            "-v",
            &mount(&ui, "/ui:ro"),
            "--entrypoint",
            "/scheduler",
            &runtime,
            "controller",
            "--config",
            "/config/controller.json",
            "--listen",
            "0.0.0.0:38120",
            "--ui-dir",
            "/ui",
        ],
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let base = format!("http://{}:38120", lab.ip(&controller));
    wait_status(&client, &format!("{base}/health"), None, 200).await;
    let api = Api { client, base };
    let url = format!("{}/api/v1/workers/{NODE}/heartbeat", api.base);
    let beat = async |client: &Client| {
        client
            .post(&url)
            .bearer_auth(&node_token)
            .json(&json!({
                "session_id":"statistics-fixture","report":{"observed_at":chrono::Utc::now(),
                  "cpu_logical_count":8,"cpu_used_percent":0,"memory_total_mib":16384,
                  "memory_available_mib":16384,"gpus":[]}
            }))
            .send()
            .await
    };
    assert_eq!(beat(&api.client).await.unwrap().status(), 200);

    assert!(api.permits(&alpha, "legacy-release").await["released_at"].is_null());
    assert_eq!(
        api.get("/statistics", &alpha).await["permits"]["occupancy"]["samples"],
        0
    );
    let extensions: Vec<String> =
        sqlx::query_scalar("SELECT extname FROM pg_extension ORDER BY extname")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(extensions, ["plpgsql"]);

    let mut history = String::from("BEGIN;");
    for (id, app, created, assigned, stopped, status) in [
        ("alpha-success", "alpha", -60, -50, -40, "succeeded"),
        ("alpha-failed", "alpha", -55, -50, -30, "failed"),
        ("alpha-cancelled", "alpha", -70, -45, -15, "cancelled"),
        ("beta-failed", "beta", -500, -400, -200, "failed"),
        ("alpha-future", "alpha", 100, 120, 140, "failed"),
        ("alpha-invalid-clock", "alpha", -70, -80, -90, "failed"),
        ("alpha-old", "alpha", -300000, -299000, -298000, "failed"),
    ] {
        history.push_str(&task(id, app, created, assigned, stopped, status));
    }
    history.push_str("
        INSERT INTO vrs_reservations(attempt,task,node,resources,state,created_at,stopped_at)
            VALUES('alpha-retry','alpha-success','statistics-node','{}','released',now()-interval '35 seconds',now()-interval '25 seconds');
        INSERT INTO vrs_attempts(id,task,fence,node,status,created_at,stopped_at)
            VALUES('alpha-retry','alpha-success',2,'statistics-node','succeeded',now()-interval '35 seconds',now()-interval '25 seconds');
        UPDATE vrs_tasks SET deleted_at=now() WHERE id='alpha-failed';
        INSERT INTO vrs_permits(id,app,idem,executor,node,resources,state,created_at,released_at)
            VALUES('alpha-timed','alpha','alpha-timed','alpha-model','statistics-node','{}',
            'released',now()-interval '14 seconds',now()-interval '10 seconds'),
            ('beta-timed','beta','beta-timed','beta-model','statistics-node','{}',
            'released',now()-interval '200 seconds',now()-interval '100 seconds');
        COMMIT;
    ");
    sql(&db, &history).await;

    let measured = api.get("/statistics", &alpha).await;
    assert_eq!(measured["first_queue_wait"]["samples"], 3);
    near(&measured["first_queue_wait"]["p50_ms"], 10_000.0);
    assert!(measured["first_queue_wait"]["p95_ms"].is_null());
    assert_eq!(measured["attempts"]["succeeded"], 2);
    assert_eq!(measured["attempts"]["failed"], 1);
    assert_eq!(measured["attempts"]["cancelled"], 1);
    near(&measured["attempts"]["failure_rate"], 1.0 / 3.0);
    near(&measured["attempts"]["occupancy"]["p50_ms"], 15_000.0);
    assert_eq!(measured["permits"]["occupancy"]["samples"], 1);
    near(&measured["permits"]["occupancy"]["p50_ms"], 4_000.0);

    let other = api.get("/statistics", &beta).await;
    assert_eq!(other["attempts"]["failed"], 1);
    assert_eq!(other["first_queue_wait"]["samples"], 1);
    near(&other["permits"]["occupancy"]["p50_ms"], 100_000.0);
    assert_eq!(
        api.get("/statistics?app_id=beta", &alpha).await["attempts"]["failed"],
        1
    );
    api.rejected("/statistics", "", 401).await;
    api.rejected("/statistics", &worker, 403).await;

    let history = api.get("/permits?state=released&limit=1", &alpha).await;
    assert_eq!(history["items"].as_array().unwrap().len(), 1);
    assert_eq!(history["items"][0]["app_id"], "alpha");
    assert_eq!(history["items"][0]["state"], "released");
    assert_eq!(history["next_cursor"], "1");
    api.rejected("/permits?state=invalid", &alpha, 422).await;
    let acquire = async |model_id, key| {
        assert_eq!(beat(&api.client).await.unwrap().status(), 200);
        api.post(
            "/permits",
            &alpha,
            json!({
                "executor_id":"alpha-model","upstream_url":MODEL_URL,"model_id":model_id
            }),
            Some(key),
            200,
        )
        .await
    };
    let acquired = acquire("statistics-model", "statistics-release").await;
    let id = acquired["permit_id"].as_str().unwrap();
    api.post(
        &format!("/permits/{id}/renew"),
        &alpha,
        json!({}),
        None,
        200,
    )
    .await;
    api.post(
        &format!("/permits/{id}/release"),
        &alpha,
        json!({"stopped":false,"evidence":"statistics_unknown"}),
        None,
        200,
    )
    .await;
    let suspect = api.get("/permits?state=suspect", &alpha).await["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["permit_id"] == id)
        .cloned()
        .unwrap();
    assert!(suspect["released_at"].is_null());
    api.post(
        &format!("/permits/{id}/confirm-stopped"),
        &admin,
        json!({"stopped":true,"evidence":"isolated_test_did_not_start_compute"}),
        None,
        200,
    )
    .await;
    let stopped = api.permits(&alpha, id).await;
    let at =
        chrono::DateTime::parse_from_rfc3339(stopped["released_at"].as_str().unwrap()).unwrap();
    let until =
        chrono::DateTime::parse_from_rfc3339(stopped["lease_until"].as_str().unwrap()).unwrap();
    assert!(at < until);
    api.post(
        &format!("/permits/{id}/release"),
        &alpha,
        json!({"stopped":true,"evidence":"idempotent_stop"}),
        None,
        200,
    )
    .await;
    assert_eq!(
        api.permits(&alpha, id).await["released_at"],
        stopped["released_at"]
    );

    let bridge = acquire("statistics-handoff", "statistics-handoff-permit").await;
    let bridge = bridge["permit_id"].as_str().unwrap();
    let submit = async |app_task_id, executor, task_type| {
        api.post("/tasks",&alpha,json!({"protocol_version":1,"app_task_id":app_task_id,
            "executor":{"id":executor,"contract_version":"1","task_type":task_type},"parameters":{},"inputs":[]}),
            Some(app_task_id),202).await
    };
    let bridged = submit("statistics-handoff", "alpha-async", "test.generate").await;
    let path = format!("/permits/{bridge}/delegate");
    let handoff = async || {
        api.post(
            &path,
            &alpha,
            json!({"task_id":bridged["task_id"],"app_task_id":"statistics-handoff"}),
            None,
            200,
        )
        .await
    };
    assert_eq!(handoff().await["state"], "delegated");
    let first = api.permits(&alpha, bridge).await["released_at"].clone();
    assert!(first.is_string());
    handoff().await;
    assert_eq!(api.permits(&alpha, bridge).await["released_at"], first);
    sqlx::query("UPDATE vrs_permits SET released_at=NULL WHERE id=$1")
        .bind(bridge)
        .execute(&db)
        .await
        .unwrap();
    handoff().await;
    assert!(api.permits(&alpha, bridge).await["released_at"].is_null());

    let mut more = String::from("BEGIN;");
    for index in 0..17 {
        more.push_str(&task(
            &format!("alpha-sample-{index}"),
            "alpha",
            -30,
            -28,
            -25,
            "succeeded",
        ));
    }
    more.push_str("COMMIT;");
    sql(&db, &more).await;
    let enough = api.get("/statistics", &alpha).await;
    assert_eq!(enough["first_queue_wait"]["samples"], 20);
    near(&enough["first_queue_wait"]["p50_ms"], 2_000.0);
    near(&enough["first_queue_wait"]["p95_ms"], 10_750.0);
    assert_eq!(enough["attempts"]["occupancy"]["samples"], 21);
    near(&enough["attempts"]["occupancy"]["p95_ms"], 20_000.0);
    near(&enough["attempts"]["failure_rate"], 0.05);
    assert_eq!(
        api.get("/statistics", &admin).await["attempts"]["occupancy"]["samples"],
        22
    );

    sql(&db,"INSERT INTO vrs_events(task,app,status,version,progress,created_at)
        SELECT 'alpha-success','alpha','running',i,jsonb_build_object('percent',i/100.0,'stage','decode',
        'message','timeline checkpoint '||i),now()-interval '1 minute'+i*interval '1 second' FROM generate_series(1,55) i").await;
    let path = "/tasks/alpha-success/events";
    let timeline = api.get(&format!("{path}?limit=50"), &alpha).await;
    assert_eq!(timeline["items"].as_array().unwrap().len(), 50);
    assert_eq!(timeline["items"][0]["version"], 55);
    assert_eq!(timeline["items"][0]["progress"]["stage"], "decode");
    assert!(timeline["items"][0]["created_at"].is_string());
    let cursor = timeline["next_cursor"].as_str().unwrap();
    let older = api
        .get(&format!("{path}?limit=50&cursor={cursor}"), &alpha)
        .await;
    assert_eq!(older["items"].as_array().unwrap().len(), 5);
    assert_eq!(older["items"][0]["version"], 5);
    assert!(older["next_cursor"].is_null());
    api.rejected(path, &beta, 404).await;
    api.rejected(path, &worker, 403).await;
    api.rejected(path, "", 401).await;
    api.rejected(&format!("{path}?cursor=-1"), &alpha, 422)
        .await;
    assert_eq!(
        api.get(&format!("{path}?limit=50"), &alpha).await["items"],
        timeline["items"]
    );

    println!("SCHEDULER_STATISTICS_ACCEPTANCE_PASSED");
    if env::var("KEEP_TEST_SERVICES").as_deref() == Ok("1") {
        let task = submit("experience-live-task", "alpha-timeline", "test.timeline").await;
        let task_id = task["task_id"].as_str().unwrap();
        let empty = json!({"cpu_millicores":0,"memory_mib":0,"gpu_slots":0,"gpu_memory_mib":0});
        sqlx::query("UPDATE vrs_permits SET resources=$1 WHERE resources='{}'")
            .bind(&empty)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE vrs_reservations SET resources=$1 WHERE resources='{}'")
            .bind(&empty)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO vrs_permits(id,app,idem,executor,node,resources,state,metadata,lease_until)
            SELECT 'ui-'||id,'alpha','ui-'||id,'alpha-model',$1,$2,state,
            jsonb_build_object('model_id',model),now()+interval '1 hour'
            FROM (VALUES('active','active','statistics-live-model'),('suspect','suspect','statistics-unconfirmed-model')) as fixture(id,state,model)")
            .bind(NODE).bind(&resources).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO vrs_permits(id,app,idem,executor,node,resources,state,metadata)
            SELECT 'ui-page-'||i,'alpha','ui-page-'||i,'alpha-model',$1,$2,'released','{\"model_id\":\"pagination-test\"}' FROM generate_series(1,51) i")
            .bind(NODE).bind(&empty).execute(&db).await.unwrap();
        lab.private_file("ui-task.json", json!({"task_id":task_id}).to_string());
        lab.private_file(
            "evidence.json",
            json!({"date":chrono::Utc::now(),"alpha_statistics":enough,"ui_url":api.base})
                .to_string(),
        );
        lab.private_file(
            "services.json",
            json!({"pid":std::process::id(),"controller":controller,"url":api.base}).to_string(),
        );
        println!(
            "Isolated browser fixture at {}. Evidence: {}",
            api.base,
            lab.root.display()
        );
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {
            _=tokio::signal::ctrl_c()=>{},
            _=terminate.recv()=>{},
        }
    }
}
