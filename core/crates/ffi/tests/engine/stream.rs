use std::sync::Arc;
use std::time::Duration;

use tablepro_ffi::{
    EngineRowStream, EngineSession, EngineStreamPart, RunEvent, RunOutcome, RunSettings, TransactionStateTag,
};

use crate::support::{as_admin, cell, connect, run, start};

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

    a_stream_stops(&session).await;
    the_app_s_own_pace_is_not_the_server_s_time(&session).await;
    run(&session, "SELECT 1 FROM dual").await.completed();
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
