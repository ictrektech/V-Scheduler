//! 对外任务状态接入与运行健康判定。
//!
//! 状态系统只做事实记录：记录应用上报的事实、推导运行健康。
//! 它不改变执行权、不释放预约、不触发取消与重试，调度器仍然是唯一的裁判。

use super::*;
use sqlx::Row;

const EXTERNAL_STATES: [&str; 4] = ["PENDING", "RUNNING", "SUCCESS", "FAILED"];
const PERCEPTION_LEVELS: [&str; 4] = ["L0", "L1", "L2", "L3"];
const DEFAULT_HEARTBEAT_SECONDS: i64 = 30;
const NODE_HEARTBEAT_SECONDS: i64 = 12;
const MAX_TEXT: usize = 512;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusReport {
    version: String,
    event_type: String,
    /// 事件去重键。参考协议中的 seq 与示例中的 event_id 视为同一个键。
    #[serde(alias = "seq")]
    event_id: String,
    algorithm_id: String,
    task_id: String,
    state: String,
    #[serde(default)]
    progress: Option<f64>,
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    extensions: Option<Value>,
    #[serde(default)]
    timestamp: Option<i64>,
}

#[derive(Deserialize)]
pub(super) struct StatusQuery {
    #[serde(default)]
    algorithm_id: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    cursor: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

struct Binding {
    task: Option<String>,
    node: Option<String>,
    attempt: Option<String>,
    fence: Option<i64>,
    algorithm: String,
    executor: Option<String>,
}

fn text_ok(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(|c| c.is_control())
}

/// 解析业务任务与调度任务的归属。只传业务 ID 且命中多条时拒绝猜测。
async fn bind(db: &PgPool, app: &str, business_task_id: &str, algorithm_id: &str) -> Api<Binding> {
    let rows = sqlx::query(
        "SELECT id,node,attempt,fence,algorithm_id,body->'executor'->>'id' AS executor FROM vrs_tasks
         WHERE app=$1 AND (business_task_id=$2 OR body->>'app_task_id'=$2)
         ORDER BY created_at DESC LIMIT 8",
    )
    .bind(app)
    .bind(business_task_id)
    .fetch_all(db)
    .await
    .map_err(unavailable)?;
    let mut matched: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        String,
        Option<String>,
    )> = Vec::new();
    for row in rows {
        let declared: String = row.get("algorithm_id");
        if !declared.is_empty() && !algorithm_id.is_empty() && declared != algorithm_id {
            continue;
        }
        matched.push((
            row.get("id"),
            row.get("node"),
            row.get("attempt"),
            row.get("fence"),
            declared,
            row.get("executor"),
        ));
    }
    if matched.len() > 1 {
        return Err(Error(StatusCode::CONFLICT, "AMBIGUOUS_TASK"));
    }
    Ok(match matched.into_iter().next() {
        Some((task, node, attempt, fence, declared, executor)) => Binding {
            task: Some(task),
            node,
            attempt,
            fence,
            algorithm: if declared.is_empty() {
                algorithm_id.to_string()
            } else {
                declared
            },
            executor,
        },
        None => Binding {
            task: None,
            node: None,
            attempt: None,
            fence: None,
            algorithm: algorithm_id.to_string(),
            executor: None,
        },
    })
}

/// 感知等级由执行器声明；未声明时按最低可兼容等级 L1 处理。
fn perception_for(config: &Config, binding: &Binding) -> String {
    if binding.executor.is_none() {
        return "L1".to_string();
    }
    let executor = binding.executor.as_ref();
    let level = config
        .executors
        .iter()
        .filter(|e| executor.is_none_or(|id| &e.id == id))
        .map(|e| e.perception_level.clone())
        .find(|level| PERCEPTION_LEVELS.contains(&level.as_str()));
    level.unwrap_or_else(|| "L1".to_string())
}

/// 内部快照：任务健康与调度生命周期分开存放，不互相覆盖。
async fn snapshot<'e, E>(
    executor: E,
    app: &str,
    business_task_id: &str,
) -> Api<Option<(String, Value, i64, String, Option<i64>)>>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    // 当前快照取序号最大的事件，而不是最后入库的事件：
    // 迟到的低序号事件不能顶掉更新的状态。
    let row = sqlx::query(
        "SELECT state,progress,stage,message,extensions,sequence,version,perception_level,timestamp_ms
         FROM vrs_current_observations WHERE app=$1 AND business_task_id=$2",
    )
    .bind(app)
    .bind(business_task_id)
    .fetch_optional(executor)
    .await
    .map_err(unavailable)?;
    Ok(row.map(|row| {
        (
            row.get("state"),
            row.get("extensions"),
            row.get("version"),
            row.get("perception_level"),
            row.get("timestamp_ms"),
        )
    }))
}

