use anyhow::{Result, ensure};
use sqlx::{PgPool, migrate::Migrate};

// Reserve #32 for the compute agents preview. Never rename, delete or
// rewrite its history, and never accept a different build in that slot.
const PREVIEW: &str = "9cae7e402df3227f6417af6ae5470468bd415dab4eab0dfaeeca3fcdb85d8c55e8fc9221f9d66481a698e9a7dc7942af";

pub(super) async fn run(db: &PgPool) -> Result<()> {
    let mut migrations = sqlx::migrate!();
    let mut conn = db.acquire().await?;
    // Hold SQLx's advisory lock across both checks and execution. Closing this
    // one startup connection also releases the lock on error or cancellation.
    conn.close_on_drop();
    conn.lock().await?;
    conn.ensure_migrations_table().await?;
    for applied in conn.list_applied_migrations().await? {
        if migrations.iter().any(|m| m.version == applied.version) {
            continue; // SQLx checks the embedded checksum below.
        }
        ensure!(
            applied.version == 32,
            "unknown database migration {}",
            applied.version
        );
        let valid = sqlx::query_scalar::<_, bool>(
            "SELECT success AND description='compute agents' AND encode(checksum,'hex')=$1
                AND to_regclass('vrs_compute_agents') IS NOT NULL
             FROM _sqlx_migrations WHERE version=32",
        )
        .bind(PREVIEW)
        .fetch_one(&mut *conn)
        .await?;
        ensure!(valid, "unrecognized compute agents migration 32");
        sqlx::query("SELECT target_id,node_id,enrollment_id,state,last_error,retry_at,created_at,updated_at FROM vrs_compute_agents LIMIT 0")
            .execute(&mut *conn).await?;
        // Only the known extra row may be absent from the embedded list.
        migrations.set_ignore_missing(true);
    }
    migrations.set_locking(false);
    migrations.run_direct(&mut *conn).await?;
    conn.unlock().await?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires an isolated, disposable PostgreSQL database"]
async fn isolated_migration() -> Result<()> {
    ensure!(std::path::Path::new("/isolated-backup-test").is_file());
    let db = PgPool::connect(&std::env::var("BACKUP_TEST_DB")?).await?;
    ensure!(
        sqlx::query_scalar::<_, bool>(
            "SELECT to_regclass('_sqlx_migrations') IS NULL AND to_regclass('vrs_nodes') IS NULL"
        )
        .fetch_one(&db)
        .await?
    );
    let mut base = sqlx::migrate!();
    base.migrations.to_mut().retain(|m| m.version <= 31);
    base.run(&db).await?;
    sqlx::raw_sql(include_str!(
        "../../migrations/0033_compute_agent_compatibility.sql"
    ))
    .execute(&db)
    .await?;
    sqlx::query("INSERT INTO vrs_compute_agents(target_id,node_id,state) VALUES ('t','n','ready'),('u','m','failed')").execute(&db).await?;
    sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES (32,'compute agents',true,decode($1,'hex'),1)").bind(PREVIEW).execute(&db).await?;
    assert!(matches!(
        base.run(&db).await,
        Err(sqlx::migrate::MigrateError::VersionMissing(32))
    ));
    // SQLx kept its session lock on the failing connection.
    db.close().await;
    let db = PgPool::connect(&std::env::var("BACKUP_TEST_DB")?).await?;
    run(&db).await?;
    run(&db).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM vrs_compute_agents")
            .fetch_one(&db)
            .await?,
        2
    );
    for statement in [
        "UPDATE _sqlx_migrations SET checksum='bad' WHERE version=32",
        "UPDATE _sqlx_migrations SET version=99 WHERE version=32",
        "UPDATE _sqlx_migrations SET checksum='bad' WHERE version=31",
    ] {
        sqlx::query(statement).execute(&db).await?;
        assert!(run(&db).await.is_err());
        sqlx::query("UPDATE _sqlx_migrations SET version=32,checksum=decode($1,'hex') WHERE version IN (32,99)").bind(PREVIEW).execute(&db).await?;
    }
    Ok(())
}
