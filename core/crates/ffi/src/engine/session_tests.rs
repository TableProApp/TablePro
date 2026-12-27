use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{
    ConnectEnvironment, ConnectOptions, ConnectTarget, FileEndpoint, LivenessPolicy, WorkspaceSettings,
};
use tokio_util::sync::CancellationToken;

use super::{EngineParameter, EngineRowStream, EngineSession, EngineStreamPart, EngineValue};
use crate::editor::RunSettings;
use crate::error::CoreError;
use crate::run::{QueryRun, RunEvent, RunListener, RunOutcome};
use crate::runtime::tasks;

const ENDLESS: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n";

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

fn database(directory: &Path) -> PathBuf {
    let path = directory.join("test.sqlite3");
    std::fs::File::create(&path).unwrap();
    path
}

async fn open(path: &Path) -> EngineSession {
    let driver = crate::drivers::registry().get("sqlite").unwrap();
    let options = ConnectOptions {
        target: ConnectTarget::File(FileEndpoint::open_existing(path.to_path_buf()).unwrap()),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness: LivenessPolicy::DESKTOP,
        environment: ConnectEnvironment::new("test".to_owned()),
    };
    let connection = driver.connect(options, CancellationToken::new()).await.unwrap();
    EngineSession::new(driver, connection, tasks().unwrap(), None)
}

fn run(session: &EngineSession, sql: &str) -> Arc<QueryRun> {
    session.run(sql.to_owned(), Vec::new(), RunSettings::default(), Box::new(Quiet))
}

fn stream(session: &EngineSession, sql: &str) -> Arc<EngineRowStream> {
    session.stream(sql.to_owned(), Vec::new(), RunSettings::default())
}

fn is_busy(outcome: &RunOutcome) -> bool {
    matches!(outcome, RunOutcome::Failed { info } if info.codes.iter().any(|code| code == "driver.editor_session_busy"))
}

fn is_several(outcome: &RunOutcome) -> bool {
    matches!(outcome, RunOutcome::Failed { info } if info.codes == ["app_sql.several_statements"])
}

fn refused_as_busy<T>(answer: Result<T, CoreError>) -> bool {
    answer.is_err_and(|error| is_busy(&error.into()))
}

async fn first_rows(stream: &EngineRowStream) {
    while !matches!(stream.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
}

async fn end(stream: &EngineRowStream) -> (u64, RunOutcome) {
    let mut rows = 0;
    while let Some(part) = stream.next().await.unwrap() {
        match part {
            EngineStreamPart::Rows { rows: set } => rows += set.row_count(),
            EngineStreamPart::Event {
                event: RunEvent::Finished { outcome, .. },
            } => return (rows, outcome),
            EngineStreamPart::Event { .. } => {}
        }
    }
    panic!("the stream ended without its last part");
}

// A call that waits for the app itself would never answer.
async fn at_once<T>(call: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), call)
        .await
        .expect("an answer")
}

#[tokio::test]
async fn nothing_runs_once_a_session_was_closed() {
    let directory = tempfile::tempdir().unwrap();
    let path = database(directory.path());
    let session = open(&path).await;
    run(&session, "CREATE TABLE t (a)").outcome().await.unwrap();

    for _ in 0..20 {
        let late = open(&path).await;
        let insert = run(&late, "INSERT INTO t VALUES (1)");
        late.close().await.unwrap();
        assert!(!matches!(insert.outcome().await.unwrap(), RunOutcome::Completed { .. }));
        let after = run(&late, "INSERT INTO t VALUES (2)").outcome().await.unwrap();
        assert!(matches!(after, RunOutcome::Failed { .. }), "{after:?}");
    }

    let kept = stream(&session, "SELECT * FROM t");
    assert_eq!(end(&kept).await.0, 0);
}

#[tokio::test]
async fn a_live_stream_has_the_session_to_itself() {
    let directory = tempfile::tempdir().unwrap();
    let session = open(&database(directory.path())).await;
    let live = stream(&session, ENDLESS);

    assert!(is_busy(&run(&session, "SELECT 1").outcome().await.unwrap()));
    assert!(is_busy(&end(&stream(&session, "SELECT 1")).await.1));
    first_rows(&live).await;
    assert!(refused_as_busy(at_once(session.begin(None)).await));
    assert!(refused_as_busy(at_once(session.commit(None)).await));
    assert!(refused_as_busy(
        at_once(session.use_schema("main".to_owned(), None)).await
    ));
    assert!(refused_as_busy(at_once(session.transaction_state(None)).await));
    at_once(session.ping(None)).await.unwrap();

    live.cancel();
    let next = at_once(run(&session, "SELECT 1").outcome()).await.unwrap();
    assert!(matches!(next, RunOutcome::Completed { .. }), "{next:?}");
    assert_eq!(end(&live).await.1, RunOutcome::Cancelled);
}

#[tokio::test]
async fn a_close_stops_a_stream_nobody_reads() {
    let directory = tempfile::tempdir().unwrap();
    let session = open(&database(directory.path())).await;
    let unread = stream(&session, ENDLESS);
    first_rows(&unread).await;

    at_once(session.close()).await.unwrap();

    assert!(!matches!(end(&unread).await.1, RunOutcome::Completed { .. }));
}

#[tokio::test]
async fn a_cancel_that_lost_rows_is_no_completed_run() {
    let directory = tempfile::tempdir().unwrap();
    let session = open(&database(directory.path())).await;
    let short = stream(&session, "SELECT 1");
    tokio::time::sleep(Duration::from_millis(300)).await;

    short.cancel();

    assert_eq!(end(&short).await, (0, RunOutcome::Cancelled));
    let whole = stream(&session, "SELECT 1");
    let (rows, outcome) = end(&whole).await;
    whole.cancel();
    assert!(
        rows == 1 && matches!(outcome, RunOutcome::Completed { .. }),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn text_of_several_statements_runs_none_of_them() {
    let directory = tempfile::tempdir().unwrap();
    let session = open(&database(directory.path())).await;
    let script = "CREATE TABLE t (a); CREATE TABLE u (a)";
    let bound = || {
        vec![EngineParameter {
            value: EngineValue::Text { text: "1".to_owned() },
            kind: None,
            type_name: None,
        }]
    };

    assert!(is_several(&run(&session, script).outcome().await.unwrap()));
    assert!(is_several(&end(&stream(&session, script)).await.1));
    let settings = RunSettings::default;
    let with_values = "CREATE TABLE t (a DEFAULT ?); CREATE TABLE u (a)".to_owned();
    let ran = session.run(with_values.clone(), bound(), settings(), Box::new(Quiet));
    assert!(is_several(&ran.outcome().await.unwrap()));
    assert!(is_several(
        &end(&session.stream(with_values, bound(), settings())).await.1
    ));

    let one = "-- one\nCREATE TABLE t (a); -- and no more";
    let ran = run(&session, one).outcome().await.unwrap();
    assert!(matches!(ran, RunOutcome::Completed { .. }), "{ran:?}");
    let read = stream(&session, "SELECT * FROM sqlite_master; -- all");
    assert_eq!(end(&read).await.0, 1);
}
