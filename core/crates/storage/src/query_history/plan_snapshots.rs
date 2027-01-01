// Saved EXPLAIN plans, beside the history in its database. They never sync.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use sqlx::{AssertSqlSafe, Connection, Row, SqliteConnection};
use uuid::Uuid;

use super::{Bind, CopyDelete, QueryHistory, trim_history_copies};
use crate::connections::ConnectionStore;
use crate::error::StorageError;
use crate::paths::StoragePaths;
use crate::unix_time::{from_unix_millis, to_unix_millis};

/// A larger plan is not kept, so one never crowds out the others.
pub const MAX_PLAN_SNAPSHOT_BYTES: usize = 2_000_000;

/// What the unpinned plans may take together. The oldest go first.
pub const MAX_PLAN_SNAPSHOT_TOTAL_BYTES: i64 = 100_000_000;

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
}

// The unpinned plans and every copy's plan that is unpinned or gone now: the live database says which are pinned.
pub(super) fn clear_from_copies() -> CopyDelete {
    CopyDelete {
        table: "plan_snapshots",
        sql: "DELETE FROM main.plan_snapshots WHERE id NOT IN (SELECT id FROM live.plan_snapshots WHERE is_pinned = 1)"
            .to_owned(),
        binds: Vec::new(),
    }
}

pub(super) fn delete_connection_from_copies(connection: Uuid) -> CopyDelete {
    CopyDelete {
        table: "plan_snapshots",
        sql: "DELETE FROM main.plan_snapshots WHERE connection_id = ?".to_owned(),
        binds: vec![Bind::Text(connection.to_string())],
    }
}

pub(super) fn delete_from_copies(ids: &str) -> CopyDelete {
    CopyDelete {
        table: "plan_snapshots",
        sql: "DELETE FROM main.plan_snapshots WHERE id IN (SELECT value FROM json_each(?))".to_owned(),
        binds: vec![Bind::Text(ids.to_owned())],
    }
}

// What an editor may send around a statement that the plan's text leaves out.
const AROUND_A_STATEMENT: &str = "; \t\r\n";

// The unpinned plans of the statements these entries ran, but of one that another entry still holds. As JSON, for
// `json_each`.
pub(super) async fn plans_of_deleted(
    database: &mut SqliteConnection,
    entries: &[i64],
) -> Result<Option<String>, StorageError> {
    let plans: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, connection_id, trim(subject_sql, ?) FROM plan_snapshots
          WHERE is_pinned = 0
            AND connection_id IN (SELECT connection_id FROM history WHERE id IN (SELECT value FROM json_each(?)))",
    )
    .bind(AROUND_A_STATEMENT)
    .bind(json_list(entries))
    .fetch_all(&mut *database)
    .await?;
    if plans.is_empty() {
        return Ok(None);
    }
    let ran: HashSet<(String, String)> = sqlx::query_as(
        "SELECT connection_id, trim(query, ?) FROM history WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(AROUND_A_STATEMENT)
    .bind(json_list(entries))
    .fetch_all(&mut *database)
    .await?
    .into_iter()
    .collect();
    let mut gone = Vec::new();
    let mut held: HashMap<(String, String), bool> = HashMap::new();
    for (id, connection, sql) in plans {
        let statement = (connection, sql);
        if !ran.contains(&statement) {
            continue;
        }
        let stays = match held.get(&statement) {
            Some(stays) => *stays,
            None => {
                let stays = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM history
                       WHERE connection_id = ? AND trim(query, ?) = ?
                         AND id NOT IN (SELECT value FROM json_each(?)))",
                )
                .bind(&statement.0)
                .bind(AROUND_A_STATEMENT)
                .bind(&statement.1)
                .bind(json_list(entries))
                .fetch_one(&mut *database)
                .await?;
                held.insert(statement, stays);
                stays
            }
        };
        if !stays {
            gone.push(id);
        }
    }
    Ok((!gone.is_empty()).then(|| json_list(&gone)))
}

pub(super) async fn delete_plans(database: &mut SqliteConnection, ids: &str) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM plan_snapshots WHERE id IN (SELECT value FROM json_each(?))")
        .bind(ids)
        .execute(database)
        .await?;
    Ok(())
}

// Ids hold nothing JSON escapes.
fn json_list<T: std::fmt::Debug>(ids: &[T]) -> String {
    format!("{ids:?}")
}

/// The connections this device holds: the library's and every team's. An
/// error where one of them cannot be read, so nobody takes its
/// connections for gone.
pub fn held_connections_blocking(
    paths: &StoragePaths,
    library: &ConnectionStore,
) -> Result<HashSet<Uuid>, StorageError> {
    let mut held = crate::team_library::connection_ids_blocking(paths)?;
    held.extend(
        library
            .list_blocking()?
            .connections
            .iter()
            .map(|connection| connection.id),
    );
    Ok(held)
}

