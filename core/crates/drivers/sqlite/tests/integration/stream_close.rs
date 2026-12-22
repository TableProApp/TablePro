//! A streamed read opens the file on a connection of its own. Dropped
//! open, that connection closes the file on its worker thread after the
//! read has returned, and Windows then refuses to remove or reopen it, so
//! every way a read ends has to leave the file shut when it returns.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{CallOptions, DriverError, ReadStatement, ResultEvent, ResultSink, SinkFlow};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{TestFile, apply, statement};

/// A sink stuck on a slow disk: it stops the read at its first event,
/// then never answers, so the read outlives its cancel grace.
struct StuckSink(CancellationToken);

#[async_trait]
impl ResultSink for StuckSink {
    async fn accept(&mut self, _event: ResultEvent) -> SinkFlow {
        self.0.cancel();
        tokio::time::sleep(Duration::from_secs(600)).await;
        SinkFlow::Continue
    }
}

#[cfg(target_os = "linux")]
fn is_open(path: &Path) -> bool {
    let target = std::fs::canonicalize(path).unwrap();
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| std::fs::read_link(entry.path()).is_ok_and(|link| link == target))
}

// Nothing else may hold the file while it is opened with no sharing at all.
#[cfg(windows)]
fn is_open(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_err()
}

// macOS lists a process's files only through libproc, which these tests do not link; the Linux and Windows runs check.
#[cfg(not(any(target_os = "linux", windows)))]
fn is_open(_path: &Path) -> bool {
    false
}

async fn filled() -> TestFile {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (a)", "INSERT INTO t VALUES (1), (2), (3)"],
    )
    .await
    .unwrap();
    connection.close().await.unwrap();
    file
}

#[tokio::test]
async fn a_read_given_up_past_its_grace_returns_with_the_file_shut() {
    let file = filled().await;
    let connection = file.open().await;
    let cancel = CancellationToken::new();
    let started = Instant::now();

    let read = connection
        .stream_read(
            &ReadStatement::Generated(statement("SELECT a FROM t")),
            Box::new(StuckSink(cancel.clone())),
            CallOptions::new(None, cancel),
        )
        .await;
    let elapsed = started.elapsed();
    connection.close().await.unwrap();

    assert!(matches!(read, Err(DriverError::ConnectionLost { .. })), "{read:?}");
    assert!(elapsed < Duration::from_secs(5), "the read took {elapsed:?} to give up");
    assert!(!is_open(&file.path), "the read returned with the file still open");
}

#[tokio::test]
async fn a_read_stopped_while_it_opens_returns_with_the_file_shut() {
    let file = filled().await;
    let connection = file.open().await;

    for _ in 0..20 {
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            trigger.cancel();
        });
        let collected = crate::support::Collected::default();
        let read = connection
            .stream_read(
                &ReadStatement::Generated(statement("SELECT a FROM t")),
                collected.sink(),
                CallOptions::new(None, cancel),
            )
            .await;
        assert!(matches!(read, Ok(_) | Err(DriverError::Cancelled)), "{read:?}");
    }
    connection.close().await.unwrap();

    assert!(
        !is_open(&file.path),
        "a read stopped during its open left the file open"
    );
}

#[tokio::test]
async fn a_read_cancelled_before_it_starts_reads_as_cancelled_and_runs_nothing() {
    let file = filled().await;
    let connection = file.open().await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let collected = crate::support::Collected::default();

    let read = connection
        .stream_read(
            &ReadStatement::Generated(statement("SELECT a FROM t")),
            collected.sink(),
            CallOptions::new(None, cancel),
        )
        .await;
    connection.close().await.unwrap();

    assert!(matches!(read, Err(DriverError::Cancelled)), "{read:?}");
    assert!(collected.rows().is_empty(), "a cancelled read sent rows");
    assert!(!is_open(&file.path), "a cancelled read left the file open");
}