/// 运行健康判定：生命周期与健康状态分开展示。
/// 判据只用处理完成帧数；没有检测目标不等于推理停止。
fn evaluate_health(
    previous: Option<(String, Value, DateTime<Utc>)>,
    current: &Value,
    node_fresh: bool,
    worker_fresh: bool,
    heartbeat_seconds: i64,
    now: DateTime<Utc>,
) -> (String, String, Value) {
    let heartbeat = heartbeat_seconds.max(1);
    let previous_metrics = previous
        .as_ref()
        .map(|(_, metrics, _)| metrics.clone())
        .unwrap_or_else(|| json!({}));
    let processed = current["processed_frames"].as_i64();
    let previous_processed = previous_metrics["processed_frames"].as_i64();
    let input_ts = current["last_input_frame_ts_ms"].as_i64();
    let previous_input_ts = previous_metrics["last_input_frame_ts_ms"].as_i64();
    let inference_ts = current["last_inference_ts_ms"].as_i64();
    let previous_inference_ts = previous_metrics["last_inference_ts_ms"].as_i64();

    // 输入推进看输入帧时间戳，处理推进看处理完成帧数。
    // 两者都看处理完成帧数时，"输入还在来但推理停滞"会被误判成输入中断。
    let input_advanced = match (input_ts, previous_input_ts) {
        (Some(now_value), Some(before)) => now_value > before,
        _ => match (processed, previous_processed) {
            (Some(now_value), Some(before)) => now_value > before,
            _ => false,
        },
    };
    let inference_advanced = match (processed, previous_processed) {
        (Some(now_value), Some(before)) => now_value > before,
        _ => match (inference_ts, previous_inference_ts) {
            (Some(now_value), Some(before)) => now_value > before,
            _ => false,
        },
    };
    let mut metrics = current.clone();
    let input_advanced_at = if input_advanced {
        now.timestamp()
    } else {
        previous_metrics["_input_advanced_at"]
            .as_i64()
            .unwrap_or_else(|| now.timestamp())
    };
    let inference_advanced_at = if inference_advanced {
        now.timestamp()
    } else {
        previous_metrics["_inference_advanced_at"]
            .as_i64()
            .unwrap_or_else(|| now.timestamp())
    };
    metrics["_input_advanced_at"] = json!(input_advanced_at);
    metrics["_inference_advanced_at"] = json!(inference_advanced_at);

    if !node_fresh {
        return (
            "NODE_LOST".to_string(),
            "节点心跳过期，已暂停向该节点派单".to_string(),
            metrics,
        );
    }
    if !worker_fresh {
        return (
            "WORKER_LOST".to_string(),
            "执行器心跳过期，未确认停止的预约继续保留".to_string(),
            metrics,
        );
    }
    if processed.is_none() && input_ts.is_none() && inference_ts.is_none() {
        return (
            "UNKNOWN".to_string(),
            "关键指标缺失，无法定位原因".to_string(),
            metrics,
        );
    }
    let input_stale = now.timestamp() - input_advanced_at >= heartbeat * 3;
    let inference_stale = now.timestamp() - inference_advanced_at >= heartbeat * 2;
    if input_stale {
        return (
            "INPUT_LOST".to_string(),
            "连续多个周期没有新的输入帧".to_string(),
            metrics,
        );
    }
    if inference_stale {
        return (
            "STALLED".to_string(),
            "输入仍在推进，但没有新的处理完成帧".to_string(),
            metrics,
        );
    }
    let processing_fps = current["processing_fps"].as_f64();
    let target_fps = current["target_fps"].as_f64();
    let queue_depth = current["queue_depth"].as_i64();
    let previous_queue_depth = previous_metrics["queue_depth"].as_i64();
    if let (Some(processing), Some(target)) = (processing_fps, target_fps) {
        if target > 0.0
            && processing < target
            && queue_depth.is_some()
            && previous_queue_depth.is_some()
            && queue_depth > previous_queue_depth
        {
            return (
                "DEGRADED".to_string(),
                "处理帧率低于目标且积压增长".to_string(),
                metrics,
            );
        }
    }
    ("HEALTHY".to_string(), "处理持续推进".to_string(), metrics)
}

