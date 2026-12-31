//! The server's sessions, listed and acted on against a real server.

use std::time::Duration;

use tablepro_core::admin::{
    ActivityDialect, LockWait, ProcessAction, ProcessActivity, ProcessList, ServerProcess, uptime_seconds,
};
use tablepro_core::{Connection, EditorSession, QueryResult, ResultEvent, RowLimit};
use tablepro_driver_mssql::MssqlDialect;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, Events, connect, run, run_ok, session, start, statement, within};

fn dialect(connection: &dyn Connection) -> MssqlDialect {
    MssqlDialect::new(connection.server_info().major)
}

fn read(dialect: &MssqlDialect, result: &QueryResult) -> Vec<ServerProcess> {
    ProcessList::read(dialect, result).expect("a list with ids").processes
}

async fn listed(connection: &dyn Connection) -> Vec<ServerProcess> {
    let dialect = dialect(connection);
    let result = connection
        .query_bound(
            &statement(&dialect.processes_sql()),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("the process list");
    read(&dialect, &result)
}

async fn listed_until(connection: &dyn Connection, id: &str, seen: impl Fn(&ServerProcess) -> bool) -> ServerProcess {
    let shown = async {
        loop {
            if let Some(process) = listed(connection)
                .await
                .into_iter()
                .find(|process| process.id == id && seen(process))
            {
                return process;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), shown)
        .await
        .expect("the session as expected")
}

fn result_of(events: &Events) -> QueryResult {
    let columns = events
        .all()
        .into_iter()
        .find_map(|event| match event {
            ResultEvent::ResultSetStarted { columns } => Some(columns),
            _ => None,
        })
        .expect("a result set");
    QueryResult::new(columns, events.rows())
}

async fn id_of(session: &dyn EditorSession) -> String {
    let answer = run_ok(session, "SELECT CONVERT(int, @@SPID) AS process_id").await;
    read(&MssqlDialect::new(16), &result_of(&answer)).remove(0).id
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_batch_shows_its_running_statement_and_the_longest_request_comes_first() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (first, second, admin) = (
        session(&*connection).await,
        session(&*connection).await,
        session(&*connection).await,
    );
    let (first_id, second_id) = (id_of(&*first).await, id_of(&*second).await);
    let dialect = dialect(&*connection);

    let watching = async {
        let process = listed_until(&*connection, &first_id, |process| {
            process.query.as_deref() == Some("WAITFOR DELAY '00:01:00'")
        })
        .await;
        assert_eq!(process.activity, ProcessActivity::Waiting);
        assert_eq!(process.command.as_deref(), Some("WAITFOR"));
        tokio::time::sleep(Duration::from_secs(3)).await;
        let late = async {
            listed_until(&*connection, &second_id, |process| {
                process.activity == ProcessActivity::Waiting
            })
            .await;
            let order: Vec<String> = listed(&*connection)
                .await
                .into_iter()
                .map(|process| process.id)
                .filter(|id| id == &first_id || id == &second_id)
                .collect();
            assert_eq!(order, [first_id.clone(), second_id.clone()]);
            let again = read(&dialect, &result_of(&run_ok(&*admin, &dialect.processes_sql()).await));
            assert!(
                again.iter().any(|now| now.is_still(&process, ProcessAction::Terminate)),
                "the editor read the pool's session as another one: {again:?}"
            );
            for id in [&first_id, &second_id] {
                let sql = dialect
                    .process_action_sql(ProcessAction::Terminate, &ServerProcess::new(id.as_str()))
                    .expect("a statement");
                run_ok(&*admin, &sql).await;
                until_missed(&*admin, &dialect, &sql).await;
            }
        };
        let (_, ()) = tokio::join!(ended(&*second, "WAITFOR DELAY '00:01:00'"), late);
    };
    let (_, ()) = tokio::join!(
        ended(&*first, "DECLARE @n int = 1; SELECT @n; WAITFOR DELAY '00:01:00'"),
        watching
    );

    let left = listed(&*connection).await;
    assert!(
        !left.iter().any(|process| {
            (process.id == first_id || process.id == second_id) && process.activity == ProcessActivity::Waiting
        }),
        "{left:?}"
    );
}

// The server keeps the id until the session has rolled back, and then says it names none.
async fn until_missed(admin: &dyn EditorSession, dialect: &MssqlDialect, sql: &str) {
    for attempt in 0.. {
        let (summary, _) = run(admin, sql).await;
        if matches!(&summary.end, tablepro_core::RunEnd::Failed(error) if dialect.process_action_missed(error)) {
            return;
        }
        assert!(attempt < 200, "the id still names a session: {:?}", summary.end);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// A killed session loses its connection, which the run reports as an error or a failed statement.
async fn ended(session: &dyn EditorSession, sql: &str) {
    let events = Events::default();
    let options = tablepro_core::RunOptions::new(CancellationToken::new());
    let ran = session
        .run(tablepro_core::UserSql::new(sql), options, Box::new(events))
        .await;
    assert!(
        !matches!(&ran, Ok(summary) if summary.end == tablepro_core::RunEnd::Completed),
        "{ran:?}"
    );
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_session_left_in_a_transaction_says_so_and_what_it_ran_last() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let worker = session(&*connection).await;
    let id = id_of(&*worker).await;
    let (_, _) = run(&*worker, "BEGIN TRANSACTION").await;

    let process = listed_until(&*connection, &id, |process| {
        process.activity == ProcessActivity::IdleInTransaction
    })
    .await;

    assert_eq!(process.state.as_deref(), Some("sleeping"));
    assert_eq!(process.open_transactions, Some(1));
    assert!(process.seconds.is_some(), "{process:?}");
    assert!(process.session_key.is_some(), "{process:?}");
    assert!(process.query.is_some(), "{process:?}");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_session_that_ran_nothing_yet_is_listed_with_its_age() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let _unused = session(&*connection).await;

    let seen = listed(&*connection).await;

    assert!(!seen.is_empty());
    assert!(
        seen.iter()
            .all(|process| process.seconds.is_some_and(|seconds| seconds >= 0)),
        "{seen:?}"
    );
}

async fn waits(connection: &dyn Connection) -> Vec<LockWait> {
    let sql = dialect(connection).lock_waits_sql().expect("a statement");
    let result = connection
        .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the lock waits");
    LockWait::read(&result)
}

async fn number_of(session: &dyn EditorSession) -> i64 {
    id_of(session).await.parse().expect("a session id")
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_wait_names_each_blocker_and_a_table_an_open_alter_holds() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (first, second, altering) = (
        session(&*connection).await,
        session(&*connection).await,
        session(&*connection).await,
    );
    let (updating, reading) = (session(&*connection).await, session(&*connection).await);
    run_ok(
        &*first,
        "CREATE TABLE held (id int PRIMARY KEY, note int); INSERT INTO held VALUES (1, 0); CREATE TABLE plain (id int)",
    )
    .await;
    assert!(waits(&*connection).await.is_empty());
    for holder in [&first, &second] {
        run_ok(
            &**holder,
            "BEGIN TRANSACTION; SELECT * FROM held WITH (REPEATABLEREAD, ROWLOCK) WHERE id = 1",
        )
        .await;
    }
    run_ok(&*altering, "BEGIN TRANSACTION; ALTER TABLE plain ADD note int").await;

    let watching = async {
        let mut seen = Vec::new();
        for _ in 0..200 {
            seen = waits(&*connection).await;
            if seen.len() == 2 && seen.iter().all(|wait| wait.seconds.is_some_and(|waited| waited >= 1)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        for holder in [&first, &second, &altering] {
            run_ok(&**holder, "ROLLBACK").await;
        }
        seen
    };
    let (_, _, seen) = tokio::join!(
        run_ok(&*updating, "UPDATE held SET note = 1 WHERE id = 1"),
        run_ok(&*reading, "SELECT * FROM plain"),
        watching
    );

    assert_eq!(seen.len(), 2, "{seen:?}");
    let (updating, reading) = (number_of(&*updating).await, number_of(&*reading).await);
    let of = |id| seen.iter().find(|wait| wait.id == id).expect("the waiting session");
    let (update, read) = (of(updating), of(reading));
    let mut holders = [number_of(&*first).await, number_of(&*second).await];
    holders.sort_unstable();
    assert_eq!(update.blocked_by, holders);
    assert_eq!(update.relation.as_deref(), Some("dbo.held"));
    assert_eq!(update.lock_type.as_deref(), Some("KEY"));
    assert_eq!(update.mode.as_deref(), Some("X"));
    assert!(
        update.query.as_deref().is_some_and(|query| query.starts_with("UPDATE")),
        "{update:?}"
    );
    assert_eq!(read.blocked_by, [number_of(&*altering).await]);
    assert_eq!(read.relation.as_deref(), Some("dbo.plain"));
    assert_eq!(read.lock_type.as_deref(), Some("OBJECT"));
    assert_eq!(read.mode.as_deref(), Some("Sch-S"));
    assert!(seen.iter().all(|wait| wait.seconds.is_some_and(|waited| waited < 60)));
    assert!(seen.iter().all(|wait| wait.user.as_deref() == Some("sa")), "{seen:?}");
    assert!(
        seen.iter().all(|wait| wait.database.as_deref() == Some("master")),
        "{seen:?}"
    );
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_uptime_is_the_time_since_the_server_started() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let sql = dialect(&*connection).uptime_sql().expect("a statement");

    let result = connection
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the uptime");

    let uptime = uptime_seconds(&result).expect("whole seconds");
    assert!((0..600).contains(&uptime), "{uptime}");
}
