use super::*;

const PERMITS: &str = "/api/v1/permits";
const WAIT: &str = "/api/v1/permits/wait";

fn native_body(priority: &str, force: bool) -> Value {
    json!({"executor_id":"batch.infer","upstream_url":"http://v-voice-backend:7070/v1",
        "model_id":"shared-native-fixture","execution_token":fixture_secret(),
        "scheduling":{"priority":priority,"force_admission":force}})
}

async fn reserve(s: &Scenario, label: &str) -> String {
    let reply = s
        .request(
            &s.origin,
            &s.batch,
            Method::POST,
            PERMITS,
            Some(native_body("interactive", false)),
            Some(label),
        )
        .await
        .expect(200);
    reply.value["data"]["permit_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn release(s: &Scenario, permit: &str) {
    s.request(
        &s.origin,
        &s.batch,
        Method::POST,
        &format!("{PERMITS}/{permit}/release"),
        Some(json!({"stopped":true,"evidence":"inference_request_not_started"})),
        None,
    )
    .await
    .expect(200);
}

async fn waiter_count(s: &Scenario) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM vrs_inference_waiters")
        .fetch_one(&s.db)
        .await
        .unwrap()
}

async fn wait_native(
    s: &Scenario,
    label: &str,
    priority: &str,
    force: bool,
    auth: bool,
    seconds: u64,
) -> Reply {
    let mut request = s
        .client
        .post(format!("{}{WAIT}", s.origin))
        .bearer_auth(&s.batch)
        .header("Idempotency-Key", label)
        .json(&json!({"request":native_body(priority,force),"wait_seconds":seconds}));
    if auth {
        request = request.header(
            "X-VScheduler-Admin-Authorization",
            format!("Bearer {}", s.admin),
        );
    }
    send(request).await
}

pub async fn native_queue(s: &Scenario) {
    s.residency(0).await;
    until("initial resident stopped", || async {
        s.permit_count("state<>'released'").await == 0
    })
    .await;
    let held = reserve(s, "native-held").await;
    let order = Mutex::new(Vec::new());
    let launch = async |label: &'static str, priority: &'static str, force: bool, position: i64| {
        until("previous native waiter entered queue", || async {
            waiter_count(s).await == position - 1
        })
        .await;
        let reply = wait_native(s, label, priority, force, force, 5)
            .await
            .expect(200);
        order.lock().unwrap().push(label);
        release(s, reply.value["data"]["permit_id"].as_str().unwrap()).await;
    };
    let allow = async {
        until("all native waiters entered queue", || async {
            waiter_count(s).await == 3
        })
        .await;
        assert_eq!(s.permit_count("state='active'").await, 1);
        release(s, &held).await;
    };
    tokio::join!(
        launch("native-low", "background", false, 1),
        launch("native-high", "high", false, 2),
        launch("native-forced", "background", true, 3),
        allow
    );
    assert_eq!(
        *order.lock().unwrap(),
        ["native-forced", "native-high", "native-low"]
    );
    until("native wait hints cleaned", || async {
        waiter_count(s).await == 0
    })
    .await;
    assert_eq!(s.permit_count("state<>'released'").await, 0);

    wait_native(s, "native-force-denied", "high", true, false, 1)
        .await
        .expect(403);
    let held = reserve(s, "native-timeout-held").await;
    let timed = wait_native(s, "native-timeout", "interactive", false, false, 1)
        .await
        .expect(429);
    assert_eq!(timed.value["code"], "QUEUE_TIMEOUT");
    until("timed-out waiter cleaned", || async {
        waiter_count(s).await == 0
    })
    .await;
    release(s, &held).await;
    wait_native(s, "native-invalid-wait", "interactive", false, false, 301)
        .await
        .expect(422);
}

async fn queue(s: &Scenario) -> Value {
    s.api(Method::GET, QUEUE, None).await.expect(200).value["items"].clone()
}

async fn wait_queue(s: &Scenario, expected: usize) {
    until("inference queue count", || async {
        queue(s)
            .await
            .as_array()
            .is_some_and(|rows| rows.len() == expected)
    })
    .await;
}

async fn wait_active(s: &Scenario) {
    until("inference active", || async {
        s.stats().await["active"] == 1
    })
    .await;
}