/// 对外上报的字段校验。进度按 0..100 接收，内部统一存 0..1。
fn validate(body: &StatusReport) -> Api<Option<f64>> {
    if body.version != "1.0" || body.event_type != "task.status.update" {
        return Err(invalid());
    }
    if !EXTERNAL_STATES.contains(&body.state.as_str()) {
        return Err(invalid());
    }
    if !text_ok(&body.event_id, 128)
        || !text_ok(&body.algorithm_id, 128)
        || !text_ok(&body.task_id, 256)
    {
        return Err(invalid());
    }
    let percent = match body.progress {
        Some(value) => {
            if !value.is_finite() || !(0.0..=100.0).contains(&value) {
                return Err(invalid());
            }
            Some(value / 100.0)
        }
        None => None,
    };
    let stage = body.stage.as_deref().unwrap_or("");
    let message = body.message.as_deref().unwrap_or("");
    if stage.len() > 128 || message.len() > MAX_TEXT {
        return Err(invalid());
    }
    Ok(percent)
}

pub(super) async fn report(
    State(a): State<App>,
    h: HeaderMap,
    Json(body): Json<StatusReport>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    if p.role == "worker" {
        return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
    }
    let percent = validate(&body)?;
    let stage = body.stage.clone().unwrap_or_default();
    let message = body.message.clone().unwrap_or_default();
    let extensions = body.extensions.clone().unwrap_or_else(|| json!({}));
    if !extensions.is_object() {
        return Err(invalid());
    }
    let sequence = extensions.get("sequence").and_then(|value| value.as_i64());

    let binding = bind(&a.db, &p.app_id, &body.task_id, &body.algorithm_id).await?;
    // 按应用串行分配事件 ID，避免较小 ID 晚提交而被增量游标跳过。
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("cv-events:{}", p.app_id))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    let previous = snapshot(&mut *tx, &p.app_id, &body.task_id).await?;
    let previous_sequence = previous
        .as_ref()
        .and_then(|(_, extensions, _, _, _)| extensions.get("sequence"))
        .and_then(|value| value.as_i64());
    let epoch = |v: &Value| v.get("producer_epoch").and_then(Value::as_i64).unwrap_or(0);
    for key in ["sequence", "producer_epoch"] {
        if extensions
            .get(key)
            .is_some_and(|n| n.as_i64().is_none_or(|i| i < 0))
        {
            return Err(invalid());
        }
    }
    let old_epoch = previous
        .as_ref()
        .map(|(_, ext, _, _, _)| epoch(ext))
        .unwrap_or(0);
    // Older observation-only reporters start at one on every process start.
    // Only accept resets with a newer source clock and reject delayed older observations.
    let legacy_clock = binding.task.is_none() && old_epoch == 0 && epoch(&extensions) == 0;
    let clock_order = body.timestamp.zip(previous.as_ref().and_then(|v| v.4));
    let stale = match (sequence, previous_sequence) {
        _ if legacy_clock && clock_order.is_some_and(|(n, o)| n < o) => true,
        (Some(1), Some(before))
            if before > 1 && legacy_clock && clock_order.is_some_and(|(n, o)| n > o) =>
        {
            false
        }
        _ if epoch(&extensions) != old_epoch => epoch(&extensions) < old_epoch,
        (None, Some(_)) => true,
        (Some(current), Some(before)) => current <= before,
        _ => false,
    };
    let version: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version),0)+1 FROM vrs_status_events WHERE app=$1 AND business_task_id=$2",
    )
    .bind(&p.app_id)
    .bind(&body.task_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(unavailable)?;
    let perception = perception_for(&a.config, &binding);
    let progress = match percent {
        Some(value) => json!({"percent": value}),
        None => json!({}),
    };
    let inserted = sqlx::query(
        "INSERT INTO vrs_status_events
          (event_id,app,algorithm_id,business_task_id,task,state,progress,stage,message,extensions,sequence,timestamp_ms,source,node_id,attempt,fence,perception_level,version)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,'app',$13,$14,$15,$16,$17)
         ON CONFLICT (event_id) DO NOTHING RETURNING id",
    )
    .bind(&body.event_id)
    .bind(&p.app_id)
    .bind(&binding.algorithm)
    .bind(&body.task_id)
    .bind(binding.task.as_ref())
    .bind(&body.state)
    .bind(&progress)
    .bind(&stage)
    .bind(&message)
    .bind(&extensions)
    .bind(sequence)
    .bind(body.timestamp)
    .bind(binding.node.as_ref())
    .bind(binding.attempt.as_ref())
    .bind(binding.fence)
    .bind(&perception)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await
    .map_err(unavailable)?;
    if inserted.is_none() {
        let existing = sqlx::query(
            "SELECT app,version,business_task_id,algorithm_id FROM vrs_status_events WHERE event_id=$1",
        )
        .bind(&body.event_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let Some(existing) = existing else {
            return Err(Error(StatusCode::CONFLICT, "EVENT_ID_CONFLICT"));
        };
        if existing.get::<String, _>("app") != p.app_id
            || existing.get::<String, _>("business_task_id") != body.task_id
            || existing.get::<String, _>("algorithm_id") != binding.algorithm
        {
            return Err(Error(StatusCode::CONFLICT, "EVENT_ID_CONFLICT"));
        }
        return Ok(ok(json!({
            "accepted": true,
            "duplicate": true,
            "event_id": body.event_id,
            "version": existing.get::<i64, _>("version"),
            "task_id": binding.task,
        })));
    }

    // 任务已绑定时同步进度快照；生命周期状态仍由调度器决定。
    if !stale {
        if let Some(task) = binding.task.as_ref() {
            if body.state == "RUNNING" {
                let mut snapshot_progress = progress.clone();
                if !stage.is_empty() {
                    snapshot_progress["stage"] = json!(stage);
                }
                if !message.is_empty() {
                    snapshot_progress["message"] = json!(message);
                }
                sqlx::query(
                    "UPDATE vrs_tasks SET progress=$2,version=version+1,updated_at=now() WHERE id=$1 AND status IN ('assigned','running') AND attempt IS NOT DISTINCT FROM $3",
                )
                .bind(task)
                .bind(&snapshot_progress)
                .bind(&binding.attempt)
                .execute(&mut *tx)
                .await
                .map_err(unavailable)?;
            }
        }
    }

    let node_fresh = match binding.node.as_ref() {
        Some(node) => sqlx::query_scalar::<_, bool>(
            "SELECT COALESCE(heartbeat>now()-interval '12 seconds',false) FROM vrs_nodes WHERE id=$1",
        )
        .bind(node)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .unwrap_or(false),
        None => true,
    };
    let worker_fresh = match binding.task.as_ref() {
        Some(task) => sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT 1 FROM vrs_reservations r
               JOIN vrs_tasks t ON t.id=r.task
               WHERE r.task=$1 AND r.state IN ('held','active') AND r.lease_until<now())",
        )
        .bind(task)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?,
        None => true,
    };
    let heartbeat_seconds = heartbeat_for(&a.config, &binding);
    let previous_health = sqlx::query(
        "SELECT health,metrics,observed_at FROM vrs_task_health WHERE app=$1 AND business_task_id=$2",
    )
    .bind(&p.app_id)
    .bind(&body.task_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(unavailable)?;
    let previous_health = previous_health.map(|row| {
        (
            row.get::<String, _>("health"),
            row.get::<Value, _>("metrics"),
            row.get::<DateTime<Utc>, _>("observed_at"),
        )
    });
    let (health, reason, metrics) = evaluate_health(
        if old_epoch != epoch(&extensions)
            || (sequence == Some(1) && previous_sequence.is_some_and(|v| v > 1))
        {
            None
        } else {
            previous_health
        },
        &extensions,
        node_fresh,
        worker_fresh,
        heartbeat_seconds,
        Utc::now(),
    );
    let health = if stale {
        // 乱序事件照常入库，但不改写当前健康判定：迟到的观测不能把状态拖回旧结论。
        sqlx::query_scalar::<_, String>(
            "SELECT live_health FROM vrs_current_observations WHERE app=$1 AND business_task_id=$2",
        )
        .bind(&p.app_id)
        .bind(&body.task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?
    } else {
        sqlx::query(
            "INSERT INTO vrs_task_health(task,app,business_task_id,health,reason,metrics,observed_at,event_id,heartbeat_seconds)
             VALUES($1,$2,$3,$4,$5,$6,now(),$7,$8)
             ON CONFLICT (app,business_task_id) DO UPDATE
             SET event_id=EXCLUDED.event_id,heartbeat_seconds=EXCLUDED.heartbeat_seconds,health=EXCLUDED.health,reason=EXCLUDED.reason,metrics=EXCLUDED.metrics,
                 observed_at=now(),task=COALESCE(EXCLUDED.task,vrs_task_health.task)",
        )
        .bind(binding.task.as_ref())
        .bind(&p.app_id)
        .bind(&body.task_id)
        .bind(&health)
        .bind(&reason)
        .bind(&metrics)
        .bind(inserted.as_ref().unwrap().get::<i64,_>("id"))
        .bind(heartbeat_seconds.clamp(1,86400))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        health
    };
    tx.commit().await.map_err(unavailable)?;

    Ok(ok(json!({
        "accepted": true,
        "duplicate": false,
        "stale": stale,
        "event_id": body.event_id,
        "task_id": binding.task,
        "version": version,
        "health": health,
    })))
}

fn heartbeat_for(config: &Config, binding: &Binding) -> i64 {
    // 优先用任务实际绑定的执行器声明的周期：全局最小值会把快周期算法的影响
    // 扩散到其他算法，误判它们失联或停滞。
    binding
        .executor
        .as_ref()
        .and_then(|id| config.executors.iter().find(|e| &e.id == id))
        .map(|e| e.heartbeat_interval_seconds)
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_HEARTBEAT_SECONDS)
}

