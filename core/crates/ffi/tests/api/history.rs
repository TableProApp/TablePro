use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseSession, FileOpenRequest, HistoryOutcomeTag, HistoryRun, HostConfig, HostSecretError, HostSecrets,
    ProfileKindTag, SecretDeletionTag, SecretItemTag, SecretKindTag,
};

fn shown(text: impl Into<String>, connection: Option<String>) -> tablepro_ffi::HistoryFilterArg {
    tablepro_ffi::HistoryFilterArg {
        text: text.into(),
        connection_ids: connection.map(|id| vec![id]),
        project_id: None,
        sources: None,
        status: tablepro_ffi::HistoryStatusTag::Any,
        executed_after_ms: None,
        executed_before_ms: None,
    }
}

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

fn started(storage: Option<&Path>) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: storage.map(|dir| dir.display().to_string()),
        },
        Box::new(NoSecrets),
    )
    .unwrap()
}

async fn open(core: &Core, path: &Path) -> Arc<DatabaseSession> {
    let request = FileOpenRequest {
        path: path.display().to_string(),
        driver_id: None,
        read_only: false,
        create: true,
        key: None,
    };
    core.open_file(request, None).await.unwrap()
}

// Whole seconds, which is what the store keeps.
fn ran(sql: &str, at_secs: i64) -> HistoryRun {
    HistoryRun {
        sql: sql.to_owned(),
        executed_at_ms: at_secs * 1_000,
        duration_us: Some(12),
        rows_affected: Some(3),
        outcome: HistoryOutcomeTag::Succeeded,
        details: Default::default(),
    }
}

#[tokio::test]
async fn a_recorded_run_is_found_by_its_words() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();

    let kept = history
        .record(session.clone(), ran("SELECT name FROM people", 1_700_000_000))
        .await
        .unwrap()
        .unwrap();
    let failed = HistoryRun {
        outcome: HistoryOutcomeTag::Failed {
            message: "no such column: nope".to_owned(),
        },
        ..ran("SELECT nope FROM people", 1_700_000_001)
    };
    let refused = history.record(session.clone(), failed).await.unwrap().unwrap();
    let named = history
        .search(shown("name people".to_owned(), None), None, 50)
        .await
        .unwrap();
    let both = history
        .search(shown("PEOPLE".to_owned(), None), None, 50)
        .await
        .unwrap();

    let [entry] = named.entries.as_slice() else {
        panic!("{:?}", named.entries)
    };
    assert_eq!(entry.id, kept);
    assert_eq!(entry.sql, "SELECT name FROM people");
    assert_eq!(entry.connection_id, Some(session.id()));
    assert_eq!(entry.connection_name, session.name());
    assert_eq!(entry.driver_id, "sqlite");
    assert_eq!(entry.executed_at_ms, 1_700_000_000_000);
    assert_eq!((entry.duration_us, entry.rows_affected), (Some(12), Some(3)));
    assert_eq!(entry.outcome, HistoryOutcomeTag::Succeeded);
    assert!(!entry.pinned);
    assert_eq!(named.next, None);
    let ids: Vec<i64> = both.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [refused, kept], "newest first");
    assert_eq!(
        both.entries[0].outcome,
        HistoryOutcomeTag::Failed {
            message: "no such column: nope".to_owned()
        }
    );
}

// The database syncs with the run, so another device shows where it ran.
#[tokio::test]
async fn a_recorded_run_keeps_the_database_the_app_named() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("shop.sqlite")).await;
    let history = core.history().await.unwrap();
    let named = HistoryRun {
        details: tablepro_ffi::HistoryRunDetails {
            database: Some("main".to_owned()),
            ..Default::default()
        },
        ..ran("SELECT 1", 1_700_000_000)
    };

    history.record(session.clone(), named).await.unwrap().unwrap();
    history
        .record(session.clone(), ran("SELECT 2", 1_700_000_001))
        .await
        .unwrap()
        .unwrap();
    let found = history.search(shown("", None), None, 50).await.unwrap();

    let databases: Vec<Option<&str>> = found
        .entries
        .iter()
        .map(|entry| entry.details.database.as_deref())
        .collect();
    assert_eq!(databases, [None, Some("main")]);
}

#[tokio::test]
async fn a_search_keeps_to_the_connection_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let first = open(&core, &dir.path().join("first.sqlite")).await;
    let second = open(&core, &dir.path().join("second.sqlite")).await;
    let history = core.history().await.unwrap();

    let mine = history
        .record(first.clone(), ran("SELECT 1", 1_700_000_000))
        .await
        .unwrap()
        .unwrap();
    history
        .record(second.clone(), ran("SELECT 2", 1_700_000_001))
        .await
        .unwrap()
        .unwrap();
    let only_first = history
        .search(shown(String::new(), Some(first.id())), None, 50)
        .await
        .unwrap();
    let every = history.search(shown(String::new(), None), None, 50).await.unwrap();

    let ids: Vec<i64> = only_first.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [mine]);
    assert_eq!(every.entries.len(), 2);
}

