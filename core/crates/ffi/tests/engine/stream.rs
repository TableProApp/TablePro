use std::sync::Arc;
use std::time::Duration;

use tablepro_ffi::{
    CoreError, EngineOptions, EngineRowStream, EngineSession, EngineStreamPart, RunEvent, RunOutcome, RunSettings,
    TransactionStateTag, connect_engine,
};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::support::{as_admin, cell, connect, fixture_options, info, password, run, start};

const ROWS: u64 = 160_000;
const ROW_BYTES: u64 = 1_000;

// Joined, since one CONNECT BY this long runs out of the server's memory.
fn large() -> String {
    format!(
        "SELECT ROWNUM id, RPAD('x', {ROW_BYTES}, 'x') body FROM (SELECT 1 FROM dual CONNECT BY LEVEL <= 400), \
         (SELECT 1 FROM dual CONNECT BY LEVEL <= {})",
        ROWS / 400
    )
}

fn stream(session: &EngineSession, sql: &str, settings: RunSettings) -> Arc<EngineRowStream> {
    session.stream(sql.to_owned(), Vec::new(), settings)
}

// How many rows came, how many at most in one part, and how it ended.
async fn drained(stream: &EngineRowStream) -> (u64, u64, RunOutcome) {
    let (mut rows, mut most, mut end) = (0, 0, None);
    while let Some(part) = stream.next().await.unwrap() {
        match part {
            EngineStreamPart::Rows { rows: set } => {
                rows += set.row_count();
                most = most.max(set.row_count());
            }
            EngineStreamPart::Event {
                event: RunEvent::Finished { outcome, .. },
            } => end = Some(outcome),
            EngineStreamPart::Event { event } => assert!(!matches!(event, RunEvent::RowsAppended { .. })),
        }
    }
    (rows, most, end.expect("an end"))
}

async fn bytes_sent(admin: &EngineSession, sid: &str) -> u64 {
    let sql = format!(
        "SELECT TO_CHAR(s.value) FROM v$sesstat s JOIN v$statname n ON n.statistic# = s.statistic# \
         WHERE n.name = 'bytes sent via SQL*Net to client' AND s.sid = {sid}"
    );
    cell(admin, &sql).await.unwrap().parse().unwrap()
}