/// 内部口径 0..1，对外口径 0..100。
fn external_progress(internal: &Value) -> Value {
    match internal.get("percent").and_then(|value| value.as_f64()) {
        Some(percent) => json!(percent * 100.0),
        None => Value::Null,
    }
}

async fn health_value(db: &PgPool, app: &str, business_task_id: &str) -> Value {
    let row = sqlx::query(
        "SELECT live_health AS health, CASE live_health WHEN 'WORKER_LOST' THEN '任务心跳或执行租约超时' WHEN 'NODE_LOST' THEN '节点心跳超时' ELSE last_reason END AS reason,observed_at FROM vrs_current_observations WHERE app=$1 AND business_task_id=$2",
    )
    .bind(app)
    .bind(business_task_id)
    .fetch_optional(db)
    .await;
    match row {
        Ok(Some(row)) => json!({
            "state": row.get::<String, _>("health"),
            "reason": row.get::<String, _>("reason"),
            "observed_at": row.get::<DateTime<Utc>, _>("observed_at"),
        }),
        _ => json!({"state": "UNKNOWN", "reason": "尚无健康观测", "observed_at": Value::Null}),
    }
}

async fn latest_event(db: &PgPool, app: &str, business_task_id: &str) -> Api<Option<Value>> {
    let row = sqlx::query(
        "SELECT state,progress,stage,message,extensions,timestamp_ms,perception_level,version,node_id,attempt
         FROM vrs_current_observations WHERE app=$1 AND business_task_id=$2",
    )
    .bind(app)
    .bind(business_task_id)
    .fetch_optional(db)
    .await
    .map_err(unavailable)?;
    Ok(row.map(|row| {
        json!({
            "state": row.get::<String, _>("state"),
            "progress": external_progress(&row.get::<Value, _>("progress")),
            "stage": row.get::<String, _>("stage"),
            "message": row.get::<String, _>("message"),
            "extensions": row.get::<Value, _>("extensions"),
            "timestamp": row.get::<Option<i64>, _>("timestamp_ms"),
            "perception_level": row.get::<String, _>("perception_level"),
            "version": row.get::<i64, _>("version"),
            "node_id": row.get::<Option<String>, _>("node_id"),
            "attempt_id": row.get::<Option<String>, _>("attempt"),
        })
    }))
}

