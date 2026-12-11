//! The driver's plans: SHOWPLAN_XML only plans the statement, STATISTICS XML runs it, and either leaves the session
//! running what it is sent next.

use tablepro_core::plan::{self, ExplainVariant};
use tablepro_core::{
    DatabaseDriver, DriverError, EditorSession, RunEnd, RunOptions, UnsupportedFeature, UserSql, Value,
};
use tablepro_driver_mssql::MssqlDriver;
use tokio_util::sync::CancellationToken;

use crate::support::{Events, connect, run_ok, scalar, session, setup, start};

fn variant(id: &str) -> &'static ExplainVariant {
    MssqlDriver
        .explain_variants()
        .iter()
        .find(|variant| variant.id == id)
        .expect("the variant")
}

async fn explain(session: &dyn EditorSession, variant: &ExplainVariant, sql: &str) -> (RunEnd, Events) {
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
    (summary.end, events)
}

fn plan_text(events: &Events) -> String {
    events
        .rows()
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_estimated_plan_plans_an_insert_without_running_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE dbo.planned (id int PRIMARY KEY)"]).await;
    let session = session(connection.as_ref()).await;
    let estimated = variant("estimated");

    let (end, events) = explain(session.as_ref(), estimated, "INSERT INTO dbo.planned VALUES (1)").await;

    assert_eq!(end, RunEnd::Completed);
    let parsed = plan::parse(estimated.format.as_str(), &plan_text(&events)).expect("a plan");
    assert!(parsed.root.estimated_total_cost.is_some(), "{parsed:?}");
    assert_eq!(
        scalar(connection.as_ref(), "SELECT COUNT_BIG(*) FROM dbo.planned").await,
        Value::Int(0)
    );
    let after = run_ok(session.as_ref(), "SELECT 41 + 1").await.rows();
    assert_eq!(
        after,
        vec![vec![Value::Int(42)]],
        "the session runs again once the plan is done"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_actual_plan_runs_the_statement_and_counts_its_rows() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE dbo.counted (id int PRIMARY KEY)",
            "INSERT INTO dbo.counted VALUES (1), (2), (3)",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;
    let actual = variant("actual");

    let (end, events) = explain(session.as_ref(), actual, "SELECT id FROM dbo.counted").await;

    assert_eq!(end, RunEnd::Completed);
    let parsed = plan::parse(actual.format.as_str(), &plan_text(&events)).expect("a plan");
    assert_eq!(parsed.root.reported_total_actual_rows, Some(3), "{parsed:?}");
    let after = run_ok(session.as_ref(), "SELECT 41 + 1").await.rows();
    assert_eq!(after, vec![vec![Value::Int(42)]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_refused_statement_fails_the_plan_and_leaves_the_session_usable() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let (end, _) = explain(session.as_ref(), variant("actual"), "SELECT * FROM dbo.no_such_table").await;

    assert!(matches!(end, RunEnd::Failed(DriverError::Server(_))), "{end:?}");
    let after = run_ok(session.as_ref(), "SELECT 41 + 1").await.rows();
    assert_eq!(after, vec![vec![Value::Int(42)]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_variant_the_driver_does_not_offer_is_refused() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let other = ExplainVariant::driver(
        "elsewhere",
        "Elsewhere",
        tablepro_core::plan::ExplainPlanFormat::PLAIN_TEXT,
        false,
    );

    let refused = session
        .explain_plan(
            &other,
            UserSql::new("SELECT 1"),
            RunOptions::new(CancellationToken::new()),
            Box::new(Events::default()),
        )
        .await;

    assert_eq!(
        refused.map(|summary| summary.end),
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::QueryPlan
        })
    );
}