#[tokio::test]
#[ignore = "requires docker"]
async fn rows_come_as_the_app_takes_them() {
    let fixture = start().await;
    let session = connect(&fixture).await;
    let admin = as_admin(&fixture).await;
    let sid = cell(&session, "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual")
        .await
        .unwrap();
    let before = bytes_sent(&admin, &sid).await;

    let rows = stream(&session, &large(), RunSettings::default());
    while !matches!(rows.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
    tokio::time::sleep(Duration::from_secs(3)).await;
    let waiting = bytes_sent(&admin, &sid).await - before;
    assert!(
        waiting < ROWS * ROW_BYTES / 10,
        "the server sent {waiting} bytes nobody asked for"
    );

    let (taken, most, end) = drained(&rows).await;
    assert!(matches!(end, RunOutcome::Completed { .. }), "{end:?}");
    assert!(
        taken > ROWS * 9 / 10 && taken < ROWS,
        "{taken} rows after the first part"
    );
    assert!(most < ROWS / 10, "{most} rows at once");
    assert!(rows.next().await.unwrap().is_none());

    a_live_stream_has_the_session_to_itself(&session).await;
    a_stream_stops(&session).await;
    the_app_s_own_pace_is_not_the_server_s_time(&session).await;
    run(&session, "SELECT 1 FROM dual").await.completed();
}

async fn a_live_stream_has_the_session_to_itself(session: &EngineSession) {
    let live = stream(session, &large(), RunSettings::default());
    let overtaking = run(session, "SELECT 1 FROM dual").await;
    let codes = &overtaking.failure().codes;
    assert!(
        codes.iter().any(|code| code == "driver.editor_session_busy"),
        "{codes:?}"
    );
    while !matches!(live.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}

    let at_once = Duration::from_secs(5);
    let refusals: [Result<(), CoreError>; 3] = [
        tokio::time::timeout(at_once, session.begin(None)).await.unwrap(),
        tokio::time::timeout(at_once, session.use_schema("SYS".to_owned(), None))
            .await
            .unwrap(),
        tokio::time::timeout(at_once, session.held_state(None))
            .await
            .unwrap()
            .map(drop),
    ];
    for refusal in refusals {
        let codes = info(refusal.unwrap_err()).codes;
        assert!(
            codes.iter().any(|code| code == "driver.editor_session_busy"),
            "{codes:?}"
        );
    }
    session.ping(None).await.unwrap();
    assert!(matches!(
        live.next().await.unwrap(),
        Some(EngineStreamPart::Rows { .. })
    ));
}

async fn a_stream_stops(session: &EngineSession) {
    let stopped = stream(session, &large(), RunSettings::default());
    while !matches!(stopped.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
    stopped.cancel();
    let meanwhile = tokio::time::timeout(Duration::from_secs(60), run(session, "SELECT 1 FROM dual")).await;
    meanwhile
        .expect("the session is free before the stream is read")
        .completed();
    let (_, _, end) = drained(&stopped).await;
    assert!(matches!(end, RunOutcome::Cancelled), "{end:?}");

    let let_go = stream(session, &large(), RunSettings::default());
    while !matches!(let_go.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
    drop(let_go);
    let after = tokio::time::timeout(Duration::from_secs(60), run(session, "SELECT 1 FROM dual")).await;
    let after = after.expect("the session is free again");
    assert_eq!(after.completed(), TransactionStateTag::Idle);
}

async fn the_app_s_own_pace_is_not_the_server_s_time(session: &EngineSession) {
    let limited = RunSettings {
        timeout_ms: Some(4_000),
        ..RunSettings::default()
    };
    let sql = "SELECT LEVEL, RPAD('x', 1000, 'x') FROM dual CONNECT BY LEVEL <= 3000";
    let slow = stream(session, sql, limited.clone());
    while !matches!(slow.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (_, _, end) = drained(&slow).await;
    assert!(matches!(end, RunOutcome::Completed { .. }), "{end:?}");

    let endless = "SELECT COUNT(*) FROM all_objects a, all_objects b, all_objects c";
    let (_, _, end) = drained(&stream(session, endless, limited)).await;
    assert!(matches!(end, RunOutcome::TimedOut { .. }), "{end:?}");
}

// Passes on what comes for `port` until it is told to stop, and then keeps the connections open and says nothing.
async fn relay(port: u16) -> (u16, watch::Sender<bool>, JoinSet<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let own = listener.local_addr().unwrap().port();
    let (silence, silent) = watch::channel(false);
    let mut relaying = JoinSet::new();
    relaying.spawn(async move {
        let mut links = JoinSet::new();
        while let Ok((mut client, _)) = listener.accept().await {
            let mut silent = silent.clone();
            links.spawn(async move {
                let mut server = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                tokio::select! {
                    _ = copy_bidirectional(&mut client, &mut server) => return,
                    _ = silent.wait_for(|silent| *silent) => {}
                }
                std::future::pending::<()>().await;
            });
        }
    });
    (own, silence, relaying)
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_server_that_went_silent_confirms_no_stop() {
    let fixture = start().await;
    let (port, silence, _relaying) = relay(fixture.port()).await;
    let options = EngineOptions {
        tunnel_port: Some(port),
        ..fixture_options(&fixture)
    };
    let session = connect_engine(options, password(&fixture), None, None).await.unwrap();
    run(&session, "SELECT 1 FROM dual").await.completed();

    let limited = RunSettings {
        timeout_ms: Some(3_000),
        ..RunSettings::default()
    };
    let slow = stream(&session, "SELECT WORK_FOR(60) FROM dual", limited);
    tokio::time::sleep(Duration::from_secs(1)).await;
    silence.send(true).unwrap();

    let (_, _, end) = drained(&slow).await;
    assert_eq!(
        end,
        RunOutcome::TimedOut {
            server_cancelled: false
        }
    );
    assert!(session.is_lost());
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_slow_statement_does_not_hide_behind_rows_nobody_took() {
    let fixture = start().await;
    let session = connect(&fixture).await;
    let limited = RunSettings {
        timeout_ms: Some(2_000),
        ..RunSettings::default()
    };

    // The first fetch comes in batches of 256, 512 and 232 rows, and row 1500 is in the second.
    let sql = "SELECT CASE LEVEL WHEN 1500 THEN WORK_FOR(6) END FROM dual CONNECT BY LEVEL <= 2000";
    let slow = stream(&session, sql, limited);
    while !matches!(slow.next().await.unwrap(), Some(EngineStreamPart::Rows { .. })) {}
    tokio::time::sleep(Duration::from_secs(9)).await;

    let (_, _, end) = drained(&slow).await;
    assert!(matches!(end, RunOutcome::TimedOut { .. }), "{end:?}");
}