#[tokio::test]
async fn pages_follow_the_cursor_and_show_no_run_twice() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let mut ids = Vec::new();
    for (index, at) in [1_700_000_001, 1_700_000_002, 1_700_000_003].into_iter().enumerate() {
        let sql = format!("SELECT {index}");
        ids.push(history.record(session.clone(), ran(&sql, at)).await.unwrap().unwrap());
    }

    let first = history.search(shown(String::new(), None), None, 2).await.unwrap();
    let second = history.search(shown(String::new(), None), first.next, 2).await.unwrap();

    let shown: Vec<i64> = first.entries.iter().map(|entry| entry.id).collect();
    let rest: Vec<i64> = second.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(shown, [ids[2], ids[1]]);
    assert!(first.next.is_some());
    assert_eq!(rest, [ids[0]]);
    assert_eq!(second.next, None);
}

#[tokio::test]
async fn a_deleted_run_is_gone_and_clear_removes_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let gone = history
        .record(session.clone(), ran("SELECT 1", 1_700_000_000))
        .await
        .unwrap()
        .unwrap();
    let left = history
        .record(session.clone(), ran("SELECT 2", 1_700_000_001))
        .await
        .unwrap()
        .unwrap();

    history.delete(vec![gone]).await.unwrap();
    let after_delete = history.search(shown(String::new(), None), None, 50).await.unwrap();
    history.clear().await.unwrap();
    let after_clear = history.search(shown(String::new(), None), None, 50).await.unwrap();

    let ids: Vec<i64> = after_delete.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [left]);
    assert!(after_clear.entries.is_empty());
}

#[tokio::test]
async fn a_prune_drops_runs_past_the_age_kept_then_the_oldest_past_the_count_kept() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let now = i64::try_from(now).unwrap();
    let day = 86_400;
    let mut ids = Vec::new();
    for (sql, at) in [
        ("SELECT 'ancient'", now - 400 * day),
        ("SELECT 'old'", now - 3 * day),
        ("SELECT 'recent'", now - day),
        ("SELECT 'newest'", now),
    ] {
        ids.push(history.record(session.clone(), ran(sql, at)).await.unwrap().unwrap());
    }

    let aged = history.prune(365, 0).await.unwrap();
    let after_age = history.search(shown(String::new(), None), None, 50).await.unwrap();
    let capped = history.prune(0, 2).await.unwrap();
    let after_cap = history.search(shown(String::new(), None), None, 50).await.unwrap();

    assert_eq!(aged, 1);
    let kept: Vec<i64> = after_age.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(kept, [ids[3], ids[2], ids[1]]);
    assert_eq!(capped, 1);
    let kept: Vec<i64> = after_cap.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(kept, [ids[3], ids[2]], "the newest two stay");
}

// SQLite withholds a statement that sets an encryption key, and text whose quote never closes.
#[tokio::test]
async fn a_statement_the_engine_withholds_is_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();

    let key = history
        .record(session.clone(), ran("PRAGMA key = 'hunter2'", 1_700_000_000))
        .await
        .unwrap();
    let unclosed = history
        .record(session.clone(), ran("SELECT 'hunter2", 1_700_000_001))
        .await
        .unwrap();
    let stored = history.search(shown(String::new(), None), None, 50).await.unwrap();

    assert_eq!((key, unclosed), (None, None));
    assert!(stored.entries.is_empty(), "{:?}", stored.entries);
}

#[tokio::test]
async fn a_session_that_ended_records_what_it_ran_and_still_withholds_a_password() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    session.close().await.unwrap();

    let kept = history
        .record(session.clone(), ran("DELETE FROM people", 1_700_000_000))
        .await
        .unwrap();
    let secret = history
        .record(session.clone(), ran("ATTACH 'x.db' AS x KEY 's3cret'", 1_700_000_001))
        .await
        .unwrap();

    assert!(kept.is_some());
    assert_eq!(secret, None);
    let found = history.search(shown("people", None), None, 10).await.unwrap().entries;
    assert_eq!(found[0].connection_name, session.name());
}

#[tokio::test]
async fn every_caller_shares_one_store_and_a_core_without_storage_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));

    let first = core.history().await.unwrap();
    let again = core.history().await.unwrap();
    let error = started(None).history().await.unwrap_err();

    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(error.code(), "ffi.no_storage");
}

