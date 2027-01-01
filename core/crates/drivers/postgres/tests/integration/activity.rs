//! The server's sessions, listed and acted on against a real server.

use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::admin::{
    ActivityDialect, LockWait, ProcessAction, ProcessActivity, ProcessList, ServerProcess, uptime_seconds,
};
use tablepro_core::{
    Connection, Credentials, EditorSession, QueryResult, RowLimit, RunEnd, TlsConfig, Value, WorkspaceSettings,
};
use tablepro_driver_postgres::PgDialect;
use tablepro_test_fixtures::PostgresFixture;
use tablepro_test_support::conformance::test_liveness;

use crate::support::{
    CALL, Events, connect, connect_with, direct, options_over, run, run_ok, session, setup, start, statement, text,
    within,
};

fn dialect(connection: &dyn Connection) -> PgDialect {
    PgDialect::new(connection.server_info())
}

fn read(dialect: &PgDialect, result: &QueryResult) -> Vec<ServerProcess> {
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
            tablepro_core::ResultEvent::ResultSetStarted { columns } => Some(columns),
            _ => None,
        })
        .expect("a result set");
    QueryResult::new(columns, events.rows())
}

async fn id_of(session: &dyn EditorSession) -> String {
    let answer = run_ok(session, "SELECT pg_backend_pid()").await.rows();
    text(&answer[0][0])
}

