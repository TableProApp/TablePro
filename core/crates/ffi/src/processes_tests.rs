use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::{DriverError, ResultBatch, ServerDiagnostics, ServerInfo, Value};
use tablepro_driver_mssql::MssqlDialect;
use tablepro_driver_postgres::PgDialect;
use tablepro_test_support::{ConnectionScript, FakeEditorSession, FakeReply, FakeRun, Replies};

use super::*;
use crate::library::SafeModeTag;
use crate::test_session::started;

const LIST: &str = "pg_stat_activity";
const TERMINATE: &str = "pg_terminate_backend";
const CANCEL: &str = "pg_cancel_backend";

const COLUMNS: [&str; 7] = [
    "process_id",
    "session_key",
    "statement_key",
    "user_name",
    "state",
    "seconds",
    "query_text",
];

fn postgres() -> Arc<dyn SqlDialect> {
    Arc::new(PgDialect::new(&ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0)))
}

fn columns(names: &[&str]) -> Arc<[ResultColumn]> {
    names
        .iter()
        .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
        .collect()
}

fn row(id: i64, key: &str, state: &str, query: &str) -> Vec<Value> {
    let text = |value: &str| Value::Text(value.to_owned());
    vec![
        Value::Int(id),
        text(key),
        text("first statement"),
        text("app"),
        text(state),
        Value::Int(8),
        text(query),
    ]
}

// The editor's protocol answers in text, the pool's in types, and a row read by both is one session.
fn in_text(row: Vec<Value>) -> Vec<Value> {
    row.into_iter()
        .map(|value| match value {
            Value::Int(integer) => Value::Text(integer.to_string()),
            other => other,
        })
        .collect()
}

fn answering(names: &[&str], rows: Vec<Vec<Value>>) -> FakeRun {
    FakeRun::completed(vec![
        ResultEvent::ResultSetStarted {
            columns: columns(names),
        },
        ResultEvent::Rows(ResultBatch::from_rows(rows)),
    ])
}

fn signalled(reached: &str) -> FakeRun {
    answering(&["reached"], vec![vec![Value::Text(reached.to_owned())]])
}

struct Server {
    session: DatabaseSession,
    editor: Arc<FakeEditorSession>,
}

impl Server {
    // Lists `listed` to the app, then answers the editor from `runs`.
    fn new(listed: Vec<Vec<Value>>, runs: Replies<FakeRun>) -> Self {
        Self::of(ConnectionScript::default(), listed, runs)
    }

    fn of(mut script: ConnectionScript, listed: Vec<Vec<Value>>, runs: Replies<FakeRun>) -> Self {
        let editor = Arc::new(FakeEditorSession::new(runs));
        let opened: Arc<dyn EditorSession> = editor.clone();
        script.dialect = postgres();
        script
            .query_bound
            .when_sql_contains(LIST, FakeReply::ok(QueryResult::new(columns(&COLUMNS), listed)));
        script.open_editor_session.always(FakeReply::ok(opened));
        let (session, tasks) = started(script);
        Self {
            session: DatabaseSession::new(session, tasks),
            editor,
        }
    }

    async fn plan(&self, action: ProcessActionTag) -> Arc<ProcessActionPlan> {
        let listed = self.session.server_processes(None).await.expect("the list").processes;
        self.session
            .plan_process_action(action, listed[0].clone())
            .expect("a plan")
    }

    fn sent(&self, fragment: &str) -> usize {
        self.editor
            .texts()
            .iter()
            .filter(|text| text.as_str().contains(fragment))
            .count()
    }
}

fn runs(now: Vec<Vec<Value>>, action: &str, answer: FakeRun) -> Replies<FakeRun> {
    let mut replies = Replies::default();
    replies
        .when_sql_contains(LIST, answering(&COLUMNS, now.into_iter().map(in_text).collect()))
        .when_sql_contains(action, answer);
    replies
}

#[tokio::test]
async fn the_list_says_what_the_engine_keeps_and_what_each_session_takes() {
    let server = Server::new(
        vec![
            row(7, "100 app", "active", "SELECT pg_sleep(60)"),
            row(8, "200 app", "idle", "COMMIT"),
        ],
        Replies::default(),
    );

    let list = server.session.server_processes(None).await.unwrap();

    assert_eq!(
        list.columns,
        [
            ProcessColumnTag::Id,
            ProcessColumnTag::User,
            ProcessColumnTag::State,
            ProcessColumnTag::Seconds,
            ProcessColumnTag::Query
        ]
    );
    let running = &list.processes[0];
    assert_eq!(
        (running.id, running.seconds, running.activity),
        (7, Some(8), ProcessActivityTag::Running)
    );
    assert_eq!(running.actions, [ProcessActionTag::Cancel, ProcessActionTag::Terminate]);
    assert_eq!(list.processes[1].actions, [ProcessActionTag::Terminate]);
    assert!(
        server.editor.texts().is_empty(),
        "a list opens no connection of its own"
    );
}

