use super::*;
use crate::modelhub::node_weights::{self, CHUNK, ModelRef};
use std::io::Read;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    method: String,
    source: String,
    model_id: String,
}

#[derive(sqlx::FromRow, serde::Serialize)]
struct Job {
    id: String,
    node_id: String,
    source: String,
    model_id: String,
    method: String,
    state: String,
    bytes_received: i64,
    bytes_total: Option<i64>,
    error: Option<String>,
    updated_at: DateTime<Utc>,
}

pub(super) async fn active(db: &PgPool, id: &str) -> Api<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM vrs_ollama_node_transfers WHERE node_id=$1 AND state IN ('queued','running'))")
        .bind(id).fetch_one(db).await.map_err(unavailable)
}

pub async fn enqueue(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Input>,
) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    let model = node_weights::canonical(&input.source, &input.model_id).map_err(|_| invalid())?;
    if !matches!(input.method.as_str(), "nfs" | "ssh") {
        return Err(invalid());
    }
    let mut tx = app.db.begin().await.map_err(unavailable)?;
    let node: Node = sqlx::query_as("SELECT * FROM vrs_ollama_nodes WHERE node_id=$1 FOR UPDATE")
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or_else(missing)?;
    if node.state != "ready" || node.last_error.is_some() {
        return Err(unavailable_node());
    }
    if node.placement.as_deref() != Some("managed") {
        return Err(Error(
            StatusCode::CONFLICT,
            "OLLAMA_NODE_TRANSFER_UNSUPPORTED",
        ));
    }
    if input.method == "nfs" && !node.nfs {
        return Err(Error(StatusCode::CONFLICT, "OLLAMA_NODE_NFS_UNAVAILABLE"));
    }
    let queued_id = Uuid::new_v4().simple().to_string();
    let result = sqlx::query(
        "INSERT INTO vrs_ollama_node_transfers(id,node_id,source,model_id,method,state)
        VALUES ($1,$2,$3,$4,$5,'queued') ON CONFLICT DO NOTHING",
    )
    .bind(&queued_id)
    .bind(&id)
    .bind(&input.source)
    .bind(&model)
    .bind(&input.method)
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    let job: Job = if result.rows_affected() > 0 {
        sqlx::query_as("SELECT * FROM vrs_ollama_node_transfers WHERE id=$1")
            .bind(&queued_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?
    } else {
        sqlx::query_as("SELECT * FROM vrs_ollama_node_transfers WHERE node_id=$1 AND state IN ('queued','running')")
            .bind(&id).fetch_optional(&mut *tx).await.map_err(unavailable)?
            .filter(|job:&Job|job.model_id==model && job.method==input.method)
            .ok_or(Error(StatusCode::CONFLICT,"OLLAMA_NODE_TRANSFER_BUSY"))?
    };
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!(job)))
}

