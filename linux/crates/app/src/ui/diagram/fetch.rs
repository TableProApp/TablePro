use std::sync::Arc;

use tablepro_core::diagram::SchemaDiagram;
use tablepro_session::Session;
pub(crate) use tablepro_session::diagram::ReadProgress;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::ui::tab_load::LoadFailure;

// The core's read (core ADR 0130), with its progress on the tab's channel and its failure as the tab shows one.
pub(crate) async fn read_diagram(
    session: Arc<Session>,
    schema: Option<String>,
    cancel: CancellationToken,
    progress: watch::Sender<ReadProgress>,
) -> Result<SchemaDiagram, LoadFailure> {
    tablepro_session::diagram::read_diagram(session, schema, cancel, move |read| {
        progress.send_replace(read);
    })
    .await
    .map_err(|error| LoadFailure::Schema(Arc::new(error)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tablepro_core::DriverError;
    use tablepro_core::meta::{ObjectInfo, ObjectKind};
    use tablepro_session::OperationError;
    use tablepro_test_support::{ConnectionScript, FakeReply};

    use super::super::fixtures::{column, key};
    use super::*;
    use crate::test_support::{FakeSession, finish_on_main};

    const WAIT: Duration = Duration::from_secs(10);

    fn object(name: &str, kind: ObjectKind) -> ObjectInfo {
        ObjectInfo {
            schema: Some("sales".to_owned()),
            name: name.to_owned(),
            kind,
            parent_table: None,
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
                FakeReply::ok(vec![column("id", true, false), column("customer_id", false, false)]),
            )
            .always(FakeReply::ok(vec![column("id", true, false)]));
        script
            .fetch_foreign_keys
            .when_sql_contains(
                "orders",
                FakeReply::ok(vec![key(
                    "orders_customer",
                    &["customer_id"],
                    Some("sales"),
                    "customers",
                    &["id"],
                )]),
            )
            .always(FakeReply::ok(Vec::new()));
        script.fetch_indexes.always(FakeReply::ok(Vec::new()));
        script
    }

    fn read(script: ConnectionScript, cancel: CancellationToken) -> (Result<SchemaDiagram, LoadFailure>, ReadProgress) {
        let runtime = crate::test_support::test_runtime();
        let fake = FakeSession::start(script, [], runtime.tasks());
        let (progress, watching) = watch::channel(ReadProgress::default());
        let running = runtime.tasks().spawn_task(read_diagram(
            fake.session.clone(),
            Some("sales".to_owned()),
            cancel,
            progress,
        ));
        let outcome = finish_on_main(WAIT, running).expect("the read ends");
        let last = *watching.borrow();
        runtime.shutdown();
        (outcome.expect("the read ran to its end"), last)
    }

    #[gtk4::test]
    fn the_schemas_tables_are_read_with_their_keys_and_views_are_left_out() {
        let (diagram, progress) = read(sales(), CancellationToken::new());

        let diagram = diagram.expect("a diagram");
        let names: Vec<&str> = diagram.tables.iter().map(|table| table.table.name.as_str()).collect();
        assert_eq!(names, ["customers", "orders"]);
        assert_eq!(diagram.relations.len(), 1);
        assert_eq!(progress, ReadProgress { done: 2, total: 2 });
    }

    #[gtk4::test]
    fn one_table_that_fails_fails_the_read() {
        let mut script = sales();
        script.fetch_indexes = Default::default();
        script
            .fetch_indexes
            .when_sql_contains("customers", FakeReply::err(DriverError::server("permission denied")))
            .always(FakeReply::ok(Vec::new()));

        let (diagram, _) = read(script, CancellationToken::new());

        let failure = diagram.expect_err("a failed read");
        assert!(failure.message().contains("permission denied"), "{}", failure.message());
    }

    #[gtk4::test]
    fn stop_ends_the_read_with_nothing() {
        let cancel = CancellationToken::new();
        cancel.cancel();

        let (diagram, _) = read(sales(), cancel);

        assert!(
            matches!(diagram, Err(LoadFailure::Schema(ref error)) if **error == OperationError::Cancelled),
            "{diagram:?}"
        );
    }

    /// Stop reaches the server's listing too, not only the table reads.
    #[gtk4::test]
    fn stop_ends_a_listing_still_running_on_the_server() {
        let mut script = sales();
        script.list_objects = Default::default();
        script.list_objects.always(FakeReply::UntilStopped);
        let runtime = crate::test_support::test_runtime();
        let fake = FakeSession::start(script, [], runtime.tasks());
        let cancel = CancellationToken::new();
        let (progress, _watching) = watch::channel(ReadProgress::default());
        let running = runtime.tasks().spawn_task(read_diagram(
            fake.session.clone(),
            Some("sales".to_owned()),
            cancel.clone(),
            progress,
        ));
        let listed = || tablepro_test_support::CallCounters::get(&fake.connection.counters().list_objects);
        crate::test_support::wait_until(WAIT, || listed() > 0).expect("the listing to start");

        cancel.cancel();
        let outcome = finish_on_main(WAIT, running)
            .expect("the read ends")
            .expect("the read ran");

        assert!(
            matches!(outcome, Err(LoadFailure::Schema(ref error)) if **error == OperationError::Cancelled),
            "{outcome:?}"
        );
        let calls = fake.connection.observed_cancels("list_objects");
        assert!(
            calls.last().is_some_and(CancellationToken::is_cancelled),
            "the listing kept running"
        );
        runtime.shutdown();
    }
}