async fn cancel(s: &Scenario, id: &str, token: &str, status: u16) {
    s.request(
        &s.gateway,
        token,
        Method::DELETE,
        &format!("{QUEUE}/{id}"),
        None,
        None,
    )
    .await
    .expect(status);
}

pub async fn gateway_queue(s: &Scenario, first: &str) {
    let after = async {
        wait_active(s).await;
        let calls = s.stats().await["calls"].clone();
        s.chat(
            OTHER,
            false,
            "hello",
            Inference::NoWait { id: "no-wait" },
            None,
        )
        .await
        .expect(429);
        assert_eq!(s.stats().await["calls"], calls);
        s.chat(OTHER, false, "hello", Inference::Immediate, None)
            .await
            .expect(200);
    };
    tokio::join!(
        async {
            s.chat(QA, false, "hold", Inference::Immediate, None)
                .await
                .expect(200);
        },
        after
    );
    assert_eq!(s.stats().await["peak"], 1);
    s.chat(OTHER, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    let resident = s.api(Method::GET, RESIDENCY, None).await.expect(200).value;
    assert_ne!(resident["resident"]["permit_id"], first);
    assert!(s.stats().await["unloads"].as_u64().unwrap() >= 1);
    s.residency(1).await;
    until("idle reservations released", || async {
        s.permit_count("state<>'released'").await == 0
    })
    .await;
    assert_eq!(s.stats().await["loaded"], json!([]));
    s.residency(0).await;

    let hold = async {
        s.chat(QA, false, "hold", Inference::Immediate, None)
            .await
            .expect(200);
    };
    let background = async {
        wait_active(s).await;
        s.chat(
            QA,
            false,
            "hello",
            Inference::Wait {
                id: "background",
                priority: "background",
            },
            Some("alice"),
        )
        .await
        .expect(200);
    };
    let interactive = async {
        wait_queue(s, 1).await;
        s.chat(
            QA,
            false,
            "hello",
            Inference::Wait {
                id: "interactive",
                priority: "interactive",
            },
            Some("alice"),
        )
        .await
        .expect(200);
    };
    let cancelled = async {
        wait_queue(s, 2).await;
        let reply = s
            .chat(
                QA,
                false,
                "hello",
                Inference::Wait {
                    id: "cancelled",
                    priority: "background",
                },
                Some("alice"),
            )
            .await;
        assert_eq!(reply.value["code"], "QUEUE_CANCELLED");
    };
    let verify = async {
        wait_queue(s, 3).await;
        assert_eq!(queue(s).await[0]["request_id"], "interactive");
        let other = s
            .request(&s.gateway, "bob", Method::GET, QUEUE, None, None)
            .await
            .expect(200)
            .value;
        assert_eq!(other["items"], json!([]));
        cancel(s, "cancelled", "bob", 404).await;
        cancel(s, "cancelled", "alice", 200).await;
    };
    tokio::join!(hold, background, interactive, cancelled, verify);

    let hold = async {
        s.chat(QA, false, "hold", Inference::Immediate, None)
            .await
            .expect(200);
    };
    let waits = futures_util::future::join_all((0..8).map(|index| async move {
        if index == 0 {
            wait_active(s).await;
        } else {
            wait_queue(s, index).await;
        }
        let id = format!("batch-slot-{index}");
        let reply = s
            .chat(
                QA,
                false,
                "hello",
                Inference::Wait {
                    id: &id,
                    priority: "background",
                },
                Some("bob"),
            )
            .await;
        assert_eq!(reply.value["code"], "QUEUE_CANCELLED");
    }));
    let urgent = async {
        wait_queue(s, 8).await;
        s.chat(
            QA,
            false,
            "hello",
            Inference::Wait {
                id: "interactive-slot",
                priority: "interactive",
            },
            Some("alice"),
        )
        .await
        .expect(200);
    };
    let verify = async {
        wait_queue(s, 9).await;
        assert_eq!(queue(s).await[0]["request_id"], "interactive-slot");
        for index in 0..8 {
            cancel(s, &format!("batch-slot-{index}"), "bob", 200).await;
        }
    };
    tokio::join!(hold, waits, urgent, verify);
    assert_eq!(s.stats().await["peak"], 1);
    until("queue released permits", || async {
        s.permit_count("state<>'released'").await == 0
    })
    .await;
    assert_eq!(queue(s).await, json!([]));
}

async fn next_worker_command(s: &Scenario) -> Value {
    s.request(
        &s.origin,
        &s.worker,
        Method::POST,
        "/api/v1/workers/local/commands/claim",
        Some(json!({"session_id":"feature-test"})),
        None,
    )
    .await
    .expect(200)
    .value["data"]["commands"]
        .clone()
}

async fn complete_worker_command(s: &Scenario, command: &Value) {
    let attempt = command["attempt_id"].as_str().unwrap();
    s.request(&s.origin,&s.worker,Method::POST,&format!("/api/v1/attempts/{attempt}/report"),
        Some(json!({"session_id":"feature-test","fence":command["fence"],"status":"succeeded","stopped":true,"result":{}})),None).await.expect(200);
}

pub async fn synthetic_worker(s: &Scenario) {
    let task_body = json!({"protocol_version":1,"app_task_id":"batch-fixture",
        "executor":{"id":"batch.fixture","contract_version":"1","task_type":"batch.test"},
        "parameters":{},"inputs":[]});
    let task = s
        .request(
            &s.origin,
            &s.batch,
            Method::POST,
            "/api/v1/tasks",
            Some(task_body.clone()),
            Some("batch-fixture"),
        )
        .await
        .expect(202)
        .value;
    let task_id = task["data"]["task_id"].as_str().unwrap();
    let key = format!("v-scheduler/ollama-qa/{QA}");
    let binding = s.binding(&key);
    let token = binding["token"].as_str().unwrap();
    let mut hint = json!({"id":"native-poll-priority","executor_id":binding["models"][key]["executor_id"],"priority":1});
    s.request(
        &s.origin,
        token,
        Method::POST,
        "/api/v1/inference-waiters",
        Some(hint.clone()),
        None,
    )
    .await
    .expect(200);
    assert_eq!(next_worker_command(s).await, json!([]));
    hint["remove"] = json!(true);
    s.request(
        &s.origin,
        token,
        Method::POST,
        "/api/v1/inference-waiters",
        Some(hint),
        None,
    )
    .await
    .expect(200);
    s.chat(
        QA,
        false,
        "hello",
        Inference::Wait {
            id: "ahead-of-fresh-batch",
            priority: "interactive",
        },
        None,
    )
    .await
    .expect(200);
    sqlx::query("UPDATE vrs_tasks SET created_at=now()-interval '61 seconds' WHERE id=$1")
        .bind(task_id)
        .execute(&s.db)
        .await
        .unwrap();
    let aged = async {
        wait_queue(s, 1).await;
        let commands = next_worker_command(s).await;
        assert_eq!(commands[0]["task_id"], task_id);
        complete_worker_command(s, &commands[0]).await;
    };
    let (inferred, ()) = tokio::join!(
        s.chat(
            QA,
            false,
            "hello",
            Inference::Wait {
                id: "behind-aged-batch",
                priority: "interactive"
            },
            None
        ),
        aged
    );
    inferred.expect(200);
    s.residency(30).await;
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    assert!(s.api(Method::GET, RESIDENCY, None).await.value["resident"].is_object());
    let unloads = s.stats().await["unloads"].clone();
    let direct = s
        .request(
            &s.origin,
            &s.batch,
            Method::POST,
            PERMITS,
            Some(
                json!({"executor_id":"batch.infer","upstream_url":"http://fixture:9999/v1",
            "model_id":"direct-fixture","execution_token":fixture_secret()}),
            ),
            Some("direct-after-residency"),
        )
        .await
        .expect(200)
        .value;
    assert_eq!(s.stats().await["unloads"], unloads);
    release(s, direct["data"]["permit_id"].as_str().unwrap()).await;
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    let unloads = s.stats().await["unloads"].clone();
    let mut next = task_body;
    next["app_task_id"] = json!("batch-after-warm");
    let next = s
        .request(
            &s.origin,
            &s.batch,
            Method::POST,
            "/api/v1/tasks",
            Some(next),
            Some("batch-after-warm"),
        )
        .await
        .expect(202)
        .value;
    let commands = tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            let commands = next_worker_command(s).await;
            if commands
                .as_array()
                .is_some_and(|commands| !commands.is_empty())
            {
                break commands;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("worker did not receive task after warm model");
    assert_eq!(commands[0]["task_id"], next["data"]["task_id"]);
    assert_eq!(s.stats().await["unloads"], unloads);
    complete_worker_command(s, &commands[0]).await;
}