pub async fn list(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Api<Json<Value>> {
    manage(&app, &headers).await?;
    get(&app.db, &id).await?;
    let jobs:Vec<Job>=sqlx::query_as("SELECT * FROM vrs_ollama_node_transfers WHERE node_id=$1 ORDER BY updated_at DESC LIMIT 100")
        .bind(&id).fetch_all(&app.db).await.map_err(unavailable)?;
    Ok(ok(json!({"items":jobs})))
}

async fn json_request(request: reqwest::RequestBuilder) -> anyhow::Result<Value> {
    let data = request
        .timeout(Duration::from_secs(620))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(data)
}

async fn execute(db: &PgPool, job: &Job) -> anyhow::Result<()> {
    let node = get(db, &job.node_id)
        .await
        .map_err(|_| anyhow::anyhow!("node unavailable"))?;
    anyhow::ensure!(
        node.state == "ready" && node.last_error.is_none(),
        "node unavailable"
    );
    anyhow::ensure!(!super::active(&node).await, "node has active work");
    let origin = format!("{}/api/v1/node-weights", node.origin("hub"));
    if job.method == "nfs" {
        anyhow::ensure!(node.nfs, "NFS unavailable");
        json_request(
            client()
                .post(format!("{origin}/shared"))
                .json(&json!({"source":job.source,"model_id":job.model_id})),
        )
        .await?;
        return Ok(());
    }
    let input = ModelRef {
        source: job.source.clone(),
        model_id: job.model_id.clone(),
    };
    let plan = tokio::task::spawn_blocking(move || node_weights::main_plan(&input)).await??;
    let sizes = plan.sizes();
    let total: i64 = sizes
        .iter()
        .try_fold(0i64, |total, size| {
            total.checked_add(i64::try_from(*size).ok()?)
        })
        .ok_or_else(|| anyhow::anyhow!("model too large"))?;
    let init = json_request(
        client()
            .post(format!("{origin}/transfers"))
            .json(&plan.manifest),
    )
    .await?;
    let transfer = init["transfer_id"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| anyhow::anyhow!("invalid transfer receipt"))?;
    let offsets = init["offsets"]
        .as_array()
        .filter(|items| items.len() == sizes.len())
        .ok_or_else(|| anyhow::anyhow!("invalid transfer offsets"))?;
    let mut received: i64 = offsets
        .iter()
        .zip(&sizes)
        .map(|(value, &size)| value.as_u64().filter(|&n| n <= size).map(|n| n as i64))
        .sum::<Option<i64>>()
        .ok_or_else(|| anyhow::anyhow!("invalid transfer offsets"))?;
    update_progress(db, &job.id, received, total).await?;
    let mut buffer = vec![0u8; CHUNK];
    for (index, &size) in sizes.iter().enumerate() {
        let mut offset = offsets[index].as_u64().unwrap();
        let mut file = plan.chunks(index, offset)?;
        while offset < size {
            let len = (size - offset).min(CHUNK as u64) as usize;
            file.read_exact(&mut buffer[..len])?;
            let reply = json_request(
                client()
                    .put(format!(
                        "{origin}/transfers/{transfer}/{index}?offset={offset}"
                    ))
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(buffer[..len].to_vec()),
            )
            .await?;
            offset += len as u64;
            anyhow::ensure!(
                reply["offset"].as_u64() == Some(offset),
                "transfer offset changed"
            );
            received += len as i64;
            update_progress(db, &job.id, received, total).await?;
        }
    }
    json_request(client().post(format!("{origin}/transfers/{transfer}/complete"))).await?;
    Ok(())
}
async fn update_progress(db: &PgPool, id: &str, bytes: i64, total: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE vrs_ollama_node_transfers SET bytes_received=$2, bytes_total=$3, updated_at=now() WHERE id=$1")
        .bind(id).bind(bytes).bind(total).execute(db).await?;
    Ok(())
}

pub fn run(db: PgPool) {
    tokio::spawn(async move {
        let mut jobs = tokio::task::JoinSet::new();
        let mut local_jobs = std::collections::HashSet::new();
        loop {
            while let Some(Ok(id)) = jobs.try_join_next() {
                local_jobs.remove(&id);
            }
            if jobs.len() < 3 {
                let queued = sqlx::query_as::<_, Job>(
                    "UPDATE vrs_ollama_node_transfers SET state='running',updated_at=now()
                    WHERE id IN (SELECT id FROM vrs_ollama_node_transfers WHERE (state='queued' OR
                        (state='running' AND updated_at<now()-interval '10 minutes'))
                        AND NOT (id=ANY($2)) ORDER BY updated_at LIMIT $1 FOR UPDATE SKIP LOCKED)
                    RETURNING *",
                )
                .bind(3 - jobs.len() as i64)
                .bind(local_jobs.iter().cloned().collect::<Vec<String>>())
                .fetch_all(&db)
                .await
                .unwrap_or_default();
                for job in queued {
                    local_jobs.insert(job.id.clone());
                    let db = db.clone();
                    jobs.spawn(async move {
                        let result=execute(&db,&job).await;
                        let (state,code)=match result {
                            Ok(())=>("succeeded",None),
                            Err(error)=> {
                                eprintln!("remote Ollama weight preparation failed on {}",job.node_id);
                                ("failed",Some(match error.to_string().as_str() {
                                    "node has active work"=>"OLLAMA_NODE_TASKS_ACTIVE",
                                    "node unavailable"=>"OLLAMA_NODE_UNAVAILABLE",
                                    "NFS unavailable"=>"OLLAMA_NODE_NFS_UNAVAILABLE",
                                    _=>"OLLAMA_NODE_WEIGHT_PREPARE_FAILED",
                                }))
                            }
                        };
                        let _=sqlx::query("UPDATE vrs_ollama_node_transfers SET state=$2,error=$3,updated_at=now() WHERE id=$1")
                            .bind(&job.id).bind(state).bind(code).execute(&db).await;
                        job.id
                    });
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}
