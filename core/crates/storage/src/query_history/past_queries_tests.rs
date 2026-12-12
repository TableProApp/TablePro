use std::time::{Duration, SystemTime};

use uuid::Uuid;

use super::super::{NewEntry, Outcome, RunDetails, RunSource};
use super::*;
use crate::paths::StoragePaths;

fn run(query: &str, connection: Uuid, at: u64, outcome: Outcome, source: Option<RunSource>) -> NewEntry {
    NewEntry {
        record_id: Uuid::new_v4(),
        query: query.to_owned(),
        driver_id: "postgresql".to_owned(),
        connection_id: connection,
        connection_name: "shop".to_owned(),
        executed_at: SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + at),
        duration_us: Some(40),
        rows_affected: None,
        outcome,
        details: RunDetails {
            database: Some("sales".to_owned()),
            source,
            ..RunDetails::default()
        },
    }
}

fn typed(query: &str, connection: Uuid, at: u64) -> NewEntry {
    run(query, connection, at, Outcome::Success, Some(RunSource::Editor))
}

async fn store(root: &tempfile::TempDir) -> QueryHistory {
    let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
    QueryHistory::open(&paths).await.expect("open")
}

fn names(found: &[PastQuery]) -> Vec<&str> {
    found.iter().map(|past| past.name.as_str()).collect()
}

#[tokio::test]
async fn only_succeeded_runs_typed_into_the_editor_or_explain_are_listed_newest_first() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    history.record(typed("SELECT 1", connection, 1)).await.expect("record");
    for (at, outcome) in [(2, Outcome::Error("syntax".into())), (3, Outcome::Cancelled)] {
        history
            .record(run("SELECT 2", connection, at, outcome, Some(RunSource::Editor)))
            .await
            .expect("record");
    }
    for (at, source) in [
        (4, RunSource::TableBrowse),
        (5, RunSource::RowEdit),
        (6, RunSource::Mcp),
    ] {
        history
            .record(run("SELECT 3", connection, at, Outcome::Success, Some(source)))
            .await
            .expect("record");
    }
    history
        .record(run("SELECT 4", connection, 7, Outcome::Success, None))
        .await
        .expect("record");
    history
        .record(run(
            "SELECT 5",
            connection,
            8,
            Outcome::Success,
            Some(RunSource::Explain),
        ))
        .await
        .expect("record");
    history
        .record(typed("SELECT 6", Uuid::new_v4(), 9))
        .await
        .expect("record");

    let found = history.past_queries(&[connection], 100).await.expect("past");

    assert_eq!(names(&found), ["SELECT 5", "SELECT 1"]);
    assert!(found.iter().all(|past| past.connection_id == connection));
    assert_eq!(found[0].database.as_deref(), Some("sales"));
}

#[tokio::test]
async fn a_statement_run_again_is_one_row_with_its_newest_run_and_one_key() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    let first = history.record(typed("SELECT 42", connection, 1)).await.expect("record");
    let second = history
        .record(typed("  SELECT 42\n", connection, 2))
        .await
        .expect("record");

    let found = history.past_queries(&[connection], 100).await.expect("past");

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, second);
    assert_ne!(found[0].id, first);
    assert!(found[0].key.starts_with("history:"));
    let other = history.past_queries(&[connection], 100).await.expect("past");
    assert_eq!(other[0].key, found[0].key);
}

#[tokio::test]
async fn the_name_is_the_first_line_with_text_cut_short() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    let sql = format!("\n\n  SELECT {}\nFROM orders;", "x".repeat(200));
    history.record(typed(&sql, connection, 1)).await.expect("record");

    let found = history.past_queries(&[connection], 100).await.expect("past");

    assert_eq!(found[0].name.chars().count(), PAST_QUERY_NAME_CHARS);
    assert!(found[0].name.starts_with("SELECT xx"));
    assert!(found[0].head.ends_with("FROM orders;"));
    assert_eq!(history.statement(found[0].id).await.expect("statement"), Some(sql));
}

#[tokio::test]
async fn a_long_script_lists_its_head_and_opens_whole() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    let script = format!("SELECT 1;\n{}", "-- filler\n".repeat(1_000));
    let id = history.record(typed(&script, connection, 1)).await.expect("record");

    let found = history.past_queries(&[connection], 100).await.expect("past");
    history.delete_returning(&[id]).await.expect("delete");

    assert_eq!(found[0].head.chars().count(), PAST_QUERY_HEAD_CHARS);
    assert_eq!(history.statement(id).await.expect("statement"), None);
}

#[tokio::test]
async fn connections_are_read_apart_and_interleaved_under_the_limit() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let busy = Uuid::new_v4();
    let quiet = Uuid::new_v4();
    for at in 0..10 {
        history
            .record(typed(&format!("SELECT {at}"), busy, 100 + at))
            .await
            .expect("record");
    }
    history.record(typed("SELECT quiet", quiet, 1)).await.expect("record");

    let found = history.past_queries(&[busy, quiet, busy], 4).await.expect("past");

    assert_eq!(names(&found), ["SELECT 9", "SELECT 8", "SELECT 7", "SELECT quiet"]);
}

#[tokio::test]
async fn one_statement_on_two_connections_is_a_row_on_each() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    history.record(typed("SELECT 1", first, 1)).await.expect("record");
    history.record(typed("SELECT 1", second, 2)).await.expect("record");

    let found = history.past_queries(&[first, second], 100).await.expect("past");

    let connections: Vec<Uuid> = found.iter().map(|past| past.connection_id).collect();
    assert_eq!(connections, [second, first]);
    assert_eq!(found[0].key, found[1].key);
    assert!(history.past_queries(&[], 100).await.expect("past").is_empty());
}

#[tokio::test]
async fn app_made_runs_past_the_first_page_do_not_hide_older_typed_ones() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    history
        .record(typed("SELECT typed", connection, 1))
        .await
        .expect("record");
    for at in 0..5 {
        history
            .record(run(
                &format!("SELECT * FROM t{at}"),
                connection,
                10 + at,
                Outcome::Success,
                Some(RunSource::TableBrowse),
            ))
            .await
            .expect("record");
    }

    let found = history.past_queries(&[connection], 2).await.expect("past");

    assert_eq!(names(&found), ["SELECT typed"]);
}

#[tokio::test]
async fn a_pinned_older_run_does_not_stand_for_the_statement_run_since() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    let pinned = history.record(typed("SELECT 42", connection, 1)).await.expect("record");
    history.set_pinned(pinned, true).await.expect("pin");
    let mut elsewhere = typed("SELECT 42", connection, 2);
    elsewhere.details.database = Some("archive".to_owned());
    let newest = history.record(elsewhere).await.expect("record");

    let found = history.past_queries(&[connection], 100).await.expect("past");

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, newest);
    assert_eq!(found[0].database.as_deref(), Some("archive"));
}

#[tokio::test]
async fn repeats_filling_a_page_do_not_hide_the_statements_before_them() {
    let root = tempfile::tempdir().expect("tempdir");
    let history = store(&root).await;
    let connection = Uuid::new_v4();
    history
        .record(typed("SELECT older", connection, 1))
        .await
        .expect("record");
    for at in 0..60 {
        history
            .record(typed("SELECT again", connection, 10 + at))
            .await
            .expect("record");
    }

    let found = history.past_queries(&[connection], 2).await.expect("past");

    assert_eq!(names(&found), ["SELECT again", "SELECT older"]);
}
