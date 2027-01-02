use std::time::Duration;

use tablepro_core::column::{
    ColumnDefault, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TextLength,
};
use tablepro_core::{DriverError, LivenessPolicy, Value};
use tablepro_test_support::{ConnectionScript, FakeConnection, FakeReply};
use tokio::time::Instant;

use super::*;
use crate::SessionDeps;
use crate::fakes::{FakeConnector, FakeCredentialSource};
use crate::operation::DefaultDeadlines;
use crate::test_support::paused_tasks;

fn column(name: &str, kind: ColumnKind) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType {
            name: "t".to_owned(),
            kind,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

fn number(name: &str) -> ColumnInfo {
    column(
        name,
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }),
    )
}

fn text(name: &str) -> ColumnInfo {
    column(
        name,
        ColumnKind::Text {
            length: TextLength::Unbounded,
        },
    )
}

fn found(rows: Vec<Vec<Value>>) -> FakeReply<QueryResult> {
    let columns = vec![
        ResultColumn::new("id", number("id").column_type),
        ResultColumn::new("name", text("name").column_type),
    ];
    FakeReply::ok(QueryResult::new(columns, rows))
}

fn row(id: i64, name: &str) -> Vec<Value> {
    vec![Value::Int(id), Value::Text(name.to_owned())]
}

fn users(rows: Vec<Vec<Value>>) -> ConnectionScript {
    let mut script = ConnectionScript::default();
    script
        .fetch_columns
        .always(FakeReply::ok(vec![number("id"), text("name"), number("age")]));
    script.query_bound.always(found(rows));
    script
}

fn start(script: ConnectionScript) -> (Arc<Session>, Arc<FakeConnection>) {
    let (pending, connection) = FakeConnector::pending_session(FakeConnector::request().unwrap(), script);
    let session = Session::start(
        pending,
        SessionDeps {
            connector: Arc::new(FakeConnector::new([])),
            credentials: Arc::new(FakeCredentialSource::new()),
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: paused_tasks(),
            prompter: None,
        },
    );
    (session, connection)
}

fn lookup(key: &str, term: &str) -> ReferenceLookup {
    ReferenceLookup {
        table: TableRef::new(Some("app".to_owned()), "users"),
        key: key.to_owned(),
        term: term.to_owned(),
        labels: None,
    }
}

async fn read(session: &Session, lookup: &ReferenceLookup) -> Result<ReferenceMatches, ReferenceLookupError> {
    look_up_references(session, lookup, &CancellationToken::new()).await
}