// A file session is no saved connection, so only the one named reads; the library holds none.
#[tokio::test]
async fn past_queries_are_the_editors_successes_one_row_per_statement_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let typed = |sql: &str, at: i64| HistoryRun {
        details: tablepro_ffi::HistoryRunDetails {
            source: Some(tablepro_ffi::HistorySourceTag::Editor),
            ..Default::default()
        },
        ..ran(sql, at)
    };
    for run in [
        typed("SELECT 1", 1_700_000_000),
        typed("  SELECT 1\n", 1_700_000_001),
        typed("\n\nSELECT name\nFROM people", 1_700_000_002),
        HistoryRun {
            outcome: HistoryOutcomeTag::Failed {
                message: "no such table".to_owned(),
            },
            ..typed("SELECT * FROM nope", 1_700_000_003)
        },
        ran("SELECT browsed", 1_700_000_004),
    ] {
        history.record(session.clone(), run).await.unwrap();
    }

    let found = history.past_queries(Some(session.id()), None, 50).await.unwrap();

    let names: Vec<&str> = found.iter().map(|past| past.name.as_str()).collect();
    assert_eq!(names, ["SELECT name", "SELECT 1"]);
    assert_eq!(found[1].executed_at_ms, 1_700_000_001_000);
    assert_eq!(found[0].head, "SELECT name\nFROM people");
    let whole = history.statement(found[0].id).await.unwrap();
    assert_eq!(whole.as_deref(), Some("\n\nSELECT name\nFROM people"));
    assert!(found.iter().all(|past| past.connection_id == session.id()));
    assert!(history.past_queries(None, None, 50).await.unwrap().is_empty());
}

fn plan_of(sql: &str, raw_plan: &str, at_secs: i64) -> tablepro_ffi::PlanSnapshotArg {
    tablepro_ffi::PlanSnapshotArg {
        subject_sql: sql.to_owned(),
        database_name: "app.sqlite".to_owned(),
        schema_name: None,
        variant_id: "estimated".to_owned(),
        format: "sqliteQueryPlan".to_owned(),
        raw_plan: raw_plan.to_owned(),
        execution_time_us: 1_500,
        captured_at_ms: at_secs * 1_000,
    }
}

fn plans_like(sql: &str, excluding_id: Option<String>) -> tablepro_ffi::PlanSnapshotQueryArg {
    tablepro_ffi::PlanSnapshotQueryArg {
        subject_sql: sql.to_owned(),
        database_name: "app.sqlite".to_owned(),
        schema_name: None,
        variant_id: "estimated".to_owned(),
        format: "sqliteQueryPlan".to_owned(),
        excluding_id,
    }
}

#[tokio::test]
async fn a_plan_finds_the_earlier_ones_of_its_shape_and_keeps_every_line() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let scans = "2\t0\t0\tSCAN people\n5\t0\t0\tSCAN orders";
    let first = plan_of("SELECT * FROM people, orders WHERE id = 1", scans, 1_700_000_000);
    let second = plan_of(
        "select * from people, orders where id = 99",
        "2\t0\t0\tSCAN people",
        1_700_000_001,
    );

    let first = history
        .record_plan_snapshot(session.clone(), first)
        .await
        .unwrap()
        .unwrap();
    let second = history
        .record_plan_snapshot(session.clone(), second)
        .await
        .unwrap()
        .unwrap();

    let same = plans_like("SELECT * FROM people, orders WHERE id = 42", Some(second));
    let listed = history.plan_snapshots(session.clone(), same, 50).await.unwrap();
    assert_eq!(
        listed.iter().map(|plan| plan.id.clone()).collect::<Vec<_>>(),
        [first.clone()]
    );
    assert_eq!(
        history.plan_snapshot_raw_text(first).await.unwrap().as_deref(),
        Some(scans)
    );
    let other = plans_like("SELECT * FROM people", None);
    assert!(history.plan_snapshots(session, other, 50).await.unwrap().is_empty());
}

// What the history withholds stays out of the plans too, whether the statement or only its plan names it.
#[tokio::test]
async fn a_plan_that_can_hold_a_secret_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(Some(dir.path()));
    let session = open(&core, &dir.path().join("app.sqlite")).await;
    let history = core.history().await.unwrap();
    let secret = "ATTACH DATABASE 'x' AS other KEY 'sesame'";

    for refused in [
        plan_of(secret, "2\t0\t0\tSCAN people", 1_700_000_000),
        plan_of(
            "SELECT * FROM people",
            &format!("SCAN people\n\"Filter\": \"{secret}\""),
            1_700_000_000,
        ),
    ] {
        assert_eq!(
            history.record_plan_snapshot(session.clone(), refused).await.unwrap(),
            None
        );
    }

    let listed = history
        .plan_snapshots(session, plans_like("SELECT * FROM people", None), 50)
        .await
        .unwrap();
    assert!(listed.is_empty());
}
