use tablepro_core::plan::{self, ExplainVariant};
use tablepro_core::{DatabaseDriver, DriverError, EditorSession, RunEnd, RunOptions, UserSql, Value};
use tablepro_driver_oracle::OracleDriver;
use tokio_util::sync::CancellationToken;

use crate::support::{Events, connect, run_ok, scalar, session, setup, start, text};

fn variant(id: &str) -> &'static ExplainVariant {
    OracleDriver
        .explain_variants()
        .iter()
        .find(|variant| variant.id == id)
        .expect("the variant")
}

async fn explain(session: &dyn EditorSession, variant: &ExplainVariant, sql: &str) -> (RunEnd, String) {
    let events = Events::default();
    let summary = session
        .explain_plan(
            variant,
            UserSql::new(sql),
            RunOptions::new(CancellationToken::new()),
            Box::new(events.clone()),
        )
        .await
        .expect("the session planned the statement");
    let plan: Vec<String> = events
        .rows()
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        })
        .collect();
    (summary.end, plan.join("\n"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_estimated_plan_runs_nothing_and_an_actual_one_counts_its_rows() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE planned (id NUMBER(5) PRIMARY KEY)",
            "INSERT INTO planned SELECT LEVEL FROM dual CONNECT BY LEVEL <= 3",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let (end, plan) = explain(session.as_ref(), variant("estimated"), "DELETE FROM planned").await;
    assert_eq!(end, RunEnd::Completed);
    let estimated = plan::parse(variant("estimated").format.as_str(), &plan).expect("a plan");
    assert!(estimated.root.estimated_total_cost.is_some(), "{estimated:?}");
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM planned").await),
        "3"
    );

    let (end, plan) = explain(
        session.as_ref(),
        variant("actual"),
        "SELECT /* it's here */ id FROM planned WHERE id > 1",
    )
    .await;
    assert_eq!(end, RunEnd::Completed);
    let actual = plan::parse(variant("actual").format.as_str(), &plan).expect("a plan");
    assert_eq!(actual.root.reported_total_actual_rows, Some(2), "{actual:?}");

    let (end, _) = explain(session.as_ref(), variant("actual"), "SELECT * FROM no_such_table").await;
    assert!(matches!(end, RunEnd::Failed(DriverError::Server(_))), "{end:?}");
    run_ok(session.as_ref(), "SELECT 1 FROM dual").await;
}