impl QueryHistory {
    pub async fn connections_with_plans(&self) -> Result<Vec<Uuid>, StorageError> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT DISTINCT connection_id FROM plan_snapshots")
            .fetch_all(&self.pool)
            .await?;
        ids.iter()
            .map(|id| {
                Uuid::parse_str(id).map_err(|_| StorageError::Schema("a plan's connection is not a UUID".to_owned()))
            })
            .collect()
    }

    /// Every plan of a connection, pinned ones included, for one that is
    /// no longer on this device: no screen can show them.
    pub async fn delete_plans_for_connection(&self, connection: Uuid) -> Result<(), StorageError> {
        let mut database = self.pool.acquire().await?;
        let mut transaction = database.begin_with(AssertSqlSafe("BEGIN IMMEDIATE")).await?;
        trim_history_copies(&self.files, &[delete_connection_from_copies(connection)]).await?;
        sqlx::query("DELETE FROM plan_snapshots WHERE connection_id = ?")
            .bind(connection.to_string())
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// False, with nothing written, for a plan over [`MAX_PLAN_SNAPSHOT_BYTES`].
    pub async fn record_plan_snapshot(&self, capture: &NewPlanSnapshot) -> Result<bool, StorageError> {
        let byte_count = capture.raw_plan.len();
        if byte_count > MAX_PLAN_SNAPSHOT_BYTES {
            return Ok(false);
        }
        let id = &capture.identity;
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO plan_snapshots (
                id, shape_hash, subject_sql, connection_id, database_name,
                driver_id, schema_name, variant_key, format, raw_plan, byte_count,
                execution_time_us, captured_at, is_pinned
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
        )
        .bind(capture.id.to_string())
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
        .execute(&mut *transaction)
        .await?;
        delete_past(&mut transaction, MAX_PLAN_SNAPSHOT_TOTAL_BYTES).await?;
        transaction.commit().await?;
        Ok(true)
    }

    /// The plans kept of this statement's shape, pinned first, then newest, without their text.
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
              ORDER BY is_pinned DESC, captured_at DESC, id DESC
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

    // Past `cutoff` in milliseconds, then the oldest past `byte_limit`. Pinned plans survive both.
    pub(super) async fn prune_plan_snapshots(&self, cutoff: Option<i64>, byte_limit: i64) -> Result<u64, StorageError> {
        let mut removed = 0;
        if let Some(cutoff) = cutoff {
            removed += sqlx::query("DELETE FROM plan_snapshots WHERE is_pinned = 0 AND captured_at < ?")
                .bind(cutoff)
                .execute(&self.pool)
                .await?
                .rows_affected();
        }
        let mut database = self.pool.acquire().await?;
        removed += delete_past(&mut database, byte_limit).await?;
        Ok(removed)
    }
}

