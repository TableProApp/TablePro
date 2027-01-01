use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;

use super::schema;

const PLAN_SNAPSHOTS: i64 = 20_270_101_000_000;

#[tokio::test]
async fn an_older_history_keeps_its_runs_and_takes_plans_after_the_upgrade() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    Migrator::with_migrations(
        schema::MIGRATOR
            .iter()
            .filter(|migration| migration.version < PLAN_SNAPSHOTS)
            .cloned()
            .collect(),
    )
    .run(&pool)
    .await
    .expect("the migrations before saved plans");
    sqlx::query(
        "INSERT INTO history (record_id, query, query_folded, driver_id, connection_id, connection_name, executed_at, \
         success) VALUES ('a', 'SELECT 1', 'select 1', 'sqlite', 'c', 'local', 1, 1)",
    )
    .execute(&pool)
    .await
    .expect("a run an older build kept");

    schema::MIGRATOR.run(&pool).await.expect("upgrade");

    sqlx::query(
        "INSERT INTO plan_snapshots (id, shape_hash, subject_sql, connection_id, database_name, driver_id, variant_key, \
         format, raw_plan, byte_count, execution_time_us, captured_at) \
         VALUES ('p', 1, 'SELECT 1', 'c', 'main', 'sqlite', 'variant:estimated', 'sqliteQueryPlan', 'SCAN t', 6, 1, 1)",
    )
    .execute(&pool)
    .await
    .expect("a plan");
    let runs: Vec<String> = sqlx::query_scalar("SELECT query FROM history")
        .fetch_all(&pool)
        .await
        .expect("runs");
    let pinned: Vec<i64> = sqlx::query_scalar("SELECT is_pinned FROM plan_snapshots")
        .fetch_all(&pool)
        .await
        .expect("plans");
    assert_eq!((runs, pinned), (vec!["SELECT 1".to_owned()], vec![0]));
}
