//! The server's sessions, listed and acted on against real servers.

use std::time::Duration;

use tablepro_core::admin::{
    ActivityDialect, LockWait, ProcessAction, ProcessActivity, ProcessList, ServerProcess, uptime_seconds,
};
use tablepro_core::{Connection, DriverError, EditorSession, QueryResult, ResultEvent, RowLimit, RunEnd};
use tablepro_driver_mysql::{MySqlDialect, MySqlFlavour};
use tablepro_test_fixtures::{MysqlFlavour, MysqlOptions};

use crate::support::{
    CALL, Events, FLAVOURS, connect, connect_root, run, run_ok, session, session_scalar, start, start_with, statement,
    within,
};

fn dialect(flavour: MysqlFlavour, connection: &dyn Connection) -> MySqlDialect {
    let flavour = match flavour {
        MysqlFlavour::Mysql => MySqlFlavour::MySql,
        MysqlFlavour::Mariadb => MySqlFlavour::MariaDb,
    };
    MySqlDialect::new(flavour, connection.server_info())
}

fn read(dialect: &MySqlDialect, result: &QueryResult) -> Vec<ServerProcess> {
    ProcessList::read(dialect, result).expect("a list with ids").processes
}

async fn listed(dialect: &MySqlDialect, connection: &dyn Connection) -> Vec<ServerProcess> {
    let result = connection
        .query_bound(
            &statement(&dialect.processes_sql()),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("the process list");
    read(dialect, &result)
}

async fn listed_until(
    dialect: &MySqlDialect,
    connection: &dyn Connection,
    id: &str,
    seen: impl Fn(&ServerProcess) -> bool,
) -> ServerProcess {
    let shown = async {
        loop {
            if let Some(process) = listed(dialect, connection)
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

fn missed(dialect: &MySqlDialect, end: &RunEnd) -> bool {
    matches!(end, RunEnd::Failed(error) if dialect.process_action_missed(error))
}

async fn id_of(session: &dyn EditorSession) -> String {
    session_scalar(session, "SELECT CONNECTION_ID()").await
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_statement_is_cancelled_then_its_idle_session_ended() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        let dialect = dialect(flavour, &*connection);
        let (worker, admin) = (session(&*connection).await, session(&*connection).await);
        let id = id_of(&*worker).await;
        let kill = |action, process: &ServerProcess| dialect.process_action_sql(action, process).expect("a statement");

        let cancelling = async {
            let process = listed_until(&dialect, &*connection, &id, |process| {
                process.activity == ProcessActivity::Running
            })
            .await;
            assert_eq!(process.query.as_deref(), Some("SELECT SLEEP(60)"), "{flavour:?}");
            // A read that crosses a second's edge dates MySQL's statement one second off, and the next does not.
            let mut again = Vec::new();
            for _ in 0..3 {
                again = read(&dialect, &result_of(&run_ok(&*admin, &dialect.processes_sql()).await));
                if again.iter().any(|now| now.is_still(&process, ProcessAction::Cancel)) {
                    break;
                }
            }
            assert!(
                again.iter().any(|now| now.is_still(&process, ProcessAction::Cancel)),
                "{flavour:?}: the editor read the pool's session as another one: {again:?}"
            );
            run_ok(&*admin, &kill(ProcessAction::Cancel, &process)).await;
            process
        };
        // SLEEP answers 1 when it is cut short, and MariaDB fails the statement instead.
        let started = tokio::time::Instant::now();
        let (_, first) = tokio::join!(run(&*worker, "SELECT SLEEP(60)"), cancelling);
        assert!(started.elapsed() < Duration::from_secs(30), "{flavour:?}");
        assert_eq!(id_of(&*worker).await, id, "{flavour:?}");

        // MySQL tells two statements apart by the second each began.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let repeating = async {
            let next = listed_until(&dialect, &*connection, &id, |process| {
                process.activity == ProcessActivity::Running
            })
            .await;
            assert_eq!(next.query, first.query, "{flavour:?}");
            assert!(next.is_still(&first, ProcessAction::Terminate), "{flavour:?}");
            assert!(!next.is_still(&first, ProcessAction::Cancel), "{flavour:?}: {next:?}");
            if flavour == MysqlFlavour::Mariadb {
                let (late, _) = run(&*admin, &kill(ProcessAction::Cancel, &first)).await;
                assert!(missed(&dialect, &late.end), "{flavour:?}: {:?}", late.end);
            }
            run_ok(&*admin, &kill(ProcessAction::Cancel, &next)).await;
        };
        tokio::join!(run(&*worker, "SELECT SLEEP(60)"), repeating);

        let idle = listed_until(&dialect, &*connection, &id, |process| {
            process.activity == ProcessActivity::Idle
        })
        .await;
        assert!(!idle.takes(ProcessAction::Cancel), "{flavour:?}");
        run_ok(&*admin, &kill(ProcessAction::Terminate, &idle)).await;
        for attempt in 0.. {
            if !listed(&dialect, &*connection)
                .await
                .iter()
                .any(|process| process.id == id)
            {
                break;
            }
            assert!(attempt < 200, "{flavour:?}: the session outlived its end");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let (gone, _) = run(&*admin, &kill(ProcessAction::Terminate, &idle)).await;
        assert!(missed(&dialect, &gone.end), "{flavour:?}: {:?}", gone.end);
    }
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_thread_with_no_statement_takes_no_cancel() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        let dialect = dialect(flavour, &*connection);
        let admin = session(&*connection).await;
        run_ok(&*admin, "SET GLOBAL event_scheduler = ON").await;

        for attempt in 0.. {
            let seen = listed(&dialect, &*connection).await;
            if let Some(scheduler) = seen
                .iter()
                .find(|process| process.user.as_deref() == Some("event_scheduler"))
            {
                assert!(!scheduler.takes(ProcessAction::Cancel), "{flavour:?}: {scheduler:?}");
                break;
            }
            assert!(attempt < 200, "{flavour:?}: no event scheduler in {seen:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_replication_thread_takes_no_action() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        let dialect = dialect(flavour, &*connection);
        let admin = session(&*connection).await;
        let replicate = match flavour {
            MysqlFlavour::Mysql => [
                "CHANGE REPLICATION SOURCE TO SOURCE_HOST = '127.0.0.1', SOURCE_PORT = 1, SOURCE_USER = 'nobody'",
                "START REPLICA SQL_THREAD",
            ],
            MysqlFlavour::Mariadb => [
                "CHANGE MASTER TO MASTER_HOST = '127.0.0.1', MASTER_PORT = 1, MASTER_USER = 'nobody'",
                "START SLAVE SQL_THREAD",
            ],
        };
        for sql in replicate {
            run_ok(&*admin, sql).await;
        }
        if flavour == MysqlFlavour::Mariadb {
            run_ok(&*admin, "SET GLOBAL sql_mode = 'ORACLE,EMPTY_STRING_IS_NULL'").await;
        }
        let connection = connect_root(&fixture).await;
        let own = session(&*connection).await;
        let own = listed_until(&dialect, &*connection, &id_of(&*own).await, |_| true).await;
        assert!(own.takes(ProcessAction::Terminate), "{flavour:?}: {own:?}");

        for attempt in 0.. {
            let seen = listed(&dialect, &*connection).await;
            if let Some(thread) = seen
                .iter()
                .find(|process| process.user.as_deref() == Some("system user") && process.client.is_none())
            {
                assert!(!thread.takes(ProcessAction::Cancel), "{flavour:?}: {thread:?}");
                assert!(!thread.takes(ProcessAction::Terminate), "{flavour:?}: {thread:?}");
                break;
            }
            assert!(attempt < 200, "{flavour:?}: no replication thread in {seen:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
#[ignore = "requires docker"]
async fn an_account_without_the_privilege_reads_its_own_sessions() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        let account = connect(&fixture, false).await;
        let dialect = dialect(flavour, &*account);
        let (others, own) = (session(&*root).await, session(&*account).await);
        let (others, own) = (id_of(&*others).await, id_of(&*own).await);

        let seen = listed(&dialect, &*account).await;

        let listed_own = seen.iter().find(|process| process.id == own).expect("its own session");
        assert!(
            listed_own.takes(ProcessAction::Terminate),
            "{flavour:?}: {listed_own:?}"
        );
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let later = listed_until(&dialect, &*account, &own, |_| true).await;
        assert_eq!(later.session_key, listed_own.session_key, "{flavour:?}");
        assert!(
            !seen.iter().any(|process| process.id == others),
            "{flavour:?}: {seen:?}"
        );
        assert!(waits(&dialect, &*account).await.is_err(), "{flavour:?}");
    }
}

async fn waits(dialect: &MySqlDialect, connection: &dyn Connection) -> Result<Vec<LockWait>, DriverError> {
    let sql = dialect.lock_waits_sql().expect("a statement");
    let result = connection
        .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await?;
    Ok(LockWait::read(&result))
}

async fn thread_of(session: &dyn EditorSession) -> i64 {
    id_of(session).await.parse().expect("a thread id")
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_wait_names_its_blocker_its_table_and_its_time() {
    for flavour in FLAVOURS {
        let fixture = start_with(MysqlOptions::new(flavour).allowing_plaintext().in_time_zone("EST5")).await;
        let connection = connect_root(&fixture).await;
        let dialect = dialect(flavour, &*connection);
        let (holder, reader) = (session(&*connection).await, session(&*connection).await);
        let (updating, stuck, altering) = (
            session(&*connection).await,
            session(&*connection).await,
            session(&*connection).await,
        );
        run_ok(
            &*holder,
            "CREATE TABLE held (id int PRIMARY KEY, note int) ENGINE=InnoDB; INSERT INTO held VALUES (1, 0), (2, 0); \
             CREATE TABLE plain (id int) ENGINE=InnoDB",
        )
        .await;
        let gone = session(&*connection).await;
        run_ok(
            &*gone,
            "XA START 'gone'; UPDATE held SET note = 1 WHERE id = 2; XA END 'gone'; XA PREPARE 'gone'",
        )
        .await;
        gone.close().await;
        assert!(waits(&dialect, &*connection).await.expect("no waits").is_empty());
        run_ok(&*holder, "START TRANSACTION; UPDATE held SET note = 1 WHERE id = 1").await;
        run_ok(&*reader, "START TRANSACTION; SELECT * FROM plain").await;

        let watching = async {
            let mut seen = Vec::new();
            for _ in 0..40 {
                seen = waits(&dialect, &*connection).await.expect("the lock waits");
                if seen.len() == 3 && seen.iter().all(|wait| wait.seconds.is_some_and(|waited| waited >= 2)) {
                    break;
                }
                // InnoDB answers from its last snapshot until no one has read it for 100 ms.
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            run_ok(&*holder, "ROLLBACK; XA ROLLBACK 'gone'").await;
            run_ok(&*reader, "ROLLBACK").await;
            seen
        };
        let (_, _, _, seen) = tokio::join!(
            run_ok(&*updating, "UPDATE held SET note = 2 WHERE id = 1"),
            run_ok(&*stuck, "UPDATE held SET note = 2 WHERE id = 2"),
            run_ok(&*altering, "ALTER TABLE plain ADD note int"),
            watching
        );

        assert_eq!(seen.len(), 3, "{flavour:?}: {seen:?}");
        let (holder, reader) = (thread_of(&*holder).await, thread_of(&*reader).await);
        let (updating, stuck, altering) = (
            thread_of(&*updating).await,
            thread_of(&*stuck).await,
            thread_of(&*altering).await,
        );
        let of = |id| seen.iter().find(|wait| wait.id == id).expect("the waiting session");
        for wait in &seen {
            assert!(wait.seconds.is_some_and(|waited| waited < 60), "{flavour:?}: {wait:?}");
            assert_eq!(wait.user.as_deref(), Some("root"), "{flavour:?}");
            assert_eq!(wait.database.as_deref(), Some(fixture.database()), "{flavour:?}");
        }
        for (id, blocker) in [(updating, holder), (stuck, 0)] {
            let wait = of(id);
            assert_eq!(wait.blocked_by, [blocker], "{flavour:?}: {wait:?}");
            assert_eq!(wait.relation.as_deref(), Some("tablepro.held"), "{flavour:?}");
            assert_eq!(wait.lock_type.as_deref(), Some("RECORD"), "{flavour:?}");
            assert!(
                wait.mode.as_deref().is_some_and(|mode| mode.starts_with('X')),
                "{flavour:?}: {wait:?}"
            );
        }
        let wait = of(altering);
        assert_eq!(wait.lock_type.as_deref(), Some("table metadata lock"), "{flavour:?}");
        assert_eq!(
            wait.query.as_deref(),
            Some("ALTER TABLE plain ADD note int"),
            "{flavour:?}"
        );
        match flavour {
            MysqlFlavour::Mysql => {
                assert_eq!(wait.blocked_by, [reader]);
                assert_eq!(wait.relation.as_deref(), Some("tablepro.plain"));
                assert_eq!(wait.mode.as_deref(), Some("EXCLUSIVE"));
            }
            MysqlFlavour::Mariadb => assert!(wait.blocked_by.is_empty(), "{wait:?}"),
        }
    }
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_uptime_is_the_time_since_the_server_started() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        let sql = dialect(flavour, &*connection).uptime_sql().expect("a statement");

        let result = connection
            .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
            .expect("the uptime");

        let uptime = uptime_seconds(&result).expect("whole seconds");
        assert!((0..600).contains(&uptime), "{flavour:?}: {uptime}");
    }
}
