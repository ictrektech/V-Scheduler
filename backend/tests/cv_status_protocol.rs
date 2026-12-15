//! 传统 CV 任务的状态接入、健康判定、多通道并发与离线分片验收。
use reqwest::{Client, Method};
use serde_json::{Value, json};
use std::{
    env,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

#[path = "support/scheduler_api.rs"]
mod scheduler_api;
mod support;
use scheduler_api::Api;
use support::{Lab, fixture_secret, mount, wait_status};

const NODE: &str = "cv-node";
const SECOND: &str = "cv-node-b";
const EXECUTOR: &str = "cv.vision.detect";
const SESSION: &str = "cv-session";
const SECOND_SESSION: &str = "cv-session-b";
const SLOW_EXECUTOR: &str = "cv.vision.slow";
const TIGHT: &str = "cv-node-tight";

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("API list")
}
fn text(value: &Value) -> &str {
    value.as_str().expect("API text")
}
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 节点心跳同时刷新节点心跳时间、上报时间与执行器健康，过期后任务不再派单。
async fn heartbeat(worker: Api<'_>, node: &str, session: &str, executor: &str) {
    worker
        .post(
            &format!("/workers/{node}/heartbeat"),
            json!({"session_id":session,"report":{
                "memory_available_mib":8192,"memory_total_mib":8192,
                "executor_health":{executor:{"healthy":true,"observed_at":chrono::Utc::now()}}
            }}),
            200,
        )
        .await;
}

