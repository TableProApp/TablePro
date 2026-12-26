use std::sync::Mutex;
use std::time::Duration;

use tablepro_core::column::{ColumnDefault, ColumnType};
use tablepro_core::meta::{ObjectInfo, ObjectKind};
use tablepro_core::{ColumnInfo, DriverError, ForeignKeyInfo, LivenessPolicy};
use tablepro_test_support::{CallCounters, ConnectionScript, FakeConnection, FakeReply};

use super::*;
use crate::SessionDeps;
use crate::fakes::{FakeConnector, FakeCredentialSource};
use crate::operation::DefaultDeadlines;
use crate::test_support::paused_tasks;

fn object(name: &str, kind: ObjectKind) -> ObjectInfo {
    ObjectInfo {
        schema: Some("sales".to_owned()),
        name: name.to_owned(),
        kind,
        parent_table: None,
    }
}

fn column(name: &str, primary_key: bool) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType::untyped_text("integer"),
        nullable: false,
        primary_key,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

fn customer_key() -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: "orders_customer".to_owned(),
        columns: vec!["customer_id".to_owned()],
        ref_schema: Some("sales".to_owned()),
        ref_table: "customers".to_owned(),
        ref_columns: vec!["id".to_owned()],
        on_delete: None,
        on_update: None,
        details: tablepro_core::ddl::ForeignKeyDetails::default(),
    }
}

fn sales() -> ConnectionScript {
    let mut script = ConnectionScript::default();
    script.list_objects.always(FakeReply::ok(vec![
        object("orders", ObjectKind::Table),
        object("customers", ObjectKind::Table),
        object("order_totals", ObjectKind::View),
    ]));
    script
        .fetch_columns
        .when_sql_contains(
            "orders",
            FakeReply::ok(vec![column("id", true), column("customer_id", false)]),
        )
        .always(FakeReply::ok(vec![column("id", true)]));
    script
        .fetch_foreign_keys
        .when_sql_contains("orders", FakeReply::ok(vec![customer_key()]))
        .always(FakeReply::ok(Vec::new()));
    script.fetch_indexes.always(FakeReply::ok(Vec::new()));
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

async fn read(
    session: Arc<Session>,
    cancel: CancellationToken,
) -> (Result<SchemaDiagram, OperationError>, Vec<ReadProgress>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let reported = seen.clone();
    let outcome = read_diagram(session, Some("sales".to_owned()), cancel, move |progress| {
        reported.lock().unwrap().push(progress);
    })
    .await;
    let seen = seen.lock().unwrap().clone();
    (outcome, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_schemas_tables_are_read_with_their_keys_and_views_are_left_out() {
    let (session, _) = start(sales());

    let (diagram, progress) = read(session, CancellationToken::new()).await;

    let diagram = diagram.unwrap();
    let names: Vec<&str> = diagram.tables.iter().map(|table| table.table.name.as_str()).collect();
    assert_eq!(names, ["customers", "orders"]);
    assert_eq!(diagram.relations.len(), 1);
    assert_eq!(progress.first(), Some(&ReadProgress { done: 0, total: 2 }));
    assert_eq!(progress.last(), Some(&ReadProgress { done: 2, total: 2 }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_table_that_fails_fails_the_read() {
    let mut script = sales();
    script.fetch_indexes = Default::default();
    script
        .fetch_indexes
        .when_sql_contains("customers", FakeReply::err(DriverError::server("permission denied")))
        .always(FakeReply::ok(Vec::new()));
    let (session, _) = start(script);

    let (diagram, _) = read(session, CancellationToken::new()).await;

    let failure = diagram.unwrap_err();
    assert!(failure.to_string().contains("permission denied"), "{failure}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_ends_the_read_with_nothing() {
    let (session, _) = start(sales());
    let cancel = CancellationToken::new();
    cancel.cancel();

    let (diagram, _) = read(session, cancel).await;

    assert_eq!(diagram, Err(OperationError::Cancelled));
}

// Stop reaches the server's listing too, not only the table reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_ends_a_listing_still_running_on_the_server() {
    let mut script = sales();
    script.list_objects = Default::default();
    script.list_objects.always(FakeReply::UntilStopped);
    let (session, connection) = start(script);
    let cancel = CancellationToken::new();
    let running = paused_tasks().spawn_task(read(session, cancel.clone()));
    let listed = || CallCounters::get(&connection.counters().list_objects);
    for _ in 0..500 {
        if listed() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(listed() > 0, "the listing never started");

    cancel.cancel();
    let (outcome, _) = tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the read ends")
        .unwrap();

    assert_eq!(outcome, Err(OperationError::Cancelled));
    let calls = connection.observed_cancels("list_objects");
    assert!(
        calls.last().is_some_and(CancellationToken::is_cancelled),
        "the listing kept running"
    );
}
