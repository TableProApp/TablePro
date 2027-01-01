//! Saved EXPLAIN plans for Compare mode (ROADMAP S-17).
//!
//! Snapshots live beside query history in the same SQLite database, never sync,
//! and reference `history(id) ON DELETE SET NULL` so pruning or clearing history
//! never deletes a pinned baseline.

use std::time::SystemTime;

use sqlx::Row;
use uuid::Uuid;

use super::QueryHistory;
use crate::error::StorageError;
use crate::unix_time::{from_unix_millis, to_unix_millis};

/// Single plans larger than 2 MB are skipped rather than crowding out every other plan.
pub const MAX_PLAN_SNAPSHOT_BYTES: usize = 2_000_000;

/// Ceiling on unpinned snapshots, enforced separately from writes.
pub const MAX_PLAN_SNAPSHOT_TOTAL_BYTES: i64 = 100_000_000;

/// Hard upper bound on a baseline picker list.
pub const MAX_PLAN_SNAPSHOT_LIST_LEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSnapshotScope {
    pub connection_id: Uuid,
    pub driver_id: String,
    pub database_name: String,
    pub schema_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSnapshotIdentity {
    pub shape_hash: i64,
    pub scope: PlanSnapshotScope,
    pub variant_key: String,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSnapshotSummary {
    pub id: Uuid,
    pub subject_sql: String,
    pub execution_time_us: i64,
    pub captured_at: SystemTime,
    pub is_pinned: bool,
    pub byte_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPlanSnapshot {
    pub id: Uuid,
    pub identity: PlanSnapshotIdentity,
    pub subject_sql: String,
    pub raw_plan: String,
    pub execution_time_us: i64,
    pub captured_at: SystemTime,
    pub history_id: Option<i64>,
}

impl QueryHistory {
    /// Save one EXPLAIN snapshot. Returns `Ok(false)` without writing when the plan
    /// exceeds [`MAX_PLAN_SNAPSHOT_BYTES`].
    pub async fn record_plan_snapshot(&self, capture: &NewPlanSnapshot) -> Result<bool, StorageError> {
        let byte_count = capture.raw_plan.len();
        if byte_count > MAX_PLAN_SNAPSHOT_BYTES {
            return Ok(false);
        }
        let id = &capture.identity;
        sqlx::query(
            "INSERT INTO plan_snapshots (
                id, history_id, shape_hash, subject_sql, connection_id, database_name,
                driver_id, schema_name, variant_key, format, raw_plan, byte_count,
                execution_time_us, captured_at, is_pinned
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
        )
        .bind(capture.id.to_string())
        .bind(capture.history_id)
        .bind(id.shape_hash)
        .bind(&capture.subject_sql)
        .bind(id.scope.connection_id.to_string())
        .bind(&id.scope.database_name)
        .bind(&id.scope.driver_id)
        .bind(id.scope.schema_name.as_deref())
        .bind(&id.variant_key)
        .bind(&id.format)
        .bind(&capture.raw_plan)
        .bind(i64::try_from(byte_count).unwrap_or(i64::MAX))
        .bind(capture.execution_time_us)
        .bind(to_unix_millis(capture.captured_at))
        .execute(&self.pool)
        .await?;
        Ok(true)
    }

    /// Earlier snapshots of the same shape, connection, database, schema, variant, and format,
    /// newest first. Does not load `raw_plan`.
    pub async fn plan_snapshots(
        &self,
        identity: &PlanSnapshotIdentity,
        excluding_id: Option<Uuid>,
        limit: usize,
    ) -> Result<Vec<PlanSnapshotSummary>, StorageError> {
        let bounded = i64::try_from(limit.min(MAX_PLAN_SNAPSHOT_LIST_LEN)).unwrap_or(0);
        if bounded == 0 {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT id, subject_sql, execution_time_us, captured_at, is_pinned, byte_count
               FROM plan_snapshots
              WHERE shape_hash = ?
                AND connection_id = ?
                AND database_name = ?
                AND driver_id = ?
                AND variant_key = ?
                AND format = ?
                AND ((? IS NULL AND schema_name IS NULL) OR schema_name = ?)
                AND (? IS NULL OR id <> ?)
              ORDER BY captured_at DESC, id DESC
              LIMIT ?",
        )
        .bind(identity.shape_hash)
        .bind(identity.scope.connection_id.to_string())
        .bind(&identity.scope.database_name)
        .bind(&identity.scope.driver_id)
        .bind(&identity.variant_key)
        .bind(&identity.format)
        .bind(identity.scope.schema_name.as_deref())
        .bind(identity.scope.schema_name.as_deref())
        .bind(excluding_id.map(|id| id.to_string()))
        .bind(excluding_id.map(|id| id.to_string()))
        .bind(bounded)
        .fetch_all(&self.pool)
        .await?;

        let mut summaries = Vec::with_capacity(rows.len());
        for row in rows {
            let id_raw: String = row.try_get(0)?;
            let Ok(id) = Uuid::parse_str(&id_raw) else {
                continue;
            };
            summaries.push(PlanSnapshotSummary {
                id,
                subject_sql: row.try_get(1)?,
                execution_time_us: row.try_get(2)?,
                captured_at: from_unix_millis(row.try_get(3)?),
                is_pinned: row.try_get::<i64, _>(4)? != 0,
                byte_count: usize::try_from(row.try_get::<i64, _>(5)?.max(0)).unwrap_or(0),
            });
        }
        Ok(summaries)
    }

    pub async fn plan_snapshot_raw_text(&self, id: Uuid) -> Result<Option<String>, StorageError> {
        let row = sqlx::query("SELECT raw_plan FROM plan_snapshots WHERE id = ? LIMIT 1")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(row) => Ok(Some(row.try_get(0)?)),
            None => Ok(None),
        }
    }

    pub async fn set_plan_snapshot_pinned(&self, id: Uuid, is_pinned: bool) -> Result<bool, StorageError> {
        let done = sqlx::query("UPDATE plan_snapshots SET is_pinned = ? WHERE id = ?")
            .bind(i64::from(is_pinned))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn delete_plan_snapshot(&self, id: Uuid) -> Result<bool, StorageError> {
        let done = sqlx::query("DELETE FROM plan_snapshots WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Delete oldest unpinned snapshots whose cumulative size exceeds `byte_limit`.
    /// Pinned snapshots are never removed.
    pub async fn prune_plan_snapshots(&self, byte_limit: i64) -> Result<u64, StorageError> {
        let limit = byte_limit.max(0);
        let total: i64 =
            sqlx::query_scalar("SELECT COALESCE(SUM(byte_count), 0) FROM plan_snapshots WHERE is_pinned = 0")
                .fetch_one(&self.pool)
                .await?;
        if total <= limit {
            return Ok(0);
        }
        let done = sqlx::query(
            "DELETE FROM plan_snapshots
              WHERE is_pinned = 0
                AND id IN (
                    SELECT id FROM (
                        SELECT id,
                               SUM(byte_count) OVER (
                                   ORDER BY captured_at DESC, id DESC
                                   ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
                               ) AS retained
                          FROM plan_snapshots
                         WHERE is_pinned = 0
                    )
                    WHERE retained > ?
                )",
        )
        .bind(limit)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::query_history::{NewEntry, Outcome};

    fn identity(connection_id: Uuid, schema_name: Option<&str>, variant_key: &str) -> PlanSnapshotIdentity {
        PlanSnapshotIdentity {
            shape_hash: 42,
            scope: PlanSnapshotScope {
                connection_id,
                driver_id: "sqlite".to_owned(),
                database_name: "shop.db".to_owned(),
                schema_name: schema_name.map(str::to_owned),
            },
            variant_key: variant_key.to_owned(),
            format: "sqliteQueryPlan".to_owned(),
        }
    }

    fn capture(id: PlanSnapshotIdentity, raw_plan: &str, secs: u64, history_id: Option<i64>) -> NewPlanSnapshot {
        NewPlanSnapshot {
            id: Uuid::new_v4(),
            identity: id,
            subject_sql: "SELECT * FROM people WHERE id = 1".to_owned(),
            raw_plan: raw_plan.to_owned(),
            execution_time_us: 1_250,
            captured_at: SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
            history_id,
        }
    }

    fn open_history(dir: &tempfile::TempDir) -> crate::paths::StoragePaths {
        crate::paths::StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro")
    }

    #[tokio::test]
    async fn snapshots_filter_by_identity_pin_and_survive_history_clear() {
        let dir = tempfile::tempdir().unwrap();
        let history = QueryHistory::open(&open_history(&dir)).await.unwrap();
        let conn = Uuid::new_v4();
        let entry = history
            .record(NewEntry {
                record_id: Uuid::new_v4(),
                query: "EXPLAIN SELECT * FROM people".to_owned(),
                driver_id: "sqlite".to_owned(),
                connection_id: conn,
                connection_name: "Shop".to_owned(),
                executed_at: SystemTime::UNIX_EPOCH + Duration::from_secs(10),
                duration_us: Some(1_000),
                rows_affected: None,
                outcome: Outcome::Success,
                details: Default::default(),
            })
            .await
            .unwrap();

        let base = identity(conn, None, "variant:estimated");
        let first = capture(base.clone(), "plan-one", 10, Some(entry));
        let mut second = capture(base.clone(), "plan-two", 10, None);
        second.captured_at = SystemTime::UNIX_EPOCH + Duration::from_millis(10_500);
        let other_variant = capture(identity(conn, None, "variant:actual"), "plan-other", 30, None);
        let other_schema = capture(identity(conn, Some("alt"), "variant:estimated"), "plan-alt", 40, None);

        assert!(history.record_plan_snapshot(&first).await.unwrap());
        assert!(history.record_plan_snapshot(&second).await.unwrap());
        assert!(history.record_plan_snapshot(&other_variant).await.unwrap());
        assert!(history.record_plan_snapshot(&other_schema).await.unwrap());

        let list = history.plan_snapshots(&base, Some(second.id), 50).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, first.id);
        assert_eq!(
            history.plan_snapshot_raw_text(first.id).await.unwrap().as_deref(),
            Some("plan-one")
        );

        assert!(history.set_plan_snapshot_pinned(first.id, true).await.unwrap());
        history.clear_all().await.unwrap();
        let history_id: Option<i64> = sqlx::query_scalar("SELECT history_id FROM plan_snapshots WHERE id = ?")
            .bind(first.id.to_string())
            .fetch_one(&history.pool)
            .await
            .unwrap();
        assert_eq!(history_id, None);
        assert_eq!(
            history.plan_snapshot_raw_text(first.id).await.unwrap().as_deref(),
            Some("plan-one")
        );
    }

    #[tokio::test]
    async fn oversize_plan_is_skipped_and_prune_keeps_pinned() {
        let dir = tempfile::tempdir().unwrap();
        let history = QueryHistory::open(&open_history(&dir)).await.unwrap();
        let id = identity(Uuid::new_v4(), None, "variant:estimated");

        let huge = capture(id.clone(), &"x".repeat(MAX_PLAN_SNAPSHOT_BYTES + 1), 1, None);
        assert!(!history.record_plan_snapshot(&huge).await.unwrap());

        let old_pinned = capture(id.clone(), "1234567890", 10, None);
        let old_unpinned = capture(id.clone(), "1234567890", 20, None);
        let new_unpinned = capture(id.clone(), "1234567890", 30, None);
        history.record_plan_snapshot(&old_pinned).await.unwrap();
        history.record_plan_snapshot(&old_unpinned).await.unwrap();
        history.record_plan_snapshot(&new_unpinned).await.unwrap();
        history.set_plan_snapshot_pinned(old_pinned.id, true).await.unwrap();

        let deleted = history.prune_plan_snapshots(10).await.unwrap();
        assert_eq!(deleted, 1);
        assert!(history.plan_snapshot_raw_text(old_pinned.id).await.unwrap().is_some());
        assert!(history.plan_snapshot_raw_text(old_unpinned.id).await.unwrap().is_none());
        assert!(history.plan_snapshot_raw_text(new_unpinned.id).await.unwrap().is_some());
    }
}