#[tokio::test]
async fn an_engine_with_no_list_offers_no_action_and_refuses_the_read() {
    let (session, tasks) = started(ConnectionScript::default());
    let session = DatabaseSession::new(session, tasks);

    assert!(session.server_process_actions().is_empty());
    let refused = session.server_processes(None).await.unwrap_err();
    assert_eq!(refused.code(), "admin.unsupported");
}

#[tokio::test]
async fn an_action_the_engine_lacks_is_refused_before_a_plan() {
    let script = ConnectionScript {
        dialect: Arc::new(MssqlDialect::new(16)),
        ..ConnectionScript::default()
    };
    let (session, tasks) = started(script);
    let session = DatabaseSession::new(session, tasks);
    let process = ServerProcessInfo::of(
        ProcessList::read(
            &MssqlDialect::new(16),
            &QueryResult::new(columns(&COLUMNS), vec![row(55, "a", "running", "SELECT 1")]),
        )
        .unwrap()
        .processes
        .remove(0),
        LinkGeneration::FIRST,
        &[],
    );

    assert_eq!(session.server_process_actions(), [ProcessActionTag::Terminate]);
    let Err(refused) = session.plan_process_action(ProcessActionTag::Cancel, process) else {
        panic!("SQL Server planned a cancel");
    };
    assert_eq!(refused.code(), "admin.unsupported");
}

#[tokio::test]
async fn an_action_checks_the_session_then_ends_it_and_closes_its_connection() {
    let listed = vec![row(7, "100 app", "active", "SELECT 1")];
    let server = Server::new(listed.clone(), runs(listed, TERMINATE, signalled("t")));

    let plan = server.plan(ProcessActionTag::Terminate).await;

    assert_eq!(plan.statement(), "SELECT pg_catalog.pg_terminate_backend(7)");
    assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Done);
    let texts = server.editor.texts();
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[1].as_str(), plan.statement());
    assert_eq!(server.editor.close_count(), 1);
}

#[tokio::test]
async fn a_session_that_took_the_id_since_the_list_is_left_alone() {
    let server = Server::new(
        vec![row(7, "100 app", "active", "SELECT 1")],
        runs(vec![row(7, "900 app", "active", "SELECT 1")], TERMINATE, signalled("t")),
    );

    let plan = server.plan(ProcessActionTag::Terminate).await;

    assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Changed);
    assert_eq!(server.sent(TERMINATE), 0);
    assert_eq!(server.editor.close_count(), 1);
}

#[tokio::test]
async fn a_cancel_never_stops_the_statement_after_the_one_listed() {
    let listed = row(7, "100 app", "active", "SELECT 1");
    let mut same_text = listed.clone();
    same_text[2] = Value::Text("second statement".to_owned());

    for next in [row(7, "100 app", "active", "DELETE FROM orders"), same_text] {
        let server = Server::new(vec![listed.clone()], runs(vec![next], CANCEL, signalled("t")));

        let plan = server.plan(ProcessActionTag::Cancel).await;

        assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Changed);
        assert_eq!(server.sent(CANCEL), 0);
    }
}

#[tokio::test]
async fn an_action_listed_on_a_connection_since_replaced_is_not_sent() {
    let listed = vec![row(7, "localhost", "active", "SELECT 1")];
    let server = Server::new(listed.clone(), runs(listed, TERMINATE, signalled("t")));
    let mut process = server.session.server_processes(None).await.unwrap().processes.remove(0);
    process.link_generation += 1;

    let plan = server
        .session
        .plan_process_action(ProcessActionTag::Terminate, process)
        .expect("a plan");

    assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Changed);
    assert_eq!(server.sent(TERMINATE), 0);
}

#[tokio::test]
async fn a_session_the_server_hides_the_identity_of_is_listed_and_takes_nothing() {
    let mut hidden = row(7, "100 app", "active", "<insufficient privilege>");
    hidden[1] = Value::Null;
    hidden[2] = Value::Null;
    let server = Server::new(vec![hidden.clone()], runs(vec![hidden], TERMINATE, signalled("t")));

    let seen = server.session.server_processes(None).await.unwrap().processes;
    assert_eq!((seen[0].id, seen[0].actions.as_slice()), (7, [].as_slice()));

    let plan = server.plan(ProcessActionTag::Terminate).await;
    assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Changed);
    assert_eq!(server.sent(TERMINATE), 0);
}

