//! Scheduler-owned policy. Only the approved binding selects an executor.
use super::*;
use crate::model::{Executor, Resources};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    executor_id: String,
    deployment_id: String,
    model_id: String,
    direct: Option<bool>,
    resources: Option<Budget>,
    restore: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    cpu_millicores: i64,
    memory_mib: i64,
    gpu_slots: i64,
    gpu_memory_mib: i64,
}
impl Budget {
    fn checked(
        self,
        mut base: Resources,
        capacity: &Resources,
        baseline: &Resources,
    ) -> Api<Resources> {
        if self.cpu_millicores <= 0
            || self.memory_mib <= 0
            || self.gpu_slots < base.gpu_slots
            || (self.gpu_slots == 0 && self.gpu_memory_mib != 0)
        {
            return Err(invalid());
        }
        base.cpu_millicores = self.cpu_millicores;
        base.memory_mib = self.memory_mib;
        base.gpu_slots = self.gpu_slots;
        base.gpu_memory_mib = self.gpu_memory_mib;
        if !base.valid() || !base.fits(baseline, capacity) {
            return Err(invalid());
        }
        Ok(base)
    }
}
pub(super) async fn list(State(a): State<App>, h: HeaderMap) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let items: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object(
 'app_id',d.app_id,'model_id',b.model_id,'deployment_id',d.id,'executor_id',e.id,'node_id',n.id,
 'direct',b.direct_override,'capacity',n.capacities,'default_resources',e.definition->'resources',
 'resources',coalesce(b.resource_override,e.definition->'resources'),
 'mode',case when b.resource_override is null then 'automatic' else 'calibrated' end)
 FROM vrs_backend_executor_bindings b JOIN vrs_backend_deployments d ON d.id=b.deployment_id
 JOIN vrs_executor_settings e ON e.id=b.executor_id JOIN vrs_nodes n ON n.id=e.node_id
 WHERE d.state='running' AND d.last_error IS NULL AND b.weights_ready AND e.state='enabled'
 ORDER BY d.app_id,b.model_id,d.id",
    )
    .fetch_all(&a.db)
    .await
    .map_err(unavailable)?;
    Ok(ok(json!({"items":items})))
}
pub(super) async fn edit(
    State(a): State<App>,
    h: HeaderMap,
    Json(b): Json<Edit>,
) -> Api<Json<Value>> {
    let p = auth(&a, &h).await?;
    require(&p, "admin")?;
    if b.direct.is_some() as u8 + b.resources.is_some() as u8 + (b.restore == Some(true)) as u8 != 1
    {
        return Err(invalid());
    }
    let mut tx = a.db.begin().await.map_err(unavailable)?;
    let row = sqlx::query(
        "SELECT e.definition->'resources' AS base,n.capacities,n.resident_baseline
 FROM vrs_backend_executor_bindings b JOIN vrs_backend_deployments d ON d.id=b.deployment_id
 JOIN vrs_executor_settings e ON e.id=b.executor_id JOIN vrs_nodes n ON n.id=e.node_id
 WHERE b.executor_id=$1 AND b.deployment_id=$2 AND b.model_id=$3 AND d.state='running'
 AND d.last_error IS NULL AND b.weights_ready AND e.state='enabled' AND NOT d.weight_reconfiguring
 FOR UPDATE OF b",
    )
    .bind(&b.executor_id)
    .bind(&b.deployment_id)
    .bind(&b.model_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(unavailable)?
    .ok_or(Error(StatusCode::CONFLICT, "BACKEND_STATE_CONFLICT"))?;
    if let Some(direct) = b.direct {
        sqlx::query(
            "UPDATE vrs_backend_executor_bindings SET direct_override=$2 WHERE executor_id=$1",
        )
        .bind(&b.executor_id)
        .bind(direct)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    } else {
        let parse = |field: &str| {
            serde_json::from_value::<Resources>(row.get(field)).map_err(|_| invalid())
        };
        let budget = b
            .resources
            .map(|v| {
                v.checked(
                    parse("base")?,
                    &parse("capacities")?,
                    &parse("resident_baseline")?,
                )
            })
            .transpose()?;
        sqlx::query(
            "UPDATE vrs_backend_executor_bindings SET resource_override=$2 WHERE executor_id=$1",
        )
        .bind(&b.executor_id)
        .bind(budget.map(|v| json!(v)))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    }
    management::audit(&mut tx, &p, "backend_model.policy", &b.executor_id).await?;
    tx.commit().await.map_err(unavailable)?;
    Ok(ok(json!({"executor_id":b.executor_id})))
}
pub(super) async fn history(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    require(&auth(&a, &h).await?, "admin")?;
    let items:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('time',a.stopped_at,'duration_ms',round(extract(epoch from a.stopped_at-a.created_at)*1000))
 FROM vrs_tasks t JOIN vrs_attempts a ON a.task=t.id JOIN vrs_backend_executor_bindings b ON b.executor_id=t.body->'executor'->>'id'
 WHERE b.executor_id=$1 AND t.deleted_at IS NULL AND a.stopped_at IS NOT NULL AND a.status='succeeded'
 ORDER BY a.stopped_at DESC LIMIT 30").bind(id).fetch_all(&a.db).await.map_err(unavailable)?;
    Ok(ok(json!({"items":items})))
}
pub(super) async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    e: &Executor,
) -> Api<(Resources, bool)> {
    if !e.id.starts_with(backend_models::EXECUTOR_PREFIX) {
        return Ok((e.resources.clone(), false));
    }
    let (budget,direct):(Option<Value>,Option<bool>)=sqlx::query_as("SELECT resource_override,direct_override FROM vrs_backend_executor_bindings WHERE executor_id=$1 FOR SHARE")
 .bind(&e.id).fetch_one(&mut **tx).await.map_err(unavailable)?;
    let resources = budget
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| invalid())?
        .unwrap_or_else(|| e.resources.clone());
    let direct = match direct {
        Some(v) => v,
        None => backend_models::deployment_direct(tx, e).await?,
    };
    Ok((resources, direct))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calibrated_budget_preserves_accelerators_and_capacity() {
        let base = Resources {
            gpu_slots: 1,
            npu_slots: 1,
            ..Default::default()
        };
        let capacity = Resources {
            cpu_millicores: 2000,
            memory_mib: 4096,
            ..base.clone()
        };
        let edit = |gpu_slots, memory_mib| {
            Budget {
                gpu_slots,
                memory_mib,
                cpu_millicores: 1000,
                gpu_memory_mib: 0,
            }
            .checked(base.clone(), &capacity, &Resources::default())
        };
        assert!(edit(0, 1024).is_err());
        assert!(edit(1, 5000).is_err());
        assert_eq!(edit(1, 1024).ok().unwrap().npu_slots, 1);
    }
}