/// 对外只暴露算法状态；调度生命周期另列，失败与取消不伪装成算法失败。
async fn scheduler_lifecycle(db: &PgPool, task: &str) -> Value {
    let row = sqlx::query(
        "SELECT status,node,attempt,fence,version,updated_at FROM vrs_tasks WHERE id=$1",
    )
    .bind(task)
    .fetch_optional(db)
    .await;
    match row {
        Ok(Some(row)) => json!({
            "status": row.get::<String, _>("status"),
            "node_id": row.get::<Option<String>, _>("node"),
            "attempt_id": row.get::<Option<String>, _>("attempt"),
            "fence": row.get::<Option<i64>, _>("fence"),
            "version": row.get::<i64, _>("version"),
            "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
        }),
        _ => Value::Null,
    }
}

pub(super) async fn get(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    if let Some(row) = sqlx::query(
        "SELECT id,app,algorithm_id,business_task_id,shard_count FROM vrs_task_groups WHERE id=$1",
    )
    .bind(&id)
    .fetch_optional(&a.db)
    .await
    .map_err(unavailable)?
    {
        if row.get::<String, _>("app") != p.app_id && p.role != "admin" {
            return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
        }
        return Ok(ok(group_value(&a, &row).await?));
    }
    if let Some(row) = sqlx::query(
        "SELECT id,app,business_task_id,algorithm_id,status,node,attempt,fence,progress FROM vrs_tasks WHERE id=$1",
    )
    .bind(&id)
    .fetch_optional(&a.db)
    .await
    .map_err(unavailable)?
    {
        if row.get::<String, _>("app") != p.app_id && p.role != "admin" {
            return Err(Error(StatusCode::FORBIDDEN, "FORBIDDEN"));
        }
        return Ok(ok(task_value(&a, &row).await?));
    }
    let business_task_id = id;
    let event = latest_event(&a.db, &p.app_id, &business_task_id).await?;
    let Some(event) = event else {
        return Err(Error(StatusCode::NOT_FOUND, "NOT_FOUND"));
    };
    let bound = sqlx::query(
        "SELECT id,app,business_task_id,algorithm_id,status,node,attempt,fence,progress FROM vrs_tasks
         WHERE app=$1 AND (business_task_id=$2 OR body->>'app_task_id'=$2) ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&p.app_id)
    .bind(&business_task_id)
    .fetch_optional(&a.db)
    .await
    .map_err(unavailable)?;
    let scheduler = match bound {
        Some(row) => scheduler_lifecycle(&a.db, &row.get::<String, _>("id")).await,
        None => Value::Null,
    };
    Ok(ok(json!({
        "task_id": business_task_id,
        "business_task_id": business_task_id,
        "algorithm_id": event["algorithm_id"].clone(),
        "state": event["state"].clone(),
        "progress": event["progress"].clone(),
        "stage": event["stage"].clone(),
        "message": event["message"].clone(),
        "extensions": event["extensions"].clone(),
        "timestamp": event["timestamp"].clone(),
        "perception_level": event["perception_level"].clone(),
        "version": event["version"].clone(),
        "health": health_value(&a.db, &p.app_id, &business_task_id).await,
        "scheduler": scheduler,
    })))
}

