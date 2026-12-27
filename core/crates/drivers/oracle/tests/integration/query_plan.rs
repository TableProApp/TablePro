use tablepro_core::plan::{self, ExplainVariant};
use tablepro_core::{
    DatabaseDriver, DriverError, EditorSession, RunEnd, RunOptions, TransactionState, UnsupportedFeature, UserSql,
    Value,
};
use tablepro_driver_oracle::OracleDriver;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, Events, connect, run_ok, scalar, session, setup, start, text, within};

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_actual_plan_says_how_it_left_the_transaction_and_runs_nothing_without_a_plan() {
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
    let state = async || session.transaction_state(within(CALL)).await.expect("a state");
    let kept = async || text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM planned").await);

    run_ok(session.as_ref(), "SAVEPOINT here; DELETE FROM planned WHERE id = 1").await;
    for sql in [
        "COMMIT",
        "BEGIN COMMIT; END;",
        "CREATE TABLE plain (id NUMBER)",
        "TRUNCATE TABLE planned",
        "ALTER SESSION SET NLS_TERRITORY = 'FRANCE'",
    ] {
        let (end, plan) = explain(session.as_ref(), variant("actual"), sql).await;
        let refused = RunEnd::Failed(DriverError::Unsupported {
            feature: UnsupportedFeature::QueryPlan,
        });
        assert_eq!((end, plan.as_str()), (refused, ""), "{sql}");
        assert_eq!(state().await, TransactionState::InTransaction, "{sql}");
    }
    let (end, _) = explain(session.as_ref(), variant("actual"), "DELETE FROM planned WHERE id = 2").await;
    assert_eq!(end, RunEnd::Completed);
    assert_eq!(state().await, TransactionState::InTransaction);
    run_ok(session.as_ref(), "ROLLBACK").await;
    assert_eq!(kept().await, "3");

    run_ok(session.as_ref(), "SAVEPOINT here; DELETE FROM planned WHERE id = 1").await;
    let copy = "CREATE TABLE copied AS SELECT id FROM planned";
    let (end, plan) = explain(session.as_ref(), variant("actual"), copy).await;
    assert_eq!(end, RunEnd::Completed);
    assert!(plan.contains("LOAD AS SELECT"), "{plan}");
    assert_eq!(state().await, TransactionState::Idle);
    assert_eq!(kept().await, "2");
}