async fn act(admin: &dyn EditorSession, dialect: &PgDialect, action: ProcessAction, id: &str) -> bool {
    let sql = dialect
        .process_action_sql(action, &ServerProcess::new(id))
        .expect("a statement");
    let answer = run_ok(admin, &sql).await.rows();
    dialect.process_action_reached(answer.first().and_then(|row| row.first()))
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_statement_is_cancelled_and_its_session_stays() {
    // A SELECT runs through a cursor here, so the server would show its FETCH.
    const SLEEP: &str = "DO $$ BEGIN PERFORM pg_sleep(60); END $$";
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let dialect = dialect(&*connection);
    let (worker, admin) = (session(&*connection).await, session(&*connection).await);
    let id = id_of(&*worker).await;

    let cancelling = async {
        let process = listed_until(&*connection, &id, |process| {
            process.activity == ProcessActivity::Running
        })
        .await;
        assert_eq!(process.query.as_deref(), Some(SLEEP));
        assert!(process.takes(ProcessAction::Cancel));
        let again = read(&dialect, &result_of(&run_ok(&*admin, &dialect.processes_sql()).await));
        assert!(
            again.iter().any(|now| now.is_still(&process, ProcessAction::Cancel)),
            "the editor read the pool's session as another one: {again:?}"
        );
        assert!(act(&*admin, &dialect, ProcessAction::Cancel, &id).await);
        process
    };
    let ((summary, _), first) = tokio::join!(run(&*worker, SLEEP), cancelling);

    assert!(matches!(summary.end, RunEnd::Failed(_)), "{:?}", summary.end);
    assert_eq!(id_of(&*worker).await, id);

    let repeating = async {
        let next = listed_until(&*connection, &id, |process| {
            process.activity == ProcessActivity::Running
        })
        .await;
        assert_eq!(next.query, first.query);
        assert!(next.is_still(&first, ProcessAction::Terminate));
        assert!(
            !next.is_still(&first, ProcessAction::Cancel),
            "the same text run again read as the statement listed: {next:?}"
        );
        assert!(act(&*admin, &dialect, ProcessAction::Cancel, &id).await);
    };
    tokio::join!(run(&*worker, SLEEP), repeating);
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_session_left_in_a_transaction_is_ended() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let dialect = dialect(&*connection);
    let (worker, admin) = (session(&*connection).await, session(&*connection).await);
    let id = id_of(&*worker).await;
    run_ok(&*worker, "BEGIN").await;

    let process = listed_until(&*connection, &id, |process| {
        process.activity == ProcessActivity::IdleInTransaction
    })
    .await;

    assert!(!process.takes(ProcessAction::Cancel));
    assert!(act(&*admin, &dialect, ProcessAction::Terminate, &id).await);
    for _ in 0..200 {
        if !listed(&*connection).await.iter().any(|process| process.id == id) {
            assert!(
                !act(&*admin, &dialect, ProcessAction::Terminate, &id).await,
                "a session already gone was reached"
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the session outlived its end");
}

async fn connect_as(fixture: &PostgresFixture, name: &str, secret: &str) -> std::sync::Arc<dyn Connection> {
    let liveness = test_liveness();
    connect_with(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        Credentials::Password {
            username: name.to_owned(),
            password: SecretString::from(secret.to_owned()),
        },
        fixture.database(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_login_without_the_privilege_still_sees_who_is_connected() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(&*connection, &["CREATE ROLE watcher LOGIN PASSWORD 'watcher'"]).await;
    let worker = session(&*connection).await;
    let id = id_of(&*worker).await;

    let watcher = connect_as(&fixture, "watcher", "watcher").await;
    let seen = listed_until(&*watcher, &id, |_| true).await;

    assert!(seen.user.is_some() && seen.database.is_some(), "{seen:?}");
    assert_eq!(seen.state, None);
    assert_eq!(seen.activity, ProcessActivity::Other);
    assert!(
        !seen.takes(ProcessAction::Terminate) && !seen.takes(ProcessAction::Cancel),
        "{seen:?}"
    );
    let shown = listed(&*watcher).await;
    assert!(
        shown.iter().all(|process| process.user.is_some()),
        "the server's own background processes are listed: {shown:?}"
    );
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_replica_is_no_client_to_a_login_without_the_privilege() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(&*connection, &["CREATE ROLE watcher LOGIN PASSWORD 'watcher'"]).await;
    let receive = "mkdir -p /tmp/wal && chown postgres /tmp/wal && \
         (nohup gosu postgres pg_receivewal -U \"$POSTGRES_USER\" -D /tmp/wal >/tmp/wal.log 2>&1 &)";
    fixture.exec(&["sh", "-c", receive]).await.expect("pg_receivewal");
    let senders = statement("SELECT pid FROM pg_catalog.pg_stat_replication WHERE state = 'streaming'");
    let mut sender = None;
    for _ in 0..200 {
        let result = connection
            .query_bound(&senders, RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
            .expect("the replicas");
        sender = match result.cell(0, 0) {
            Some(Value::Int32(pid)) => Some(i64::from(*pid)),
            Some(Value::Int(pid)) => Some(*pid),
            _ => None,
        };
        if sender.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let sender = sender.expect("a replica that streams").to_string();

    let watcher = connect_as(&fixture, "watcher", "watcher").await;
    for reader in [&connection, &watcher] {
        let seen = listed(&**reader).await;
        assert!(!seen.iter().any(|process| process.id == sender), "{seen:?}");
    }
}

async fn waits(connection: &dyn Connection) -> Vec<LockWait> {
    let sql = dialect(connection).lock_waits_sql().expect("a statement");
    let result = connection
        .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the lock waits");
    LockWait::read(&result)
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_chain_of_waits_names_each_blocker_and_its_table() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        &*connection,
        &[
            "CREATE TABLE held (id int)",
            "CREATE ROLE watcher LOGIN PASSWORD 'watcher'",
        ],
    )
    .await;
    let mut sessions = Vec::new();
    for _ in 0..3 {
        sessions.push(session(&*connection).await);
    }
    let mut ids = Vec::new();
    for session in &sessions {
        ids.push(id_of(&**session).await);
    }
    let waiting = |count: usize| {
        let connection = connection.clone();
        async move {
            for _ in 0..200 {
                let seen = waits(&*connection).await;
                if seen.len() == count {
                    return seen;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("no {count} waits");
        }
    };
    assert!(waits(&*connection).await.is_empty());
    run_ok(&*sessions[0], "BEGIN; LOCK TABLE held IN ACCESS SHARE MODE").await;

    let watching = async {
        waiting(1).await;
        let queued = async {
            let seen = waiting(2).await;
            let watcher = connect_as(&fixture, "watcher", "watcher").await;
            let hidden = waits(&*watcher).await;
            run_ok(&*sessions[0], "ROLLBACK").await;
            (seen, hidden)
        };
        tokio::join!(run_ok(&*sessions[2], "SELECT * FROM held"), queued).1
    };
    let (_, (seen, hidden)) = tokio::join!(run_ok(&*sessions[1], "ALTER TABLE held ADD note text"), watching);

    let blocked: Vec<_> = seen.iter().map(|wait| (wait.id, wait.blocked_by.clone())).collect();
    let id_num = |id: &str| id.parse::<i64>().expect("a numeric pid");
    let expected = [
        (id_num(&ids[1]), vec![id_num(&ids[0])]),
        (id_num(&ids[2]), vec![id_num(&ids[1])]),
    ];
    assert_eq!(blocked, expected);
    assert_eq!(seen[0].relation.as_deref(), Some("held"));
    assert_eq!(seen[0].lock_type.as_deref(), Some("relation"));
    assert_eq!(seen[0].mode.as_deref(), Some("AccessExclusiveLock"));
    assert_eq!(seen[0].query.as_deref(), Some("ALTER TABLE held ADD note text"));
    assert!(seen.iter().all(|wait| wait.user.is_some() && wait.database.is_some()));
    assert_eq!(seen[0].seconds.is_some(), connection.server_info().major >= 14);
    let of_others: Vec<_> = hidden.iter().map(|wait| (wait.id, wait.blocked_by.clone())).collect();
    assert_eq!(of_others, blocked);
    assert_ne!(hidden[0].query, seen[0].query);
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

#[tokio::test]
#[ignore = "requires docker"]
async fn a_schema_ahead_of_the_catalog_changes_nothing() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let dialect = dialect(&*connection);
    let admin = session(&*connection).await;
    run_ok(
        &*admin,
        "CREATE SCHEMA shadow; \
         CREATE VIEW shadow.pg_stat_activity AS SELECT 1 AS pid; \
         CREATE VIEW shadow.pg_locks AS SELECT 1 AS pid; \
         CREATE FUNCTION shadow.pg_backend_pid() RETURNS int LANGUAGE sql AS 'SELECT 0'; \
         SET search_path = shadow, pg_catalog",
    )
    .await;

    let seen = read(&dialect, &result_of(&run_ok(&*admin, &dialect.processes_sql()).await));

    assert!(!seen.is_empty());
    assert!(
        seen.iter()
            .all(|process| process.id.parse::<i64>().is_ok_and(|id| id > 1)),
        "{seen:?}"
    );
    let waits = dialect.lock_waits_sql().expect("a statement");
    assert!(LockWait::read(&result_of(&run_ok(&*admin, &waits).await)).is_empty());
}

/// PostgreSQL lists a table the login may not read, which a compare
/// counts on before it drops one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_without_a_grant_lists_every_table() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(
        &*owner,
        &[
            "CREATE TABLE hidden (id int)",
            "CREATE ROLE watcher LOGIN PASSWORD 'watcher'",
        ],
    )
    .await;
    let watcher = connect_as(&fixture, "watcher", "watcher").await;
    let scope = tablepro_core::meta::ObjectScope::Schema("public".to_owned());

    let listed = watcher.list_objects(&scope, within(CALL)).await.expect("the objects");

    assert!(listed.iter().any(|object| object.name == "hidden"), "{listed:?}");
    let complete = watcher.lists_every_table(&scope, within(CALL)).await;
    assert!(complete.expect("an answer"));
}