fn column_reads(connection: &FakeConnection) -> usize {
    connection.observed_sql("fetch_columns").len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rows_come_back_with_a_key_an_edit_takes_and_their_label() {
    let (session, _) = start(users(vec![row(1, "Ada"), vec![Value::Int(2), Value::Null]]));

    let found = read(&session, &lookup("id", "")).await.unwrap();

    assert_eq!(
        found.rows,
        [
            ReferenceMatch {
                key: "1".to_owned(),
                value: Value::Int(1),
                labels: vec![Some("Ada".to_owned())],
            },
            ReferenceMatch {
                key: "2".to_owned(),
                value: Value::Int(2),
                labels: vec![None],
            },
        ]
    );
    assert_eq!(found.labels, ["name"]);
    assert_eq!(
        found
            .columns
            .iter()
            .map(|column| (column.name.as_str(), column.searchable))
            .collect::<Vec<_>>(),
        [("name", true), ("age", false)]
    );
    assert!(found.term_searched && !found.has_more && found.typed_key.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_search_reads_no_columns_again() {
    let (session, connection) = start(users(vec![row(1, "Ada")]));

    read(&session, &lookup("id", "")).await.unwrap();
    read(&session, &lookup("id", "ada")).await.unwrap();

    assert_eq!(column_reads(&connection), 1);
    assert_eq!(connection.observed_sql("query_bound").len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_has_as_long_as_a_page_of_the_table() {
    let (session, connection) = start(users(Vec::new()));

    let asked = Instant::now();
    read(&session, &lookup("id", "ada")).await.unwrap();

    let deadline = connection.observed_deadlines("query_bound")[0].unwrap();
    assert!(deadline - asked > Duration::from_secs(50), "{:?}", deadline - asked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fifty_rows_are_shown_and_the_next_one_says_there_are_more() {
    let rows = |count: i64| (1..=count).map(|id| row(id, "x")).collect::<Vec<_>>();
    let (full, _) = start(users(rows(50)));
    let (over, _) = start(users(rows(51)));

    let full = read(&full, &lookup("id", "")).await.unwrap();
    let over = read(&over, &lookup("id", "")).await.unwrap();

    assert_eq!((full.rows.len(), full.has_more), (50, false));
    assert_eq!((over.rows.len(), over.has_more), (50, true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_no_text_names_exactly_is_left_out_and_counted() {
    let (session, _) = start(users(vec![vec![Value::Bytes(vec![1]), Value::Null], row(2, "Grace")]));

    let found = read(&session, &lookup("id", "")).await.unwrap();

    assert_eq!(found.rows.len(), 1);
    assert_eq!(found.rows[0].key, "2");
    assert_eq!(found.left_out, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_term_no_shown_column_can_match_is_not_sent() {
    let (session, connection) = start(users(Vec::new()));
    let only_keys = ReferenceLookup {
        labels: Some(Vec::new()),
        ..lookup("id", "ada")
    };

    let found = read(&session, &only_keys).await.unwrap();

    assert!(!found.term_searched && found.rows.is_empty() && found.typed_key.is_none());
    assert!(connection.observed_sql("query_bound").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_column_that_is_gone_is_named_after_one_fresh_read() {
    let (session, connection) = start(users(Vec::new()));
    read(&session, &lookup("id", "")).await.unwrap();

    let failure = read(&session, &lookup("uid", "")).await.unwrap_err();

    assert_eq!(failure.code(), "reference.missing_key_column");
    assert_eq!(failure.to_string(), "users has no column named uid");
    assert_eq!(column_reads(&connection), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_search_keeps_the_servers_words_and_reads_the_columns_again_next_time() {
    let mut script = users(Vec::new());
    script.query_bound = Default::default();
    script
        .query_bound
        .once(FakeReply::err(DriverError::server("permission denied for table users")))
        .always(found(vec![row(1, "Ada")]));
    let (session, connection) = start(script);

    let failure = read(&session, &lookup("id", "")).await.unwrap_err();
    let again = read(&session, &lookup("id", "")).await.unwrap();

    assert!(
        failure.to_string().contains("permission denied for table users"),
        "{failure}"
    );
    assert_eq!(again.rows.len(), 1);
    assert_eq!(column_reads(&connection), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_search_sends_nothing() {
    let (session, connection) = start(users(Vec::new()));
    let cancel = CancellationToken::new();
    cancel.cancel();

    let outcome = look_up_references(&session, &lookup("id", ""), &cancel).await;

    assert_eq!(outcome, Err(ReferenceLookupError::Operation(OperationError::Cancelled)));
    assert!(connection.observed_sql("query_bound").is_empty());
}

// The search ends at a full page of lower keys, and the next read asks for the key itself.
fn full_page_then(next: FakeReply<QueryResult>) -> ConnectionScript {
    let mut script = users(Vec::new());
    script.query_bound = Default::default();
    script
        .query_bound
        .once(found((1..=51).map(|id| row(id, "tel 900")).collect()))
        .always(next);
    script
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_row_whose_key_is_the_term_comes_first_from_past_the_page() {
    let (session, connection) = start(full_page_then(found(vec![row(900, "Grace")])));

    let found = read(&session, &lookup("id", "900")).await.unwrap();

    assert_eq!((found.rows[0].key.as_str(), found.rows[1].key.as_str()), ("900", "1"));
    assert!(found.key_checked && found.has_more);
    assert_eq!(found.rows.len(), 50);
    assert_eq!(connection.observed_sql("query_bound").len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_the_table_does_not_hold_leaves_the_search_as_it_is() {
    let (session, _) = start(full_page_then(found(Vec::new())));

    let found = read(&session, &lookup("id", "900")).await.unwrap();

    assert_eq!(found.rows[0].key, "1");
    assert!(found.key_checked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_that_could_not_be_looked_up_is_said_to_be_unknown() {
    let (session, _) = start(full_page_then(FakeReply::err(DriverError::server("statement timeout"))));

    let found = read(&session, &lookup("id", "900")).await.unwrap();

    assert_eq!((found.rows.len(), found.rows[0].key.as_str()), (50, "1"));
    assert!(!found.key_checked && found.typed_key.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_the_page_shows_comes_first_without_another_read() {
    let (session, connection) = start(users(vec![row(1, "tel 42"), row(42, "Ada"), row(43, "tel 42")]));

    let found = read(&session, &lookup("id", " 42 ")).await.unwrap();

    let keys: Vec<&str> = found.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["42", "1", "43"]);
    assert!(found.key_checked);
    assert_eq!(connection.observed_sql("query_bound").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_the_server_takes_the_term_for_is_listed_once() {
    let mut script = users(Vec::new());
    script.query_bound = Default::default();
    script
        .query_bound
        .once(found(vec![row(1, "tel 007"), row(7, "Ada")]))
        .always(found(vec![row(7, "Ada")]));
    let (session, _) = start(script);

    let found = read(&session, &lookup("id", "007")).await.unwrap();

    let keys: Vec<&str> = found.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["7", "1"]);
}