async fn delete_past(database: &mut SqliteConnection, byte_limit: i64) -> Result<u64, StorageError> {
    let deleted = sqlx::query(
        "DELETE FROM plan_snapshots
          WHERE id IN (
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
    .bind(byte_limit)
    .execute(database)
    .await?;
    Ok(deleted.rows_affected())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use sqlx::ConnectOptions;
    use sqlx::sqlite::SqliteConnectOptions;

    use super::*;
    use crate::query_history::{NewEntry, Outcome, RunDetails};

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

    fn capture(identity: &PlanSnapshotIdentity, raw_plan: &str, captured_at: SystemTime) -> NewPlanSnapshot {
        NewPlanSnapshot {
            id: Uuid::new_v4(),
            identity: identity.clone(),
            subject_sql: "SELECT * FROM people WHERE id = 1".to_owned(),
            raw_plan: raw_plan.to_owned(),
            execution_time_us: 1_250,
            captured_at,
        }
    }

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    async fn open(dir: &tempfile::TempDir) -> QueryHistory {
        let paths = crate::paths::StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        QueryHistory::open(&paths).await.unwrap()
    }

    async fn kept(history: &QueryHistory, captures: &[&NewPlanSnapshot]) -> Vec<bool> {
        let mut found = Vec::new();
        for capture in captures {
            found.push(history.plan_snapshot_raw_text(capture.id).await.unwrap().is_some());
        }
        found
    }

    async fn ids_in(copy: &Path) -> Vec<String> {
        let mut database = SqliteConnectOptions::new()
            .filename(copy)
            .read_only(true)
            .connect()
            .await
            .unwrap();
        let ids = sqlx::query_scalar("SELECT id FROM plan_snapshots ORDER BY id")
            .fetch_all(&mut database)
            .await
            .unwrap();
        database.close().await.unwrap();
        ids
    }

    #[tokio::test]
    async fn only_plans_of_the_same_identity_are_listed_pinned_first() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let connection = Uuid::new_v4();
        let base = identity(connection, None, "variant:estimated");
        let (oldest, middle, newest) = (
            capture(&base, "one", at(10)),
            capture(&base, "two", at(20)),
            capture(&base, "three", at(30)),
        );
        for other in [
            capture(&identity(connection, None, "variant:actual"), "other", at(40)),
            capture(&identity(connection, Some("alt"), "variant:estimated"), "other", at(40)),
            capture(&identity(Uuid::new_v4(), None, "variant:estimated"), "other", at(40)),
        ] {
            assert!(history.record_plan_snapshot(&other).await.unwrap());
        }
        for plan in [&oldest, &middle, &newest] {
            assert!(history.record_plan_snapshot(plan).await.unwrap());
        }
        assert!(history.set_plan_snapshot_pinned(oldest.id, true).await.unwrap());

        let ids = |listed: Vec<PlanSnapshotSummary>| listed.iter().map(|plan| plan.id).collect::<Vec<_>>();
        assert_eq!(
            ids(history.plan_snapshots(&base, None, 50).await.unwrap()),
            [oldest.id, newest.id, middle.id]
        );
        assert_eq!(
            ids(history.plan_snapshots(&base, Some(newest.id), 50).await.unwrap()),
            [oldest.id, middle.id]
        );
        assert_eq!(
            ids(history.plan_snapshots(&base, None, 1).await.unwrap()),
            [oldest.id],
            "a pinned plan fell off the end of the list"
        );
        assert_eq!(
            history.plan_snapshot_raw_text(middle.id).await.unwrap().as_deref(),
            Some("two")
        );
    }

    #[tokio::test]
    async fn a_plan_over_the_size_limit_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let base = identity(Uuid::new_v4(), None, "variant:estimated");
        let huge = capture(&base, &"x".repeat(MAX_PLAN_SNAPSHOT_BYTES + 1), at(1));

        assert!(!history.record_plan_snapshot(&huge).await.unwrap());
        assert!(history.plan_snapshots(&base, None, 50).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_prune_drops_old_plans_then_the_oldest_past_the_size_and_keeps_pinned_ones() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let base = identity(Uuid::new_v4(), None, "variant:estimated");
        let plans: Vec<NewPlanSnapshot> = [5, 6, 20, 30]
            .into_iter()
            .map(|seconds| capture(&base, "1234567890", at(seconds)))
            .collect();
        for plan in &plans {
            history.record_plan_snapshot(plan).await.unwrap();
        }
        history.set_plan_snapshot_pinned(plans[0].id, true).await.unwrap();
        let all: Vec<&NewPlanSnapshot> = plans.iter().collect();

        assert_eq!(history.prune_plan_snapshots(Some(10_000), 1_000).await.unwrap(), 1);
        assert_eq!(kept(&history, &all).await, [true, false, true, true]);
        assert_eq!(history.prune_plan_snapshots(None, 10).await.unwrap(), 1);
        assert_eq!(kept(&history, &all).await, [true, false, false, true]);
    }

    #[tokio::test]
    async fn the_historys_age_limit_holds_for_plans_too() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let base = identity(Uuid::new_v4(), None, "variant:estimated");
        let day = Duration::from_secs(24 * 60 * 60);
        let old = capture(&base, "old", SystemTime::now() - day * 40);
        let new = capture(&base, "new", SystemTime::now() - day);
        history.record_plan_snapshot(&old).await.unwrap();
        history.record_plan_snapshot(&new).await.unwrap();

        history.prune(0).await.unwrap();
        assert_eq!(kept(&history, &[&old, &new]).await, [true, true]);
        history.prune(30).await.unwrap();
        assert_eq!(kept(&history, &[&old, &new]).await, [false, true]);
    }

    #[tokio::test]
    async fn clearing_the_history_deletes_plans_but_pinned_ones_here_and_in_the_copies() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let base = identity(Uuid::new_v4(), None, "variant:estimated");
        let (pinned, unpinned_since, plain) = (
            capture(&base, "one", at(10)),
            capture(&base, "two", at(20)),
            capture(&base, "three", at(30)),
        );
        for plan in [&pinned, &unpinned_since, &plain] {
            history.record_plan_snapshot(plan).await.unwrap();
        }
        history.set_plan_snapshot_pinned(pinned.id, true).await.unwrap();
        history.set_plan_snapshot_pinned(unpinned_since.id, true).await.unwrap();
        let copy = crate::upgrade_copies::keep_database(history.pool(), history.path(), 1)
            .await
            .unwrap();
        history
            .set_plan_snapshot_pinned(unpinned_since.id, false)
            .await
            .unwrap();

        history.clear_all().await.unwrap();

        assert_eq!(
            kept(&history, &[&pinned, &unpinned_since, &plain]).await,
            [true, false, false]
        );
        assert_eq!(ids_in(&copy).await, [pinned.id.to_string()]);
    }

    #[tokio::test]
    async fn a_deleted_connections_plans_go_pinned_ones_too_whether_or_not_its_history_does() {
        for history_goes in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let history = open(&dir).await;
            let (gone, other) = (Uuid::new_v4(), Uuid::new_v4());
            let deleted = capture(&identity(gone, None, "variant:estimated"), "one", at(10));
            let stays = capture(&identity(other, None, "variant:estimated"), "two", at(20));
            history.record_plan_snapshot(&deleted).await.unwrap();
            history.record_plan_snapshot(&stays).await.unwrap();
            history.set_plan_snapshot_pinned(deleted.id, true).await.unwrap();
            let copy = crate::upgrade_copies::keep_database(history.pool(), history.path(), 1)
                .await
                .unwrap();

            if history_goes {
                history.delete_for_connection(gone).await.unwrap();
            } else {
                history.delete_plans_for_connection(gone).await.unwrap();
            }

            assert_eq!(kept(&history, &[&deleted, &stays]).await, [false, true]);
            assert_eq!(ids_in(&copy).await, [stays.id.to_string()]);
        }
    }

    fn run(connection: Uuid, query: &str) -> NewEntry {
        NewEntry {
            record_id: Uuid::new_v4(),
            query: query.to_owned(),
            driver_id: "sqlite".to_owned(),
            connection_id: connection,
            connection_name: "shop".to_owned(),
            executed_at: at(10),
            duration_us: Some(1),
            rows_affected: None,
            outcome: Outcome::Success,
            details: RunDetails::default(),
        }
    }

    #[tokio::test]
    async fn deleting_a_run_deletes_its_plans_unless_one_is_pinned_or_another_run_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let connection = Uuid::new_v4();
        let base = identity(connection, None, "variant:estimated");
        let sql = "SELECT * FROM people WHERE id = 1";
        let (plain, pinned) = (capture(&base, "one", at(10)), capture(&base, "two", at(20)));
        let mut other_value = capture(&base, "three", at(30));
        other_value.subject_sql = "SELECT * FROM people WHERE id = 2".to_owned();
        let elsewhere = capture(&identity(Uuid::new_v4(), None, "variant:estimated"), "four", at(40));
        let plans = [&plain, &pinned, &other_value, &elsewhere];
        for plan in plans {
            history.record_plan_snapshot(plan).await.unwrap();
        }
        history.set_plan_snapshot_pinned(pinned.id, true).await.unwrap();
        let first = history.record(run(connection, sql)).await.unwrap();
        let second = history.record(run(connection, &format!("\n{sql};\n"))).await.unwrap();
        let copy = crate::upgrade_copies::keep_database(history.pool(), history.path(), 1)
            .await
            .unwrap();

        history.delete_returning(&[first]).await.unwrap();
        assert_eq!(kept(&history, &plans).await, [true, true, true, true]);
        history.delete_returning(&[second]).await.unwrap();

        assert_eq!(kept(&history, &plans).await, [false, true, true, true]);
        assert!(!ids_in(&copy).await.contains(&plain.id.to_string()));
    }

    #[tokio::test]
    async fn a_save_that_passes_the_limit_drops_the_oldest_unpinned_plans() {
        let dir = tempfile::tempdir().unwrap();
        let history = open(&dir).await;
        let base = identity(Uuid::new_v4(), None, "variant:estimated");
        let plans: Vec<NewPlanSnapshot> = [10, 20, 30].map(|seconds| capture(&base, "plan", at(seconds))).into();
        let all: Vec<&NewPlanSnapshot> = plans.iter().collect();
        for plan in &plans[..2] {
            history.record_plan_snapshot(plan).await.unwrap();
        }
        sqlx::query("UPDATE plan_snapshots SET byte_count = ?")
            .bind(MAX_PLAN_SNAPSHOT_TOTAL_BYTES / 2)
            .execute(history.pool())
            .await
            .unwrap();

        history.record_plan_snapshot(&plans[2]).await.unwrap();

        assert_eq!(kept(&history, &all).await, [false, true, true]);
    }
}