async fn task_value(a: &App, row: &sqlx::postgres::PgRow) -> Api<Value> {
    let app = row.get::<String, _>("app");
    let business_task_id = row.get::<String, _>("business_task_id");
    let task = row.get::<String, _>("id");
    let event = latest_event(&a.db, &app, &business_task_id).await?;
    Ok(json!({
        "task_id": task,
        "business_task_id": business_task_id,
        "algorithm_id": row.get::<String, _>("algorithm_id"),
        "state": event.as_ref().map(|value| value["state"].clone()).unwrap_or(Value::Null),
        "progress": event.as_ref().map(|value| value["progress"].clone()).unwrap_or(Value::Null),
        "stage": event.as_ref().map(|value| value["stage"].clone()).unwrap_or(Value::Null),
        "message": event.as_ref().map(|value| value["message"].clone()).unwrap_or(Value::Null),
        "extensions": event.as_ref().map(|value| value["extensions"].clone()).unwrap_or(Value::Null),
        "timestamp": event.as_ref().map(|value| value["timestamp"].clone()).unwrap_or(Value::Null),
        "perception_level": event.as_ref().map(|value| value["perception_level"].clone()).unwrap_or(Value::Null),
        "version": event.as_ref().map(|value| value["version"].clone()).unwrap_or(Value::Null),
        "health": health_value(&a.db, &app, &business_task_id).await,
        "scheduler": scheduler_lifecycle(&a.db, &task).await,
    }))
}

/// 任务组视图：父批次只做聚合，不参与调度与预约。
async fn group_value(a: &App, row: &sqlx::postgres::PgRow) -> Api<Value> {
    let app = row.get::<String, _>("app");
    let group = row.get::<String, _>("id");
    let business_task_id = row.get::<String, _>("business_task_id");
    let shards = sqlx::query(
        "SELECT id,shard_index,status,node,attempt,progress,business_task_id FROM vrs_tasks
         WHERE group_id=$1 ORDER BY shard_index",
    )
    .bind(&group)
    .fetch_all(&a.db)
    .await
    .map_err(unavailable)?;
    let mut items: Vec<Value> = Vec::new();
    let mut total = 0.0_f64;
    let mut succeeded = 0_i64;
    let mut failed = 0_i64;
    let mut running = 0_i64;
    for shard in &shards {
        let status = shard.get::<String, _>("status");
        let progress = shard.get::<Value, _>("progress");
        let percent = progress
            .get("percent")
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0);
        total += if status == "succeeded" { 1.0 } else { percent };
        match status.as_str() {
            "succeeded" => succeeded += 1,
            "failed" | "cancelled" => failed += 1,
            "running" | "assigned" | "cancelling" | "recovering" => running += 1,
            _ => {}
        }
        let shard_business = shard.get::<String, _>("business_task_id");
        let shard_event = latest_event(&a.db, &app, &shard_business).await?;
        items.push(json!({
            "shard_index": shard.get::<Option<i64>, _>("shard_index"),
            "task_id": shard.get::<String, _>("id"),
            "business_task_id": shard_business,
            "scheduler_status": status,
            "node_id": shard.get::<Option<String>, _>("node"),
            "attempt_id": shard.get::<Option<String>, _>("attempt"),
            "progress": external_progress(&progress),
            "state": shard_event.as_ref().map(|value| value["state"].clone()).unwrap_or(Value::Null),
        }));
    }
    let count = shards.len().max(1) as f64;
    let state = if failed > 0 {
        "FAILED"
    } else if succeeded as f64 == count {
        "SUCCESS"
    } else if running > 0 {
        "RUNNING"
    } else {
        "PENDING"
    };
    Ok(json!({
        "task_id": group,
        "business_task_id": business_task_id,
        "algorithm_id": row.get::<String, _>("algorithm_id"),
        "state": state,
        "progress": (total / count) * 100.0,
        "shard_count": shards.len(),
        "shards": items,
        "health": health_value(&a.db, &app, &business_task_id).await,
    }))
}