/// 领取命令：lanes 是 Agent 声明的并发通道数。
async fn claim(worker: Api<'_>, node: &str, session: &str, lanes: i64) -> Vec<Value> {
    worker
        .post(
            &format!("/workers/{node}/commands/claim"),
            json!({"session_id":session,"lanes":lanes}),
            200,
        )
        .await["commands"]
        .clone()
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// 等到 PostgreSQL 真正对外提供 TCP 服务再启动控制器。
/// 官方镜像初始化期会先起一个只监听 unix socket 的临时实例，pg_isready 会对它返回成功，
/// 此时控制器连 pg:5432 会被挂住而不是立即失败。
async fn wait_database(container: &str, password: &str) {
    let deadline = Duration::from_secs(120);
    let started = std::time::Instant::now();
    while started.elapsed() < deadline {
        let ready = Command::new("docker")
            .args([
                "exec",
                "-e",
                &format!("PGPASSWORD={password}"),
                container,
                "psql",
                "-h",
                "127.0.0.1",
                "-U",
                "postgres",
                "-d",
                "test",
                "-Atc",
                "select 1",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if ready {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("isolated PostgreSQL did not start serving TCP connections");
}

/// 命令里的 task_id 是调度任务 ID，不是业务任务 ID。
fn task_ids(commands: &[Value]) -> Vec<String> {
    let mut ids: Vec<String> = commands
        .iter()
        .map(|command| text(&command["task_id"]).to_string())
        .collect();
    ids.sort();
    ids
}

async fn submit_task(app: Api<'_>, business_task_id: &str, algorithm_id: &str) -> Value {
    let body = json!({"protocol_version":1,"app_task_id":business_task_id,
        "executor":{"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect"},
        "algorithm_id":algorithm_id,
        "parameters":{"camera_id":business_task_id},"inputs":[]});
    app.submit("/tasks", &body, 202, business_task_id).await
}

/// 对外状态上报：业务任务 ID + 算法 ID 定位任务，事件 ID 唯一。
async fn report(
    app: Api<'_>,
    business: &str,
    processed: i64,
    input_ts: i64,
    inference_ts: i64,
    sequence: i64,
) -> Value {
    let body = json!({
        "version":"1.0","event_type":"task.status.update",
        "event_id":format!("{business}-event-{sequence}"),
        "algorithm_id":"algo_stream_video_analyze",
        "task_id":business,"state":"RUNNING",
        "progress":50.0,"stage":"detect_and_track",
        "timestamp":now_ms(),
        "extensions":{
            "camera_id":business,"processed_frames":processed,
            "last_input_frame_ts_ms":input_ts,"last_inference_ts_ms":inference_ts,
            "sequence":sequence
        }
    });
    app.post("/tasks/status", body, 200).await
}

/// 单节点语义：旧 Agent 单通道、多通道饱和、状态接入协议、跨应用隔离与离线分片。
#[tokio::test]
#[ignore = "requires Docker with the application runtime and an isolated PostgreSQL image"]
async fn cv_status_protocol_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("cv-status");
    let (database, password) = lab.postgres().await;
    wait_database(&database, &password).await;
    let [admin_key, app_key, worker_key, other_key] = std::array::from_fn(|_| fixture_secret());
    let config_path = lab.private_file(
        "config/controller.json",
        json!({
            "principals":[
                {"token":admin_key,"role":"admin","app_id":"admin"},
                {"token":app_key,"role":"submitter","app_id":"vision-app"},
                {"token":worker_key,"role":"worker","app_id":"agent","node_id":NODE},
                {"token":other_key,"role":"submitter","app_id":"other-app"}
            ],
            "nodes":[
                {"id":NODE,"capacities":{"cpu_millicores":4000,"memory_mib":8192},"execution_lanes":2},
                {"id":SECOND,"capacities":{"cpu_millicores":4000,"memory_mib":8192},"execution_lanes":1}
            ],
            "executors":[
                {"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect","node_id":NODE,
                 "app_id":"vision-app","perception_level":"L2",
                 "heartbeat_interval_seconds":10,"retry_mode":"idempotent","max_attempts":3,
                 "resources":{"cpu_millicores":1000,"memory_mib":2048}}
            ]
        })
        .to_string(),
    );
    let env_path = lab.private_file(
        "controller.env",
        format!(
            "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\n\
             SCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\n\
             V_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\n\
             V_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\n"
        ),
    );
    // /data 必须先由测试创建：Docker 自动创建的挂载点属主是 root，
    // 非 root 身份运行的控制器写不进状态文件，起不来也拿不到 /health。
    std::fs::create_dir_all(lab.root.join("gateway")).unwrap();
    let controller = lab.start(
        "controller",
        &[
            "--network-alias",
            "controller",
            "--user",
            &user,
            "--env-file",
            env_path.to_str().unwrap(),
            "-v",
            &mount(config_path.parent().unwrap(), "/config:ro"),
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
    let origin = format!("http://{}:38120", lab.ip(&controller));
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    let base = format!("{origin}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_key,
    };
    let app = Api {
        auth: &app_key,
        ..admin
    };
    let worker = Api {
        auth: &worker_key,
        ..admin
    };

    heartbeat(worker, NODE, SESSION, EXECUTOR).await;

    // 单通道领取：旧 Agent 不声明并发能力时只能领到一条命令。
    let first = submit_task(app, "camera-003-analysis", "algo_stream_video_analyze").await;
    assert_eq!(first["status"], "queued");
    let first_id = text(&first["task_id"]).to_string();
    let second = submit_task(app, "camera-004-analysis", "algo_stream_video_analyze").await;
    assert_eq!(second["status"], "queued");
    let second_id = text(&second["task_id"]).to_string();

    let single = claim(worker, NODE, SESSION, 1).await;
    assert_eq!(
        single.len(),
        1,
        "an agent that declares one lane gets one command"
    );

    // 声明并发通道后，同一节点可以同时持有多条命令。
    let lanes = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(lanes.len(), 2, "a two lane node must hand out two commands");
    let mut expected = vec![first_id.clone(), second_id.clone()];
    expected.sort();
    assert_eq!(task_ids(&lanes), expected);

    // 通道用尽时不再领取新任务，已占用的预约不隐藏。
    let third = submit_task(app, "camera-005-analysis", "algo_stream_video_analyze").await;
    assert_eq!(third["status"], "queued");
    let saturated = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(
        saturated.len(),
        2,
        "a saturated node keeps only its active commands"
    );
    assert_eq!(
        task_ids(&saturated),
        expected,
        "a saturated node must not pick up another task"
    );

    // 对外状态接入：上报、幂等去重与查询。
    let event = json!({
        "version":"1.0","event_type":"task.status.update",
        "event_id":"fa2b6988-2807-4543-bb13-07ad658fb549",
        "algorithm_id":"algo_stream_video_analyze",
        "task_id":"camera-003-analysis",
        "state":"RUNNING","progress":37.5,"stage":"detect_and_track",
        "message":"正在处理视频","timestamp":1736659820123_i64,
        "extensions":{"camera_id":"camera-003","processed_frames":183420,
            "last_input_frame_ts_ms":1736659820001_i64,"last_inference_ts_ms":1736659820003_i64,
            "queue_depth":2,"sequence":128}
    });
    let accepted = app.post("/tasks/status", event.clone(), 200).await;
    assert_eq!(accepted["accepted"], json!(true));
    assert_eq!(accepted["duplicate"], json!(false));
    let replay = app.post("/tasks/status", event.clone(), 200).await;
    assert_eq!(
        replay["duplicate"],
        json!(true),
        "the same event must not be counted twice"
    );
    assert_eq!(replay["version"], accepted["version"]);

    // 旧的事件键 seq 与 event_id 等价。
    let mut legacy = event.clone();
    let seq = legacy["event_id"].as_str().unwrap().to_string();
    legacy.as_object_mut().unwrap().remove("event_id");
    legacy["seq"] = json!(seq);
    let legacy_result = app.post("/tasks/status", legacy, 200).await;
    assert_eq!(legacy_result["duplicate"], json!(true));

    // 对外查询：进度换算为 0..100，健康与调度生命周期分开呈现。
    let view = app.get("/tasks/status/camera-003-analysis").await;
    assert_eq!(view["state"], "RUNNING");
    assert_eq!(view["progress"], json!(37.5));
    assert_eq!(view["stage"], "detect_and_track");
    assert_eq!(view["perception_level"], "L2");
    assert_eq!(view["health"]["state"], "HEALTHY");
    assert_eq!(view["scheduler"]["status"], "assigned");
    assert_eq!(view["scheduler"]["node_id"], NODE);

    // 非法状态与越界进度必须被拒绝。
    let mut invalid_state = event.clone();
    invalid_state["event_id"] = json!("00000000-0000-4000-8000-000000000001");
    invalid_state["state"] = json!("CANCELLED");
    app.check(
        Method::POST,
        "/tasks/status",
        Some(invalid_state),
        422,
        None,
    )
    .await;
    let mut invalid_progress = event.clone();
    invalid_progress["event_id"] = json!("00000000-0000-4000-8000-000000000002");
    invalid_progress["progress"] = json!(180.0);
    app.check(
        Method::POST,
        "/tasks/status",
        Some(invalid_progress),
        422,
        None,
    )
    .await;

    // 其他应用看不到别人的任务状态：身份有效，但可见范围之外。
    let other = Api {
        auth: &other_key,
        ..admin
    };
    other
        .check(
            Method::GET,
            "/tasks/status/camera-003-analysis",
            None,
            404,
            None,
        )
        .await;

    // Reverse lexical order to catch cursor gaps after LIMIT.
    for name in ["zzz", "aaa"] {
        app.post("/tasks/status",json!({"version":"1.0","event_type":"task.status.update",
            "event_id":format!("page-{name}"),"algorithm_id":"page","task_id":name,"state":"RUNNING",
            "extensions":{"sequence":50,"producer_epoch":1}}),200).await;
    }
    let page = app.get("/tasks/status?algorithm_id=page&limit=1").await;
    assert_eq!(page["items"][0]["task_id"], "zzz");
    let next = app
        .get(&format!(
            "/tasks/status?algorithm_id=page&limit=1&cursor={}",
            text(&page["next_cursor"])
        ))
        .await;
    assert_eq!(next["items"][0]["task_id"], "aaa");
    for (epoch, seq, stale) in [(2, 1, false), (1, 51, true)] {
        let result=app.post("/tasks/status",json!({"version":"1.0","event_type":"task.status.update",
            "event_id":format!("restart-{epoch}"),"algorithm_id":"page","task_id":"aaa","state":"SUCCESS",
            "extensions":{"sequence":seq,"producer_epoch":epoch}}),200).await;
        assert_eq!(result["stale"], stale);
    }
    let filtered = app
        .get("/tasks/status?algorithm_id=page&state=RUNNING")
        .await;
    assert_eq!(list(&filtered["items"]).len(), 1);
    assert_eq!(filtered["items"][0]["task_id"], "zzz");
    // 离线分片：一个批次展开为多个子任务，父批次只做聚合。
    let group = app
        .submit(
            "/tasks",
            &json!({"protocol_version":1,"app_task_id":"batch-2026-0001",
                "executor":{"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect"},
                "algorithm_id":"algo_vision_video_analyze",
                "parameters":{},"inputs":[],
                "shards":[
                    {"business_task_id":"batch-2026-0001#0","parameters":{"clip":"a.mp4"}},
                    {"business_task_id":"batch-2026-0001#1","depends_on":["batch-2026-0001#0"],"parameters":{"clip":"b.mp4"}}
                ]}),
            202,
            "batch-2026-0001",
        )
        .await;
    assert_eq!(group["shard_count"], json!(2));
    assert_eq!(list(&group["shards"]).len(), 2);
    let group_view = app
        .get(&format!("/tasks/status/{}", text(&group["group_id"])))
        .await;
    assert_eq!(group_view["shard_count"], json!(2));
    assert_eq!(list(&group_view["shards"]).len(), 2);
    assert_eq!(group_view["state"], "PENDING");
    app.post(
        &format!("/tasks/{}/cancel", text(&third["task_id"])),
        json!({}),
        200,
    )
    .await;
    for cmd in lanes {
        worker.post(&format!("/attempts/{}/report",text(&cmd["attempt_id"])),json!({"session_id":SESSION,"fence":cmd["fence"],"status":"succeeded","stopped":true}),200).await;
    }
    let first_stage = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(first_stage.len(), 1);
    let cmd = &first_stage[0];
    assert_eq!(cmd["parameters"]["clip"], "a.mp4");
    worker.post(&format!("/attempts/{}/report",text(&cmd["attempt_id"])),json!({"session_id":SESSION,"fence":cmd["fence"],"status":"failed","stopped":true,"result":{"retryable":true,"checkpoint":{"frame":77}}}),200).await;
    let mut resumed = vec![];
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        resumed = claim(worker, NODE, SESSION, 2).await;
        if !resumed.is_empty() {
            break;
        }
    }
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0]["parameters"]["resume_checkpoint"]["frame"], 77);
    for clip in ["a.mp4", "b.mp4"] {
        let cmds = claim(worker, NODE, SESSION, 2).await;
        assert_eq!(cmds.len(), 1);
        let cmd = &cmds[0];
        assert_eq!(cmd["parameters"]["clip"], clip);
        worker.post(&format!("/attempts/{}/report",text(&cmd["attempt_id"])),json!({"session_id":SESSION,"fence":cmd["fence"],"status":"succeeded","stopped":true}),200).await;
    }
    let done = app
        .get(&format!("/tasks/status/{}", text(&group["group_id"])))
        .await;
    assert_eq!(done["state"], "SUCCESS");
    assert_eq!(done["progress"], 100.0);
}

/// 主副节点并发：任务铺开到两个节点、同时持有不同 attempt、通道与容量不超限，
/// 失联与停滞能定位到具体任务，取消一路不影响健康任务。
#[tokio::test]
#[ignore = "requires Docker with the application runtime and an isolated PostgreSQL image"]
async fn primary_secondary_concurrency_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("cv-concurrency");
    let (database, password) = lab.postgres().await;
    wait_database(&database, &password).await;
    let [admin_key, app_key, worker_key, second_key] = std::array::from_fn(|_| fixture_secret());
    let config_path = lab.private_file(
        "config/controller.json",
        json!({
            "principals":[
                {"token":admin_key,"role":"admin","app_id":"admin"},
                {"token":app_key,"role":"submitter","app_id":"vision-app"},
                {"token":worker_key,"role":"worker","app_id":"agent","node_id":NODE},
                {"token":second_key,"role":"worker","app_id":"agent","node_id":SECOND}
            ],
            "nodes":[
                {"id":NODE,"capacities":{"cpu_millicores":4000,"memory_mib":8192},"execution_lanes":2},
                {"id":SECOND,"capacities":{"cpu_millicores":4000,"memory_mib":4096},"execution_lanes":1}
            ],
            "executors":[
                {"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect","node_id":NODE,
                 "candidate_nodes":[SECOND],"app_id":"vision-app","perception_level":"L2",
                 "heartbeat_interval_seconds":1,"retry_mode":"idempotent","max_attempts":3,
                 "resources":{"cpu_millicores":1000,"memory_mib":2048}},
                {"id":SLOW_EXECUTOR,"contract_version":"1","task_type":"vision.detect","node_id":NODE,
                 "app_id":"vision-app","perception_level":"L1",
                 "heartbeat_interval_seconds":30,
                 "resources":{"cpu_millicores":500,"memory_mib":512}}
            ]
        })
        .to_string(),
    );
    let env_path = lab.private_file(
        "controller.env",
        format!(
            "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\n\
             SCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\n\
             V_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\n\
             V_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\n"
        ),
    );
    // /data 必须先由测试创建：Docker 自动创建的挂载点属主是 root，
    // 非 root 身份运行的控制器写不进状态文件，起不来也拿不到 /health。
    std::fs::create_dir_all(lab.root.join("gateway")).unwrap();
    let controller = lab.start(
        "controller",
        &[
            "--network-alias",
            "controller",
            "--user",
            &user,
            "--env-file",
            env_path.to_str().unwrap(),
            "-v",
            &mount(config_path.parent().unwrap(), "/config:ro"),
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
            "0.0.0.0:38121",
        ],
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let origin = format!("http://{}:38121", lab.ip(&controller));
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    let base = format!("{origin}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_key,
    };
    let app = Api {
        auth: &app_key,
        ..admin
    };
    let worker = Api {
        auth: &worker_key,
        ..admin
    };
    let second = Api {
        auth: &second_key,
        ..admin
    };

    heartbeat(worker, NODE, SESSION, EXECUTOR).await;
    heartbeat(second, SECOND, SECOND_SESSION, EXECUTOR).await;

    let stream = json!({"protocol_version":1,"app_task_id":"stream-a","continuous":true,
        "executor":{"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect"},
        "parameters":{},"input_nodes":[NODE,SECOND]});
    let mut invalid = stream.clone();
    invalid["input_nodes"] = json!(["outside"]);
    app.check(
        Method::POST,
        "/tasks",
        Some(invalid),
        422,
        Some("unreachable"),
    )
    .await;
    let submitted = app.submit("/tasks", &stream, 202, "stream-restart").await;
    let first = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["task_id"], submitted["task_id"]);
    let path = format!("/attempts/{}/report", text(&first[0]["attempt_id"]));
    let mut stopped = json!({"session_id":SESSION,"fence":first[0]["fence"],"status":"succeeded","stopped":false});
    worker
        .check(Method::POST, &path, Some(stopped.clone()), 409, None)
        .await;
    assert!(claim(second, SECOND, SECOND_SESSION, 1).await.is_empty());
    stopped["stopped"] = json!(true);
    worker.post(&path, stopped, 200).await;
    let mut restarted = vec![];
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        restarted = claim(second, SECOND, SECOND_SESSION, 1).await;
        if !restarted.is_empty() {
            break;
        }
    }
    assert_eq!(restarted.len(), 1);
    assert_eq!(restarted[0]["task_id"], submitted["task_id"]);
    assert_ne!(restarted[0]["attempt_id"], first[0]["attempt_id"]);
    app.post(
        &format!("/tasks/{}/cancel", text(&submitted["task_id"])),
        json!({}),
        200,
    )
    .await;
    second.post(&format!("/attempts/{}/report",text(&restarted[0]["attempt_id"])),
        json!({"session_id":SECOND_SESSION,"fence":restarted[0]["fence"],"status":"cancelled","stopped":true}),200).await;
    heartbeat(worker, NODE, SESSION, EXECUTOR).await;
    heartbeat(second, SECOND, SECOND_SESSION, EXECUTOR).await;
    // 四路任务提交后应铺开到主节点与副节点，而不是全部堆在一个节点。
    let business_ids: Vec<String> = (0..4).map(|index| format!("cam-{index:03}")).collect();
    let mut submissions: Vec<Value> = Vec::new();
    for business in &business_ids {
        let submitted = submit_task(app, business, "algo_stream_video_analyze").await;
        assert_eq!(submitted["status"], "queued");
        submissions.push(submitted);
    }
    let on_node = submissions
        .iter()
        .filter(|item| item["node_id"] == json!(NODE))
        .count();
    let on_second = submissions
        .iter()
        .filter(|item| item["node_id"] == json!(SECOND))
        .count();
    assert_eq!(on_node, 2, "tasks must be spread over the primary node");
    assert_eq!(on_second, 2, "tasks must reach the secondary node");

    // 两个节点同时领取：各持不同任务，通道数决定同时在途的命令条数。
    let primary = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(primary.len(), 2, "a two lane node hands out two commands");
    let secondary = claim(second, SECOND, SECOND_SESSION, 1).await;
    assert_eq!(secondary.len(), 1, "a one lane node hands out one command");
    let primary_ids = task_ids(&primary);
    let secondary_ids = task_ids(&secondary);
    for id in &secondary_ids {
        assert!(
            !primary_ids.contains(id),
            "the primary and secondary node must not run the same task"
        );
    }
    // 副节点通道用尽后只回在途命令，不再领取新任务。
    let again = claim(second, SECOND, SECOND_SESSION, 1).await;
    assert_eq!(task_ids(&again), secondary_ids);
    let busy = claim(worker, NODE, SESSION, 2).await;
    assert_eq!(task_ids(&busy), primary_ids);
    // 未领取的任务仍在排队，没有被提前预约。
    let tasks = app.get("/tasks").await;
    let queued = list(&tasks["items"])
        .iter()
        .filter(|item| item["status"] == "queued")
        .count();
    assert_eq!(
        queued, 1,
        "one task must stay queued behind the busy secondary node"
    );

    // 健康定位：失联与停滞要落到具体任务，健康任务不受影响。
    let business_of = |task_id: &str| -> String {
        submissions
            .iter()
            .find(|item| text(&item["task_id"]) == task_id)
            .map(|item| text(&item["app_task_id"]).to_string())
            .expect("a submitted task")
    };
    let lost_task = primary_ids[0].clone();
    let healthy_task = primary_ids[1].clone();
    let stalled_task = secondary_ids[0].clone();
    let lost = business_of(&lost_task);
    let healthy = business_of(&healthy_task);
    let stalled = business_of(&stalled_task);

    let first_input = now_ms();
    let first = report(app, &lost, 100, first_input, first_input, 1).await;
    assert_eq!(first["health"], json!("HEALTHY"));
    let first = report(app, &stalled, 100, first_input, first_input, 1).await;
    assert_eq!(first["health"], json!("HEALTHY"));
    let first = report(app, &healthy, 100, first_input, first_input, 1).await;
    assert_eq!(first["health"], json!("HEALTHY"));

    // 超过三个约定周期没有新输入帧：定位为 INPUT_LOST。
    tokio::time::sleep(Duration::from_millis(3_600)).await;
    heartbeat(worker, NODE, SESSION, EXECUTOR).await;
    heartbeat(second, SECOND, SECOND_SESSION, EXECUTOR).await;
    let stale_input = report(app, &lost, 100, first_input, first_input, 2).await;
    assert_eq!(stale_input["health"], json!("INPUT_LOST"));
    // 输入仍在推进但没有新的处理完成帧：定位为 STALLED。
    let stalled_report = report(app, &stalled, 100, now_ms(), first_input, 2).await;
    assert_eq!(stalled_report["health"], json!("STALLED"));
    // 持续推进的任务保持健康。
    let healthy_report = report(app, &healthy, 200, now_ms(), now_ms(), 2).await;
    assert_eq!(healthy_report["health"], json!("HEALTHY"));

    let lost_view = app.get(&format!("/tasks/status/{lost}")).await;
    assert_eq!(lost_view["health"]["state"], json!("INPUT_LOST"));
    let stalled_view = app.get(&format!("/tasks/status/{stalled}")).await;
    assert_eq!(stalled_view["health"]["state"], json!("STALLED"));
    let healthy_view = app.get(&format!("/tasks/status/{healthy}")).await;
    assert_eq!(healthy_view["health"]["state"], json!("HEALTHY"));

    // 取消失联的一路，健康任务不中断。
    let cancelled = app
        .post(&format!("/tasks/{lost_task}/cancel"), json!({}), 200)
        .await;
    assert_eq!(cancelled["status"], json!("cancelling"));
    let healthy_after = app.get(&format!("/tasks/status/{healthy}")).await;
    assert_eq!(healthy_after["health"]["state"], json!("HEALTHY"));
    assert_eq!(healthy_after["scheduler"]["status"], json!("assigned"));
    let after_cancel = claim(worker, NODE, SESSION, 2).await;
    assert!(
        task_ids(&after_cancel).contains(&healthy_task),
        "the healthy task must keep running after another task was cancelled"
    );

    // 乱序事件照常入库，但不能回写当前快照与健康判定。
    let ordered = json!({
        "version":"1.0","event_type":"task.status.update",
        "event_id":format!("{healthy}-event-10"),
        "algorithm_id":"algo_stream_video_analyze",
        "task_id":healthy,"state":"RUNNING","progress":80.0,"stage":"detect_and_track",
        "timestamp":now_ms(),
        "extensions":{"camera_id":healthy,"processed_frames":900,
            "last_input_frame_ts_ms":now_ms(),"last_inference_ts_ms":now_ms(),"sequence":10}
    });
    let accepted = app.post("/tasks/status", ordered, 200).await;
    assert_eq!(accepted["stale"], json!(false));
    let late = json!({
        "version":"1.0","event_type":"task.status.update",
        "event_id":format!("{healthy}-event-8"),
        "algorithm_id":"algo_stream_video_analyze",
        "task_id":healthy,"state":"RUNNING","progress":5.0,"stage":"detect_and_track",
        "timestamp":now_ms(),
        "extensions":{"camera_id":healthy,"processed_frames":100,
            "last_input_frame_ts_ms":first_input,"last_inference_ts_ms":first_input,"sequence":8}
    });
    let late_result = app.post("/tasks/status", late, 200).await;
    assert_eq!(
        late_result["stale"],
        json!(true),
        "a late event must be marked stale"
    );
    let view = app.get(&format!("/tasks/status/{healthy}")).await;
    assert_eq!(
        view["progress"],
        json!(80.0),
        "a late event must not roll back the current progress"
    );
    assert_eq!(
        view["health"]["state"],
        json!("HEALTHY"),
        "a late event must not roll back the health verdict"
    );
    let listed = app
        .get("/tasks/status?algorithm_id=algo_stream_video_analyze")
        .await;
    let listed_healthy = list(&listed["items"])
        .iter()
        .find(|item| item["business_task_id"] == json!(&healthy))
        .expect("the task must appear in the incremental list");
    assert_eq!(
        listed_healthy["progress"],
        json!(80.0),
        "the incremental list must show the highest accepted sequence"
    );

    // 心跳周期按任务绑定的执行器取：30 秒周期的算法不会被 1 秒周期的算法拖成失联。
    let slow = app
        .submit(
            "/tasks",
            &json!({"protocol_version":1,"app_task_id":"cam-slow",
                "executor":{"id":SLOW_EXECUTOR,"contract_version":"1","task_type":"vision.detect"},
                "algorithm_id":"algo_stream_video_analyze",
                "parameters":{},"inputs":[]}),
            202,
            "cam-slow",
        )
        .await;
    assert_eq!(slow["status"], "queued");
    let slow_first = report(app, "cam-slow", 100, first_input, first_input, 1).await;
    assert_eq!(slow_first["health"], json!("HEALTHY"));
    tokio::time::sleep(Duration::from_millis(3_600)).await;
    heartbeat(worker, NODE, SESSION, EXECUTOR).await;
    heartbeat(second, SECOND, SECOND_SESSION, EXECUTOR).await;
    let silent = app.get(&format!("/tasks/status/{healthy}")).await;
    assert_eq!(silent["health"]["state"], "WORKER_LOST");
    let slow_again = report(app, "cam-slow", 100, first_input, first_input, 2).await;
    assert_eq!(
        slow_again["health"],
        json!("HEALTHY"),
        "a slow executor must not inherit the fastest executor's threshold"
    );
}

/// 纯资源饱和：节点还有空闲通道，但剩余内存装不下第二条任务，任务必须留在排队。
/// 释放第一条任务的预约后，同一个节点立刻能再领一条——卡住的是内存，不是通道数。
#[tokio::test]
#[ignore = "requires Docker with the application runtime and an isolated PostgreSQL image"]
async fn resource_saturation_acceptance() {
    let runtime = env::var("SCHEDULER_TEST_RUNTIME").expect("set SCHEDULER_TEST_RUNTIME");
    let binary = env::var_os("SCHEDULER_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_v-scheduler")));
    let user = format!("{}:{}", unsafe { libc::geteuid() }, unsafe {
        libc::getegid()
    });
    let mut lab = Lab::create("cv-resource");
    let (database, password) = lab.postgres().await;
    wait_database(&database, &password).await;
    let [admin_key, app_key, worker_key] = std::array::from_fn(|_| fixture_secret());
    // 两条通道，但 3072 MiB 只装得下一条 2048 MiB 的任务。
    let config_path = lab.private_file(
        "config/controller.json",
        json!({
            "principals":[
                {"token":admin_key,"role":"admin","app_id":"admin"},
                {"token":app_key,"role":"submitter","app_id":"vision-app"},
                {"token":worker_key,"role":"worker","app_id":"agent","node_id":TIGHT}
            ],
            "nodes":[
                {"id":TIGHT,"capacities":{"cpu_millicores":4000,"memory_mib":3072},"execution_lanes":2}
            ],
            "executors":[
                {"id":EXECUTOR,"contract_version":"1","task_type":"vision.detect","node_id":TIGHT,
                 "app_id":"vision-app","perception_level":"L2","heartbeat_interval_seconds":10,
                 "resources":{"cpu_millicores":1000,"memory_mib":2048}}
            ]
        })
        .to_string(),
    );
    let env_path = lab.private_file(
        "controller.env",
        format!(
            "SCHEDULER_DATABASE_URL=postgres://postgres:{password}@pg:5432/test\n\
             SCHEDULER_EMBEDDED_AGENT=false\nSCHEDULER_EMBEDDED_MODEL_HUB=false\n\
             V_ROUTER_ADDR=0.0.0.0:8080\nV_ROUTER_STATE_PATH=/data/state.json\n\
             V_ROUTER_USAGE_PATH=/data/usage.jsonl\nSCHEDULER_GATEWAY_DATA=/data\n"
        ),
    );
    std::fs::create_dir_all(lab.root.join("gateway")).unwrap();
    let controller = lab.start(
        "controller",
        &[
            "--network-alias",
            "controller",
            "--user",
            &user,
            "--env-file",
            env_path.to_str().unwrap(),
            "-v",
            &mount(config_path.parent().unwrap(), "/config:ro"),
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
            "0.0.0.0:38122",
        ],
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let origin = format!("http://{}:38122", lab.ip(&controller));
    wait_status(&client, &format!("{origin}/health"), None, 200).await;
    let base = format!("{origin}/api/v1");
    let admin = Api {
        client: &client,
        base: &base,
        auth: &admin_key,
    };
    let app = Api {
        auth: &app_key,
        ..admin
    };
    let worker = Api {
        auth: &worker_key,
        ..admin
    };

    heartbeat(worker, TIGHT, SESSION, EXECUTOR).await;

    // 两条任务落在同一个节点上。
    let first = submit_task(app, "clip-000", "algo_vision_video_analyze").await;
    assert_eq!(first["status"], "queued");
    let second = submit_task(app, "clip-001", "algo_vision_video_analyze").await;
    assert_eq!(second["status"], "queued");
    assert_eq!(first["node_id"], json!(TIGHT));
    assert_eq!(second["node_id"], json!(TIGHT));

    // 通道还有余量，但内存装不下第二条：只发一条命令，不能超配。
    let commands = claim(worker, TIGHT, SESSION, 2).await;
    assert_eq!(
        commands.len(),
        1,
        "a node without enough memory must not hand out a second command"
    );
    let first_task = text(&commands[0]["task_id"]).to_string();
    let attempt = text(&commands[0]["attempt_id"]).to_string();
    let fence = commands[0]["fence"].as_i64().unwrap();

    // 资源视图证明卡住的是内存：容量 3072、已预约 2048、只剩 1024。
    let resources = worker.get(&format!("/workers/{TIGHT}/resources")).await;
    assert_eq!(resources["capacities"]["memory_mib"], json!(3072));
    assert_eq!(resources["reserved"]["memory_mib"], json!(2048));
    assert_eq!(resources["remaining_budget"]["memory_mib"], json!(1024));

    // 第二条任务留在排队，没有被提前预约。
    let tasks = app.get("/tasks").await;
    let waiting = list(&tasks["items"])
        .iter()
        .find(|item| item["app_task_id"] == json!("clip-001"))
        .expect("the second task must still be listed");
    assert_eq!(waiting["status"], "queued");
    assert!(
        !list(&waiting["wait_reasons"]).is_empty(),
        "a task waiting for capacity must report a wait reason"
    );

    // 释放第一条任务的预约后，同一个节点立刻能再领一条。
    worker
        .post(
            &format!("/attempts/{attempt}/report"),
            json!({"fence":fence,"session_id":SESSION,"status":"succeeded","stopped":true}),
            200,
        )
        .await;
    let mut picked: Option<String> = None;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let again = claim(worker, TIGHT, SESSION, 2).await;
        let ids = task_ids(&again);
        if ids.len() == 1 && ids[0] != first_task {
            picked = Some(ids[0].clone());
            break;
        }
    }
    assert!(
        picked.is_some(),
        "the queued task must become claimable once the reservation is released"
    );
    let picked = picked.expect("the second task must be claimed");
    let tasks = app.get("/tasks").await;
    let claimed = list(&tasks["items"])
        .iter()
        .find(|item| item["task_id"] == json!(picked))
        .expect("the second task must be listed");
    assert_eq!(claimed["app_task_id"], json!("clip-001"));
    assert_eq!(claimed["status"], "assigned");
}
