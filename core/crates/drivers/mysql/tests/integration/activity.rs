//! The server's sessions, listed and acted on against real servers.

use std::time::Duration;

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessActivity, ProcessList, ServerProcess};
use tablepro_core::{Connection, EditorSession, QueryResult, ResultEvent, RowLimit, RunEnd};
use tablepro_driver_mysql::{MySqlDialect, MySqlFlavour};
use tablepro_test_fixtures::MysqlFlavour;

use crate::support::{
    CALL, Events, FLAVOURS, connect, connect_root, run, run_ok, session, session_scalar, start, statement, within,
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
    id: i64,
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

async fn id_of(session: &dyn EditorSession) -> i64 {
    session_scalar(session, "SELECT CONNECTION_ID()")
        .await
        .parse()
        .expect("a connection id")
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
            let process = listed_until(&dialect, &*connection, id, |process| {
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
            let next = listed_until(&dialect, &*connection, id, |process| {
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

        let idle = listed_until(&dialect, &*connection, id, |process| {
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
        let own = listed_until(&dialect, &*connection, id_of(&*own).await, |_| true).await;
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
        let later = listed_until(&dialect, &*account, own, |_| true).await;
        assert_eq!(later.session_key, listed_own.session_key, "{flavour:?}");
        assert!(
            !seen.iter().any(|process| process.id == others),
            "{flavour:?}: {seen:?}"
        );
    }
}
