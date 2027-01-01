use std::time::Duration;

use tablepro_core::admin::{LockWait, ProcessAction, ProcessActivity, ProcessList, ServerProcess, uptime_seconds};
use tablepro_core::{Connection, DriverError, EditorSession, RowLimit, RunEnd, RunOptions, UserSql, WorkspaceSettings};
use tablepro_test_fixtures::OracleFixture;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, Events, connect, dial, fixture_options_as, run, run_ok, run_with, scalar, session, start, statement, text,
    within,
};

async fn administrator(fixture: &OracleFixture) -> std::sync::Arc<dyn Connection> {
    dial(fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    ))
    .await
    .expect("an administrator's connection")
}

async fn listed(connection: &dyn Connection) -> Result<Vec<ServerProcess>, DriverError> {
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("the engine lists its sessions");
    let result = connection
        .query_bound(
            &statement(&activity.processes_sql()),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await?;
    Ok(ProcessList::read(activity, &result).expect("a list with ids").processes)
}

async fn running(connection: &dyn Connection, marker: &str) -> ServerProcess {
    let seen = async {
        loop {
            let found = listed(connection)
                .await
                .expect("the sessions")
                .into_iter()
                .find(|process| {
                    process.activity == ProcessActivity::Running
                        && process.query.as_deref().is_some_and(|query| query.contains(marker))
                });
            if let Some(process) = found {
                return process;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(15), seen)
        .await
        .expect("the running statement")
}

fn action_sql(connection: &dyn Connection, action: ProcessAction, process: &ServerProcess) -> String {
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("the engine acts on its sessions");
    activity.process_action_sql(action, process).expect("a statement")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_running_statement_is_cancelled_and_its_session_ended() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let admin = administrator(&fixture).await;
    let acting = session(admin.as_ref()).await;
    let working = session(connection.as_ref()).await;

    // ALTER SYSTEM CANCEL SQL came with 18.
    if fixture.version().major() >= 18 {
        a_statement_is_cancelled(admin.as_ref(), acting.as_ref(), working.as_ref()).await;
    }

    let ended = async {
        let process = running(admin.as_ref(), "to_end").await;
        let sql = action_sql(admin.as_ref(), ProcessAction::Terminate, &process);
        run_ok(acting.as_ref(), &sql).await;
    };
    let (outcome, ()) = tokio::join!(
        working.run(
            UserSql::new("SELECT /* to_end */ work_for(120) FROM dual"),
            RunOptions::new(CancellationToken::new()),
            Box::new(Events::default()),
        ),
        ended
    );
    assert!(
        !matches!(&outcome, Ok(summary) if summary.end == RunEnd::Completed),
        "{outcome:?}"
    );
}

async fn a_statement_is_cancelled(admin: &dyn Connection, acting: &dyn EditorSession, working: &dyn EditorSession) {
    let cancelled = async {
        let process = running(admin, "to_cancel").await;
        assert_eq!(process.user.as_deref(), Some("TABLEPRO"));
        let sql = action_sql(admin, ProcessAction::Cancel, &process);
        run_ok(acting, &sql).await;
        sql
    };
    let ((summary, _), cancel_sql) = tokio::join!(
        run(working, "SELECT /* to_cancel */ work_for(120) FROM dual"),
        cancelled
    );
    assert_ne!(summary.end, RunEnd::Completed);
    run_ok(working, "SELECT 1 FROM dual").await;

    let (late, _) = run(acting, &cancel_sql).await;
    let dialect = admin.dialect();
    let activity = dialect.activity().expect("the engine acts on its sessions");
    assert!(
        matches!(&late.end, RunEnd::Failed(error) if activity.process_action_missed(error)),
        "{:?}",
        late.end
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_without_the_grant_gets_the_servers_own_refusal() {
    let fixture = start().await;
    let limited = dial(fixture_options_as(
        &fixture,
        &fixture.limited_credentials(),
        WorkspaceSettings::workspace(false),
    ))
    .await
    .expect("a connection");

    let refused = listed(limited.as_ref()).await.expect_err("no grant on the views");

    assert!(matches!(&refused, DriverError::Server(_)), "{refused:?}");
    let refused = waits(limited.as_ref()).await.expect_err("no grant on the views");
    assert!(matches!(&refused, DriverError::Server(_)), "{refused:?}");
    assert_eq!(text(&scalar(limited.as_ref(), "SELECT 1 FROM dual").await), "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_settings_and_the_counters_are_read() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let dialect = admin.dialect();
    let settings = dialect.settings().expect("the engine has settings");

    for (sql, name) in [
        (settings.variables_sql().expect("the parameters"), "open_cursors"),
        (settings.status_sql().expect("the counters"), "uptime_seconds"),
    ] {
        let read = admin
            .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
            .expect("the settings");
        let value = read
            .rows
            .iter()
            .find(|row| row.first().map(text).as_deref() == Some(name))
            .and_then(|row| row.get(1))
            .map(text);
        assert!(
            value.as_deref().is_some_and(|value| value.parse::<u64>().is_ok()),
            "{name}: {value:?}"
        );
    }
}

async fn waits(connection: &dyn Connection) -> Result<Vec<LockWait>, DriverError> {
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("the engine lists its sessions");
    let sql = activity.lock_waits_sql().expect("a statement");
    let result = connection
        .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await?;
    Ok(LockWait::read(&result))
}

// What is waiting once `count` sessions have for a second, or after 15 seconds whatever there is.
async fn waiting(connection: &dyn Connection, count: usize) -> Vec<LockWait> {
    let limit = Instant::now() + Duration::from_secs(15);
    loop {
        let seen = waits(connection).await.expect("the lock waits");
        let shown = seen.len() == count && seen.iter().all(|wait| wait.seconds.is_some_and(|waited| waited >= 1));
        if shown || Instant::now() >= limit {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn held_up() -> RunOptions {
    RunOptions::new(CancellationToken::new()).with_deadline(Some(Duration::from_secs(60)))
}

async fn id_of(session: &dyn EditorSession) -> i64 {
    let answer = run_ok(session, "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual").await;
    text(&answer.rows()[0][0]).parse().expect("a session id")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_wait_names_its_blocker_its_table_and_its_mode() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let admin = administrator(&fixture).await;
    let (holding, updating, locking) = (
        session(connection.as_ref()).await,
        session(connection.as_ref()).await,
        session(connection.as_ref()).await,
    );
    let (holder, updater, locker) = (
        id_of(holding.as_ref()).await,
        id_of(updating.as_ref()).await,
        id_of(locking.as_ref()).await,
    );
    run_ok(
        holding.as_ref(),
        "CREATE TABLE held (id NUMBER(5), note NUMBER(5)); INSERT INTO held VALUES (1, 0)",
    )
    .await;
    assert!(waits(admin.as_ref()).await.expect("no waits").is_empty());
    run_ok(
        holding.as_ref(),
        "SET TRANSACTION READ WRITE; UPDATE held SET note = 1 WHERE id = 1",
    )
    .await;

    // Whoever asks first gets the table first, and LOCK TABLE leaves a transaction open that the UPDATE would wait for.
    let locked = async {
        waiting(admin.as_ref(), 1).await;
        let watching = async {
            let seen = waiting(admin.as_ref(), 2).await;
            run_ok(holding.as_ref(), "ROLLBACK").await;
            seen
        };
        tokio::join!(
            run_with(locking.as_ref(), "LOCK TABLE held IN EXCLUSIVE MODE", held_up()),
            watching
        )
    };
    let ((updated, _), ((locked, _), seen)) = tokio::join!(
        run_with(updating.as_ref(), "UPDATE held SET note = 2 WHERE id = 1", held_up()),
        locked
    );

    assert_eq!(updated.end, RunEnd::Completed, "the UPDATE, after {seen:?}");
    assert_eq!(locked.end, RunEnd::Completed, "the LOCK TABLE, after {seen:?}");
    assert_eq!(seen.len(), 2, "{seen:?}");
    let of = |id| seen.iter().find(|wait| wait.id == id).expect("the waiting session");
    let (update, lock) = (of(updater), of(locker));
    assert_eq!(update.blocked_by, [holder]);
    assert_eq!(update.lock_type.as_deref(), Some("TX - row lock contention"));
    assert_eq!(lock.lock_type.as_deref(), Some("TM - contention"));
    assert!(lock.blocked_by == [holder] || lock.blocked_by == [updater], "{lock:?}");
    for wait in &seen {
        assert_eq!(wait.relation.as_deref(), Some("TABLEPRO.HELD"), "{wait:?}");
        assert_eq!(wait.mode.as_deref(), Some("Exclusive"), "{wait:?}");
        assert!(wait.seconds.is_some_and(|waited| waited < 60), "{wait:?}");
        assert_eq!(wait.user.as_deref(), Some("TABLEPRO"), "{wait:?}");
        assert!(
            wait.query.as_deref().is_some_and(|query| query.contains("held")),
            "{wait:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_uptime_is_the_time_since_the_server_started() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let dialect = admin.dialect();
    let activity = dialect.activity().expect("the engine lists its sessions");
    let sql = activity.uptime_sql().expect("a statement");

    let result = admin
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the uptime");

    let uptime = uptime_seconds(&result).expect("whole seconds");
    assert!((0..600).contains(&uptime), "{uptime}");
}