pub(super) async fn list(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<StatusQuery>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(invalid());
    }
    if let Some(state) = q.algorithm_id.as_ref() {
        if state.len() > 128 {
            return Err(invalid());
        }
    }
    let scope = if p.role == "admin" {
        q.app.clone().unwrap_or_else(|| p.app_id.clone())
    } else {
        p.app_id.clone()
    };
    let cursor = q.cursor.unwrap_or(0);
    if cursor < 0
        || q.state
            .as_ref()
            .is_some_and(|v| !EXTERNAL_STATES.contains(&v.as_str()))
    {
        return Err(invalid());
    }
    let rows = sqlx::query(
        "SELECT *,id AS seen_id FROM vrs_current_observations
         WHERE id>$1 AND (app=$2 OR $6) AND ($3::text IS NULL OR algorithm_id=$3)
         AND ($4::text IS NULL OR state=$4) ORDER BY id ASC LIMIT $5",
    )
    .bind(cursor)
    .bind(&scope)
    .bind(q.algorithm_id.as_ref())
    .bind(q.state.as_ref())
    .bind(limit)
    .bind(p.role == "admin" && scope == "*")
    .fetch_all(&a.db)
    .await
    .map_err(unavailable)?;
    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "app":row.get::<String,_>("app"),
                "health":{"state":row.get::<String,_>("live_health"),"observed_at":row.get::<DateTime<Utc>,_>("observed_at")},
                "node_id":row.get::<Option<String>,_>("node_id"),
                "observed_at":row.get::<DateTime<Utc>,_>("observed_at"),
                "task_id": row.get::<String, _>("business_task_id"),
                "business_task_id": row.get::<String, _>("business_task_id"),
                "algorithm_id": row.get::<String, _>("algorithm_id"),
                "state": row.get::<String, _>("state"),
                "progress": external_progress(&row.get::<Value, _>("progress")),
                "stage": row.get::<String, _>("stage"),
                "message": row.get::<String, _>("message"),
                "extensions": row.get::<Value, _>("extensions"),
                "timestamp": row.get::<Option<i64>, _>("timestamp_ms"),
                "perception_level": row.get::<String, _>("perception_level"),
                "version": row.get::<i64, _>("version"),
            })
        })
        .collect();
    // 游标按"已消费的事件"推进，不能被乱序事件拉回去。
    let next = rows
        .iter()
        .map(|row| row.get::<i64, _>("seen_id"))
        .max()
        .unwrap_or(cursor);
    Ok(ok(json!({"items": items, "next_cursor": next.to_string()})))
}

#[cfg(test)]
mod status_tests {
    use super::*;

    fn report(state: &str, progress: Option<f64>) -> StatusReport {
        StatusReport {
            version: "1.0".to_string(),
            event_type: "task.status.update".to_string(),
            event_id: "6f9b1e8a-6a1d-4e4b-9f8d-8b8a1f6f7d01".to_string(),
            algorithm_id: "algo_stream_video_analyze".to_string(),
            task_id: "camera-003-analysis".to_string(),
            state: state.to_string(),
            progress,
            stage: Some("detect_and_track".to_string()),
            message: Some("正在处理视频".to_string()),
            extensions: Some(json!({})),
            timestamp: Some(1736659820123),
        }
    }

    #[test]
    fn external_progress_uses_the_zero_to_one_hundred_scale() {
        assert_eq!(external_progress(&json!({"percent": 0.375})), json!(37.5));
        assert_eq!(external_progress(&json!({})), Value::Null);
    }

    #[test]
    fn validation_converts_progress_and_rejects_unknown_states() {
        assert_eq!(
            validate(&report("RUNNING", Some(37.5))).ok().flatten(),
            Some(0.375)
        );
        assert!(validate(&report("RUNNING", Some(101.0))).is_err());
        assert!(validate(&report("RUNNING", Some(-1.0))).is_err());
        assert!(validate(&report("CANCELLED", None)).is_err());
        assert!(validate(&report("unknown", None)).is_err());
        let mut wrong_version = report("RUNNING", None);
        wrong_version.version = "2.0".to_string();
        assert!(validate(&wrong_version).is_err());
        let mut wrong_event = report("RUNNING", None);
        wrong_event.event_type = "task.progress".to_string();
        assert!(validate(&wrong_event).is_err());
    }

