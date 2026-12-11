use super::*;

const ACTIVE: &str = "state='active'";
const UNRELEASED: &str = "state<>'released'";

pub async fn initial(s: &Scenario) -> String {
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    let first =
        s.api(Method::GET, RESIDENCY, None).await.expect(200).value["resident"]["permit_id"]
            .as_str()
            .unwrap()
            .to_owned();
    assert_eq!(s.permit_count(ACTIVE).await, 1);
    let stream = s
        .chat(QA, true, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    assert!(stream.content.contains("[DONE]"));
    let policy = s.api(Method::GET, RESIDENCY, None).await.expect(200).value;
    assert_eq!(policy["resident"]["permit_id"], first);
    let reused = sqlx::query_scalar::<_, Option<String>>(
        "SELECT metadata->>'resident_reuses' FROM vrs_permits WHERE state='active'",
    )
    .fetch_one(&s.db)
    .await
    .unwrap();
    assert_eq!(reused.as_deref(), Some("1"));
    first
}

pub async fn memory_floor(s: &Scenario, first: &str) {
    s.set_available(2560).await;
    let before = s.stats().await;
    for call in 0..27 {
        s.chat(QA, call % 2 == 0, "hello", Inference::Immediate, None)
            .await
            .expect(200);
        let retained = s.api(Method::GET, RESIDENCY, None).await.expect(200).value;
        assert_eq!(retained["resident"]["permit_id"], first);
    }
    let after = s.stats().await;
    assert_eq!(
        after["calls"].as_u64().unwrap(),
        before["calls"].as_u64().unwrap() + 27
    );
    for field in ["loads", "unloads"] {
        assert_eq!(before[field], after[field]);
    }
    assert_eq!(after["loaded"], json!([QA]));
    s.set_available(2047).await;
    s.chat(
        QA,
        false,
        "hello",
        Inference::NoWait {
            id: "below-memory-floor",
        },
        None,
    )
    .await
    .expect(429);
    assert_eq!(s.stats().await["calls"], after["calls"]);
    s.set_available(12_288).await;
}

async fn assert_exclusive(s: &Scenario, other: &str) {
    let previous = s.stats().await;
    let idle = async {
        until("native inference is executing", || async {
            s.stats().await["active"] == 1
        })
        .await;
        s.chat(other, false, "hello", Inference::Immediate, None)
            .await
            .expect(200)
    };
    let (held, _) = tokio::join!(s.chat(QA, false, "hold", Inference::Immediate, None), idle);
    held.expect(200);
    let observed = s.stats().await;
    assert_eq!(observed["peak"], 1);
    for field in ["loads", "unloads"] {
        assert_eq!(previous[field], observed[field]);
    }
    assert_eq!(s.permit_count(ACTIVE).await, 2);
}

pub async fn multiple(s: &Scenario, first: &str) {
    let before = s.stats().await;
    s.chat(OTHER, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    s.chat(QA, false, "hello", Inference::Immediate, None)
        .await
        .expect(200);
    let after = s.stats().await;
    assert_eq!(after["loaded"], json!([QA, OTHER]));
    assert_eq!(after["unloads"], before["unloads"]);
    assert_eq!(s.permit_count("state='active' AND (resources->>'cpu_millicores')::int=0 AND (resources->>'gpu_slots')::int=0").await,2);
    for call in 0..27 {
        s.chat(
            if call % 2 == 0 { QA } else { OTHER },
            call % 3 != 0,
            "hello",
            Inference::Immediate,
            None,
        )
        .await
        .expect(200);
    }
    let reuse = s.stats().await;
    assert_eq!(reuse["loads"], after["loads"]);
    assert_eq!(reuse["unloads"], after["unloads"]);
    assert_exclusive(s, OTHER).await;
    assert_exclusive(s, QA).await;

    for (high_model, low_model) in [(OTHER, QA), (QA, OTHER)] {
        let before = s.stats().await;
        let low = async {
            until("native model hold", || async {
                s.stats().await["active"] == 1
            })
            .await;
            s.chat(
                low_model,
                false,
                "hello",
                Inference::Wait {
                    id: "resident-low",
                    priority: "background",
                },
                None,
            )
            .await
            .expect(200)
        };
        let high = async {
            until("queued background model", || async {
                s.api(Method::GET, QUEUE, None).await.value["items"]
                    .as_array()
                    .is_some_and(|rows| rows.len() == 1)
            })
            .await;
            s.chat(
                high_model,
                false,
                "hello",
                Inference::Wait {
                    id: "resident-high",
                    priority: "high",
                },
                None,
            )
            .await
            .expect(200)
        };
        let (held, _, _) = tokio::join!(
            s.chat(QA, false, "hold", Inference::Immediate, None),
            low,
            high
        );
        held.expect(200);
        let observed = s.stats().await;
        let history = observed["history"].as_array().unwrap();
        assert_eq!(history[history.len() - 2]["model"], high_model);
        assert_eq!(history[history.len() - 1]["model"], low_model);
        assert_eq!(observed["unloads"], before["unloads"]);
    }
    for priority in ["high", "background"] {
        s.chat(
            QA,
            false,
            "hello",
            Inference::Wait {
                id: priority,
                priority,
            },
            None,
        )
        .await
        .expect(200);
        let stored = sqlx::query_scalar::<_, Option<String>>(
            "SELECT metadata->'scheduling'->>'priority' FROM vrs_permits WHERE id=$1",
        )
        .bind(first)
        .fetch_one(&s.db)
        .await
        .unwrap();
        assert_eq!(stored.as_deref(), Some(priority));
    }
    s.request(
        &s.origin,
        &s.batch,
        Method::POST,
        &format!("/api/v1/permits/{first}/park-resident"),
        Some(
            json!({"executor_id":"invalid","upstream_url":"http://fixture","model_id":QA,
            "execution_token":fixture_secret(),"next_execution_token":fixture_secret()}),
        ),
        None,
    )
    .await
    .expect(403);

    let before = s.stats().await;
    s.set_available(2047).await;
    s.chat(
        QA,
        false,
        "hello",
        Inference::NoWait {
            id: "resident-below-floor",
        },
        None,
    )
    .await
    .expect(429);
    assert_eq!(s.stats().await["calls"], before["calls"]);
    s.set_available(12_288).await;
    s.residency(0).await;
    until("resident permits released", || async {
        s.permit_count(UNRELEASED).await == 0
    })
    .await;
    park_proof(s).await;
}

async fn park_proof(s: &Scenario) {
    let key = format!("v-scheduler/ollama-qa/{QA}");
    let binding = s.binding(&key);
    let token = binding["token"].as_str().unwrap();
    let request = json!({"executor_id":binding["models"][key]["executor_id"],
        "upstream_url":"http://v-scheduler-ollama-qa:11535/v1","model_id":QA,"execution_token":fixture_secret()});
    let permit = s
        .request(
            &s.origin,
            token,
            Method::POST,
            "/api/v1/permits",
            Some(request.clone()),
            Some("park-proof"),
        )
        .await
        .expect(200)
        .value;
    let id = permit["data"]["permit_id"].as_str().unwrap();
    let based = format!("/api/v1/permits/{id}");
    let mut park = request.clone();
    let proof = fixture_secret();
    park["next_execution_token"] = json!(proof);
    let resources = || async {
        sqlx::query_scalar::<_, Value>("SELECT resources FROM vrs_permits WHERE id=$1")
            .bind(id)
            .fetch_one(&s.db)
            .await
            .unwrap()
    };
    let occupied = resources().await;
    let assert_blocked = async {
        until(
            "native proof regression holds an executing model",
            || async { s.stats().await["active"] == 1 },
        )
        .await;
        s.request(
            &s.origin,
            token,
            Method::POST,
            &format!("{based}/park-resident"),
            Some(park.clone()),
            None,
        )
        .await
        .expect(409);
        assert_eq!(resources().await, occupied);
    };
    let actual = send(
        s.client
            .post(format!("{}/v1/chat/completions", s.peer))
            .header("X-VScheduler-Permit-ID", id)
            .json(
                &json!({"model":QA,"messages":[{"role":"user","content":"hold"}],"keep_alive":-1}),
            ),
    );
    let (complete, ()) = tokio::join!(actual, assert_blocked);
    complete.expect(200);
    s.request(
        &s.origin,
        token,
        Method::POST,
        &format!("{based}/park-resident"),
        Some(park),
        None,
    )
    .await
    .expect(200);
    let mut verify = request;
    verify["execution_token"] = json!(proof);
    verify["claim"] = json!(true);
    verify["execution_id"] = json!("parked-proof");
    let refused = s
        .request(
            &s.origin,
            token,
            Method::POST,
            &format!("{based}/verify"),
            Some(verify),
            None,
        )
        .await
        .expect(409);
    assert_eq!(refused.value["code"], "PERMIT_RESIDENT_IDLE");
    let stopped = s
        .request(
            &s.peer,
            "",
            Method::POST,
            "/api/scheduler/confirm-stopped",
            Some(json!({"model":QA,"nonce":"proof-regression"})),
            None,
        )
        .await
        .expect(200);
    assert_eq!(stopped.value["stopped"], true);
    s.request(
        &s.origin,
        token,
        Method::POST,
        &format!("{based}/release"),
        Some(json!({"stopped":true,"evidence":"native_proof_regression_stopped"})),
        None,
    )
    .await
    .expect(200);
}
