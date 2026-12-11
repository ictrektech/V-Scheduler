//! Optional CUDA consumer acceptance, using the installed application image and read-only weights.
use crate::{
    Api, Client, Lab, Method, PathBuf, Value, docker, env, fixture_secret, json, list, mount, text,
    wait_status, with,
};
use std::{fs, time::Duration};

const ID: &str = "image-consumer-node";
const EXECUTOR: &str = "image-studio.generate";
const BRIDGE: &str = "v-router.image.bridge";

#[tokio::test]
#[ignore = "requires an authorized idle GPU, an installed Image Studio image and read-only model weights"]
async fn image_consumer_queue_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let installed = env::var("SCHEDULER_TEST_IMAGE_APP").ok();
    let image = env::var("SCHEDULER_TEST_IMAGE_RUNTIME")
        .ok()
        .or_else(|| {
            installed
                .as_ref()
                .map(|name| docker(&["inspect", "--format", "{{.Config.Image}}", name]))
        })
        .expect("set SCHEDULER_TEST_IMAGE_RUNTIME or SCHEDULER_TEST_IMAGE_APP");
    let models = env::var_os("SCHEDULER_TEST_IMAGE_MODEL_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let name = installed.as_ref()?;
            let mounts: Value =
                serde_json::from_str(&docker(&["inspect", "--format", "{{json .Mounts}}", name]))
                    .unwrap();
            list(&mounts)
                .iter()
                .find(|mount| mount["Destination"] == "/modelhub")
                .and_then(|mount| mount["Source"].as_str())
                .map(PathBuf::from)
        })
        .expect("set SCHEDULER_TEST_IMAGE_MODEL_DIR for the read-only Model Hub weights");
    assert!(
        models.is_dir(),
        "the read-only model weight directory must be available"
    );
    let gpu = env::var("SCHEDULER_TEST_GPU_DEVICE").unwrap_or_else(|_| "0".into());
    assert!(gpu.bytes().all(|byte| byte.is_ascii_digit()) && !gpu.is_empty());
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("image-consumer");
    let (db, password) = lab.postgres().await;
    let [
        admin_key,
        app_key,
        worker_key,
        adapter_key,
        other_key,
        router_key,
        gateway_key,
    ] = std::array::from_fn(|_| fixture_secret());
    let callback = "http://image-consumer:5000";
    let router_origin = "http://127.0.0.1:38120/api/v1";
    let api_path=lab.private_file("config/controller.json",json!({
        "principals":[
            {"token":admin_key,"role":"admin","app_id":"admin"},
            {"token":app_key,"role":"submitter","app_id":"image-studio"},
            {"token":other_key,"role":"submitter","app_id":"other"},
            {"token":worker_key,"role":"worker","app_id":"agent","node_id":ID},
            {"token":router_key,"role":"submitter","app_id":"v-router","delegated_executors":[EXECUTOR]},
        ],
        "nodes":[{"id":ID,"capacities":{"cpu_millicores":4000,"memory_mib":16384,"gpu_slots":1,"gpu_memory_mib":16384}}],
        "executors":[
            {"id":EXECUTOR,"contract_version":"1","task_type":"image.generate","node_id":ID,"app_id":"image-studio",
                "resources":{"cpu_millicores":2000,"memory_mib":8192,"gpu_slots":1,"gpu_memory_mib":8192}},
            {"id":"v-router.local.infer","contract_version":"1","task_type":"model.infer","node_id":ID,"app_id":"v-router",
                "upstream_urls":["http://image-consumer:5000"],"resources":{"cpu_millicores":1000,"memory_mib":1024,"gpu_slots":1,"gpu_memory_mib":1024}},
            {"id":BRIDGE,"contract_version":"1","task_type":"model.infer","node_id":ID,"app_id":"v-router",
                "upstream_urls":[callback],"resources":{"cpu_millicores":1000,"memory_mib":1024,"gpu_slots":1,"gpu_memory_mib":8192}},
        ]
    }).to_string());
    lab.private_file("gateway/scheduler.local.json",json!({
        "url":router_origin,"token":router_key,"require_model_policy":true,"models":{"app-image-studio/sd-turbo":{
            "mode":"delegated","executor_id":BRIDGE,"max_input_bytes":1048576,
            "limits":{"width":512,"height":512,"steps":120,"batch_count":1,"n":1}
        }}
    }).to_string());
    let config=lab.private_file("controller.env",format!(
        "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\nSCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\nV_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\nV_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\nV_ROUTER_REQUIRE_KEY=true\nV_ROUTER_API_KEY={gateway_key}\nV_ROUTER_IMAGE_STUDIO_URL={callback}\nV_ROUTER_DISCOVERY_INTERVAL=1s\n"
    ));
    let controller = lab.start(
        "controller",
        &[
            "--network-alias",
            "controller",
            "--user",
            &user,
            "--env-file",
            config.to_str().unwrap(),
            "-v",
            &mount(api_path.parent().unwrap(), "/config:ro"),
            "-v",
            &mount(&lab.root.join("gateway"), "/data"),
            "-v",
            &mount(&binary, "/scheduler:ro"),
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
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let ip = lab.ip(&controller);
    let origin = format!("http://{ip}:38120");
    let gateway_origin = format!("http://{ip}:8080");
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    wait_status(&client, &format!("{gateway_origin}/healthz"), None, 200).await;

    let data = lab.root.join("app-data");
    fs::create_dir(&data).unwrap();
    let settings=lab.private_file("app.env",format!(
        "IMAGE_STUDIO_SCHEDULER_URL=http://controller:38120/api/v1\nIMAGE_STUDIO_SCHEDULER_TOKEN={app_key}\nIMAGE_STUDIO_SCHEDULER_EXECUTOR_TOKEN={adapter_key}\nIMAGE_STUDIO_VOS_SSO_ENABLED=false\nIMAGE_STUDIO_IMMICH_AUTO_PROVISION=false\nIMAGE_STUDIO_MOCK_WHEN_RUNTIME_MISSING=false\nMODEL_HUB_API_URL=http://127.0.0.1:35005\nMODEL_HUB_SHARED_MODELS_PATH=/modelhub\nIMAGE_STUDIO_DATA_DIR=/data\n"
    ));
    let app = lab.start(
        "consumer",
        &[
            "--user",
            &user,
            "--network-alias",
            "image-consumer",
            "--gpus",
            &format!("device={gpu}"),
            "--env-file",
            settings.to_str().unwrap(),
            "-v",
            &mount(&models, "/modelhub:ro"),
            "-v",
            &mount(&data, "/data"),
            &image,
            "python3",
            "-m",
            "uvicorn",
            "app.main:app",
            "--host",
            "0.0.0.0",
            "--port",
            "5000",
        ],
    );
    let app_origin = format!("http://{}:5000", lab.ip(&app));
    wait_status(&client, &format!("{app_origin}/health"), None, 200).await;
    let base = format!("{origin}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_key,
    };
    let tenant = Api {
        auth: &app_key,
        ..admin
    };
    let other = Api {
        auth: &other_key,
        ..admin
    };
    let router = Api {
        auth: &router_key,
        ..admin
    };
    let gateway = Api {
        base: &gateway_origin,
        auth: &gateway_key,
        ..admin
    };
    let image_api = Api {
        base: &app_origin,
        auth: "",
        ..admin
    };

    let first = generate(image_api, 4).await;
    let second = generate(image_api, 4).await;
    let one = job_path(admin, text(&first["job_id"])).await;
    let two = job_path(admin, text(&second["job_id"])).await;
    for path in [&one, &two] {
        assert_eq!(admin.get(path).await["status"], "queued");
    }
    let job_id = text(&first["job_id"]);
    let replay = json!({"protocol_version":1,"app_task_id":job_id,"executor":{
        "id":EXECUTOR,"contract_version":"1","task_type":"image.generate"},
        "parameters":{"user_key":first["user_key"],"job_id":job_id},"inputs":[]});
    assert_eq!(
        tenant.submit("/tasks", &replay, 200, job_id).await["task_id"],
        one.trim_start_matches("/tasks/")
    );
    tenant
        .submit(
            "/tasks",
            &with(&replay, "app_task_id", json!("different")),
            409,
            job_id,
        )
        .await;
    other.check(Method::GET, &one, None, 404, None).await;
    tenant.check(Method::GET, "/nodes", None, 403, None).await;
    let journal=lab.private_file("agent/agent.json",json!({
        "controller":"http://controller:38120/api/v1","node_id":ID,"token":worker_key,
        "journal":"/agent/journal.json","executors":[{"id":EXECUTOR,"url":format!("{callback}/api/v1"),"token":adapter_key}],
    }).to_string());
    let run_agent = |lab: &mut Lab, name: &str| {
        lab.start(
            name,
            &[
                "--user",
                &user,
                "-v",
                &mount(journal.parent().unwrap(), "/agent"),
                "-v",
                &mount(&binary, "/scheduler:ro"),
                "--entrypoint",
                "/scheduler",
                &runtime,
                "agent",
                "--config",
                "/agent/agent.json",
            ],
        )
    };
    let agent = run_agent(&mut lab, "agent");
    let active = phase(admin, &one, &["running", "succeeded", "failed"]).await;
    if active == "running" {
        assert_eq!(admin.get(&two).await["status"], "queued");
        let reservations = admin.get("/reservations").await;
        assert_eq!(list(&reservations).len(), 1);
        assert_eq!(reservations[0]["resources"]["gpu_slots"], 1);
    }
    for path in [&one, &two] {
        assert_eq!(
            phase(admin, path, &["succeeded", "failed"]).await,
            "succeeded"
        );
    }
    png(&data, &first);
    png(&data, &second);
    assert!(list(&admin.get("/reservations").await).is_empty());
    println!(
        "Image consumer queued two CUDA requests, honored tenant isolation and wrote valid PNGs."
    );

    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let candidates = gateway
                .check(Method::GET, "/v1/models", None, 200, None)
                .await
                .0;
            if candidates["data"].as_array().is_some_and(|models| {
                models
                    .iter()
                    .any(|model| model["id"] == "image-studio/sd-turbo")
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("bundled gateway discovered the image consumer");
    let proxy = async {
        let response=gateway.check(Method::POST,"/v1/images/generations",Some(json!({
            "model":"image-studio/sd-turbo","prompt":"A red ceramic cube on a white table","size":"256x256","steps":4,"n":1,
        })),202,None).await.0;
        let path = job_path(admin, text(&response["id"])).await;
        assert_eq!(
            phase(admin, &path, &["succeeded", "failed"]).await,
            "succeeded"
        );
        let history = router.get("/permits").await;
        assert!(
            list(&history["items"])
                .iter()
                .any(|permit| permit["model_id"] == "sd-turbo"
                    && permit["state"] == "released"
                    && permit["evidence"]
                        == format!("delegated_task:{}", path.trim_start_matches("/tasks/")))
        );
        png(&data, &response["image_studio_job"]);
    };
    proxy.await;

    docker(&["restart", &controller]);
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    assert_eq!(admin.get(&one).await["status"], "succeeded");
    let drain = format!("/nodes/{ID}/drain");
    admin.post(&drain, json!({"draining":true}), 200).await;
    let queued = generate(image_api, 4).await;
    let queued = job_path(admin, text(&queued["job_id"])).await;
    assert_eq!(admin.get(&queued).await["status"], "queued");
    tenant
        .post(&format!("{queued}/cancel"), json!({}), 200)
        .await;
    assert_eq!(phase(admin, &queued, &["cancelled"]).await, "cancelled");
    assert!(list(&admin.get("/reservations").await).is_empty());
    admin.post(&drain, json!({"draining":false}), 200).await;
    let permit = router
        .submit(
            "/permits",
            &json!({"executor_id":"v-router.local.infer","upstream_url":callback,
        "model_id":"test-model"}),
            200,
            "online-fixture",
        )
        .await;
    let permit_path = format!("/permits/{}", text(&permit["permit_id"]));
    let blocked = generate(image_api, 4).await;
    let blocked = job_path(admin, text(&blocked["job_id"])).await;
    assert_eq!(admin.get(&blocked).await["status"], "queued");
    router
        .post(
            &format!("{permit_path}/release"),
            json!({"stopped":false,"evidence":"fixture_unknown"}),
            200,
        )
        .await;
    assert_eq!(admin.get("/reservations").await[0]["state"], "suspect");
    assert_eq!(admin.get(&blocked).await["status"], "queued");
    admin
        .post(
            &format!("{permit_path}/confirm-stopped"),
            json!({"stopped":true,"evidence":"fixture_no_compute_started"}),
            200,
        )
        .await;
    assert_eq!(
        phase(admin, &blocked, &["succeeded", "failed"]).await,
        "succeeded"
    );

    let cancelled = generate(image_api, 120).await;
    let cancelled = job_path(admin, text(&cancelled["job_id"])).await;
    assert_eq!(
        phase(admin, &cancelled, &["running", "succeeded", "failed"]).await,
        "running"
    );
    tenant
        .post(&format!("{cancelled}/cancel"), json!({}), 200)
        .await;
    assert_eq!(
        phase(admin, &cancelled, &["cancelled", "succeeded", "failed"]).await,
        "cancelled"
    );
    assert!(list(&admin.get("/reservations").await).is_empty());

    let crashed = generate(image_api, 120).await;
    let crashed = job_path(admin, text(&crashed["job_id"])).await;
    assert_eq!(
        phase(admin, &crashed, &["running", "succeeded", "failed"]).await,
        "running"
    );
    docker(&["kill", &agent]);
    let task = crashed.trim_start_matches("/tasks/");
    docker(&[
        "exec",
        &db,
        "psql",
        "-U",
        "postgres",
        "-d",
        "test",
        "-c",
        &format!(
            "UPDATE vrs_reservations SET lease_until=now()-interval '1 second' WHERE task='{task}'"
        ),
    ]);
    assert_eq!(phase(admin, &crashed, &["recovering"]).await, "recovering");
    assert_eq!(list(&admin.get("/reservations").await).len(), 1);
    run_agent(&mut lab, "agent-restarted");
    phase(admin, &crashed, &["cancelled", "succeeded", "failed"]).await;
    assert_eq!(admin.get(&crashed).await["fence"], 1);
    assert!(list(&admin.get("/reservations").await).is_empty());
    println!(
        "Bundled gateway handoff, restart, drain, confirmed cancellation and Agent journal recovery passed."
    );
}

async fn phase(api: Api<'_>, path: &str, expected: &[&str]) -> String {
    tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            let task = api.get(path).await;
            let phase = text(&task["status"]);
            if expected.contains(&phase) {
                return phase.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("task did not reach {expected:?}"))
}
async fn generate(api: Api<'_>, steps: u16) -> Value {
    let size = if steps > 4 { 512 } else { 256 };
    let response=api.client.post(format!("{}/api/v1/generate",api.base)).header("X-User-ID","scheduler-e2e")
        .json(&json!({"model_key":"sd-turbo","prompt":"A small red ceramic cube on a white table",
            "width":size,"height":size,"steps":steps,"cfg_scale":1,"sampler":"euler","seed":42,"batch_count":1}))
        .send().await.unwrap();
    assert_eq!(
        response.status().as_u16(),
        200,
        "image consumer job submission"
    );
    response.json().await.unwrap()
}
async fn job_path(admin: Api<'_>, job_id: &str) -> String {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let tasks = admin.get("/tasks").await;
            if let Some(task) = list(&tasks["items"])
                .iter()
                .find(|task| task["app_task_id"] == job_id)
            {
                return format!("/tasks/{}", text(&task["task_id"]));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("consumer did not submit a durable Scheduler task")
}
fn png(directory: &std::path::Path, job: &Value) {
    let file = directory
        .join("sessions")
        .join(text(&job["user_key"]))
        .join(text(&job["job_id"]))
        .join("output.png");
    let bytes = fs::read(file).expect("consumer PNG");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}