    #[test]
    fn health_reports_node_loss_before_anything_else() {
        let now = Utc::now();
        let (health, _, _) = evaluate_health(
            None,
            &json!({"processed_frames": 10}),
            false,
            false,
            30,
            now,
        );
        assert_eq!(health, "NODE_LOST");
    }

    #[test]
    fn health_reports_worker_loss_when_the_node_is_still_alive() {
        let now = Utc::now();
        let (health, _, _) =
            evaluate_health(None, &json!({"processed_frames": 10}), true, false, 30, now);
        assert_eq!(health, "WORKER_LOST");
    }

    #[test]
    fn health_is_unknown_without_the_metrics_that_show_progress() {
        let now = Utc::now();
        let (health, _, _) = evaluate_health(None, &json!({}), true, true, 30, now);
        assert_eq!(health, "UNKNOWN");
    }

    #[test]
    fn health_detects_a_stalled_input_after_three_intervals() {
        let now = Utc::now();
        let stale = now.timestamp() - 200;
        let previous = Some((
            "HEALTHY".to_string(),
            json!({"processed_frames": 100, "_input_advanced_at": stale, "_inference_advanced_at": stale}),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({"processed_frames": 100, "last_input_frame_ts_ms": 1736659820001_i64}),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "INPUT_LOST");
    }

    #[test]
    fn health_detects_stalled_inference_while_input_keeps_arriving() {
        let now = Utc::now();
        let previous = Some((
            "HEALTHY".to_string(),
            json!({
                "processed_frames": 100,
                "_input_advanced_at": now.timestamp(),
                "_inference_advanced_at": now.timestamp() - 120
            }),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({
                "processed_frames": 100,
                "last_input_frame_ts_ms": now.timestamp() * 1000,
                "last_inference_ts_ms": now.timestamp() * 1000 - 5000
            }),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "STALLED");
    }

    #[test]
    fn health_separates_a_lost_input_from_a_stalled_pipeline() {
        let now = Utc::now();
        // 输入帧时间戳在推进，处理完成帧数不动：定位为 STALLED，不是 INPUT_LOST。
        let previous = Some((
            "HEALTHY".to_string(),
            json!({
                "processed_frames": 100,
                "last_input_frame_ts_ms": (now.timestamp() - 5) * 1000,
                "_input_advanced_at": now.timestamp() - 5,
                "_inference_advanced_at": now.timestamp() - 120
            }),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({
                "processed_frames": 100,
                "last_input_frame_ts_ms": now.timestamp() * 1000,
                "last_inference_ts_ms": (now.timestamp() - 120) * 1000
            }),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "STALLED");
    }

    #[test]
    fn health_reports_input_loss_even_when_processing_keeps_advancing() {
        let now = Utc::now();
        // 输入帧时间戳停住：定位为 INPUT_LOST。
        let previous = Some((
            "HEALTHY".to_string(),
            json!({
                "processed_frames": 100,
                "last_input_frame_ts_ms": (now.timestamp() - 200) * 1000,
                "_input_advanced_at": now.timestamp() - 200,
                "_inference_advanced_at": now.timestamp()
            }),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({
                "processed_frames": 140,
                "last_input_frame_ts_ms": (now.timestamp() - 200) * 1000,
                "last_inference_ts_ms": now.timestamp() * 1000
            }),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "INPUT_LOST");
    }

    #[test]
    fn health_reports_degradation_when_fps_drops_and_backlog_grows() {
        let now = Utc::now();
        let previous = Some((
            "HEALTHY".to_string(),
            json!({
                "processed_frames": 100,
                "queue_depth": 1,
                "_input_advanced_at": now.timestamp(),
                "_inference_advanced_at": now.timestamp()
            }),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({
                "processed_frames": 150,
                "processing_fps": 10.0,
                "target_fps": 15.0,
                "queue_depth": 6
            }),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "DEGRADED");
    }

    #[test]
    fn health_is_healthy_when_frames_keep_advancing() {
        let now = Utc::now();
        let previous = Some((
            "HEALTHY".to_string(),
            json!({
                "processed_frames": 100,
                "queue_depth": 1,
                "_input_advanced_at": now.timestamp(),
                "_inference_advanced_at": now.timestamp()
            }),
            now,
        ));
        let (health, _, _) = evaluate_health(
            previous,
            &json!({
                "processed_frames": 160,
                "processing_fps": 25.0,
                "target_fps": 15.0,
                "queue_depth": 1
            }),
            true,
            true,
            30,
            now,
        );
        assert_eq!(health, "HEALTHY");
    }
}