#[tokio::test]
async fn a_signal_that_reached_no_backend_is_not_done() {
    let listed = vec![row(7, "100 app", "active", "SELECT 1")];
    let server = Server::new(listed.clone(), runs(listed, TERMINATE, signalled("f")));

    let plan = server.plan(ProcessActionTag::Terminate).await;

    assert_eq!(plan.run(true, None).await.unwrap(), ProcessOutcome::Changed);
}

#[tokio::test]
async fn a_refused_action_failed_and_one_with_no_answer_is_unknown() {
    let refusal = DriverError::Server(Box::new(ServerDiagnostics::new(
        None,
        "permission denied to terminate process",
    )));
    let listed = vec![row(7, "100 app", "active", "SELECT 1")];
    let refused = Server::new(
        listed.clone(),
        runs(listed.clone(), TERMINATE, FakeRun::failed(refusal)),
    );
    let lost = Server::new(
        listed.clone(),
        runs(
            listed,
            TERMINATE,
            FakeRun::session_error(DriverError::Protocol("the connection went".to_owned())),
        ),
    );

    let refused = refused.plan(ProcessActionTag::Terminate).await.run(true, None).await;
    let lost = lost.plan(ProcessActionTag::Terminate).await.run(true, None).await;

    assert!(matches!(refused.unwrap(), ProcessOutcome::Failed { .. }));
    assert!(matches!(lost.unwrap(), ProcessOutcome::Unknown { .. }));
}

#[tokio::test]
async fn ending_a_session_asks_even_at_the_silent_level() {
    let server = Server::new(vec![row(7, "100 app", "active", "SELECT 1")], Replies::default());
    server.session.set_safe_mode(SafeModeTag::Silent);

    let terminate = server.plan(ProcessActionTag::Terminate).await;

    assert_eq!(terminate.gate(), SaveGate::Confirm);
    assert_eq!(server.plan(ProcessActionTag::Cancel).await.gate(), SaveGate::Run);
    let refused = terminate.run(false, None).await.unwrap_err();
    assert_eq!(refused.code(), "admin.not_confirmed");
    assert!(server.editor.texts().is_empty());
}

#[tokio::test]
async fn a_read_only_connection_lists_and_acts_on_nothing() {
    let script = ConnectionScript {
        read_only: true,
        ..ConnectionScript::default()
    };
    let server = Server::of(
        script,
        vec![row(7, "100 app", "active", "SELECT 1")],
        Replies::default(),
    );

    let plan = server.plan(ProcessActionTag::Cancel).await;

    assert_eq!(plan.gate(), SaveGate::Refuse);
    let refused = plan.run(true, None).await.unwrap_err();
    assert_eq!(refused.code(), "edit.read_only_connection");
    assert!(server.editor.texts().is_empty());
}

#[tokio::test]
async fn a_plan_runs_once_and_only_at_the_level_it_was_made_at() {
    let listed = vec![row(7, "100 app", "active", "SELECT 1")];
    let server = Server::new(listed.clone(), runs(listed, CANCEL, signalled("t")));
    server.session.set_safe_mode(SafeModeTag::Silent);

    let twice = server.plan(ProcessActionTag::Cancel).await;
    let stale = server.plan(ProcessActionTag::Cancel).await;

    assert_eq!(twice.run(false, None).await.unwrap(), ProcessOutcome::Done);
    assert_eq!(twice.run(false, None).await.unwrap_err().code(), "admin.already_run");
    server.session.set_safe_mode(SafeModeTag::Alert);
    assert_eq!(
        stale.run(false, None).await.unwrap_err().code(),
        "admin.safe_mode_changed"
    );
    assert_eq!(server.sent(CANCEL), 1);
}

#[tokio::test]
async fn a_stop_before_the_action_sends_nothing() {
    let listed = vec![row(7, "100 app", "active", "SELECT 1")];
    let mut replies = Replies::default();
    replies
        .when_sql_contains(LIST, FakeRun::until_stopped())
        .when_sql_contains(TERMINATE, signalled("t"));
    let server = Server::new(listed, replies);
    let plan = server.plan(ProcessActionTag::Terminate).await;
    let stop = CancelToken::new();

    let running = {
        let (plan, stop) = (plan.clone(), stop.clone());
        async move { plan.run(true, Some(stop)).await }
    };
    let stopping = async {
        while server.sent(LIST) == 0 {
            tokio::task::yield_now().await;
        }
        stop.cancel();
    };
    let (ran, ()) = tokio::join!(running, stopping);

    assert!(matches!(ran, Err(CoreError::Cancelled)), "{ran:?}");
    assert_eq!(server.sent(TERMINATE), 0);
    assert_eq!(server.editor.close_count(), 1);
}
