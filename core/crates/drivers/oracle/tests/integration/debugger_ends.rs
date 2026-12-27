//! However a debug session ends, it says what happened to the routine's work and leaves no connection behind.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::debug::{DebugCommand, DebugError, DebugFailure, DebugRequest, DebugStop, DebugStopOutcome};
use tablepro_core::{
    Connection, DriverError, NetworkEndpoint, Transport, TransportError, TransportKind, TransportRoute,
    TransportStream, WriteKind,
};
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::OracleFixture;
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::test_liveness;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::debugger::{
    DBMS_DEBUG, JDWP, Protocol, allow_connecting_back, begin, debugged_over, debugger, endpoint, finished, grant,
    paused, prepare, request, unit,
};
use crate::support::{apply, scalar, setup, start, text};

const UNITS: &[&str] = &[
    "CREATE TABLE dbg_kept (note VARCHAR2(40))",
    "CREATE PROCEDURE dbg_keep IS
BEGIN
  INSERT INTO dbg_kept VALUES ('kept');
END;",
    "CREATE PROCEDURE dbg_turn IS
  n NUMBER := 0;
BEGIN
  LOOP
    n := n + 1;
  END LOOP;
END;",
];

const PROMPT: Duration = Duration::from_secs(4);

// Counts the streams a driver holds open.
#[derive(Debug)]
struct Counted {
    inner: DirectTcpTransport,
    open: Arc<()>,
}

struct CountedStream {
    inner: Box<dyn TransportStream>,
    _open: Arc<()>,
}

impl AsyncRead for CountedStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for CountedStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[async_trait]
impl Transport for Counted {
    fn service_endpoint(&self) -> &NetworkEndpoint {
        self.inner.service_endpoint()
    }

    fn kind(&self) -> TransportKind {
        self.inner.kind()
    }

    fn route(&self) -> TransportRoute {
        self.inner.route()
    }

    async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
        Ok(Box::new(CountedStream {
            inner: self.inner.open().await?,
            _open: self.open.clone(),
        }))
    }

    async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
        self.inner.reroute(endpoint).await
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        None
    }
}

struct Peer {
    connection: Arc<dyn Connection>,
    fault: Arc<FaultTransport>,
    open: Arc<()>,
}

impl Peer {
    fn open_streams(&self) -> usize {
        // One is held here and one by the transport.
        Arc::strong_count(&self.open) - 2
    }

    async fn closes_down_to(&self, streams: usize) {
        let asked = Instant::now();
        while self.open_streams() > streams {
            assert!(
                asked.elapsed() < PROMPT,
                "{} connections are open, not {streams}",
                self.open_streams()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn stalls(&self) {
        let asked = Instant::now();
        while self.fault.stalls_triggered() == 0 {
            assert!(asked.elapsed() < PROMPT, "nothing was sent to stall on");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn kept(&self) -> String {
        text(&scalar(self.connection.as_ref(), "SELECT COUNT(*) FROM dbg_kept").await)
    }
}

// The commit reached the server and its answer did not come back, so nobody may call it rolled back.
async fn an_unanswered_commit_is_not_called_a_rollback(peer: Peer, protocol: &'static Protocol) {
    let asked = request(&peer.connection, "DBG_KEEP", 0, &[], protocol).await;
    let streams = peer.open_streams();
    let session = begin(&peer.connection, asked).await;
    paused(session.first_stop().await);
    peer.fault.stall_reads_after_write_containing("COMMIT");
    let running = session.clone();
    let step = tokio::spawn(async move { running.perform(DebugCommand::Continue).await });
    peer.stalls().await;

    let asked = Instant::now();
    let outcome = session.stop().await;

    assert!(asked.elapsed() < PROMPT);
    let step = step.await.expect("the step ended");
    assert!(
        matches!(step, Ok(DebugStop::Failed(DebugFailure::ConnectionLost { .. }))),
        "{step:?}"
    );
    assert!(matches!(outcome, DebugStopOutcome::Unconfirmed { .. }), "{outcome:?}");
    assert_eq!(peer.kept().await, "1");
    peer.closes_down_to(streams).await;
}

async fn a_finished_routine_holds_no_connection(peer: Peer, protocol: &'static Protocol) {
    let asked = request(&peer.connection, "DBG_KEEP", 0, &[], protocol).await;
    let streams = peer.open_streams();
    let session = begin(&peer.connection, asked).await;
    paused(session.first_stop().await);
    assert_eq!(peer.open_streams(), streams + 2);
    finished(session.perform(DebugCommand::Continue).await);
    peer.closes_down_to(streams).await;
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);
}

async fn a_stop_closes_what_still_waits_for_an_answer(peer: Peer, protocol: &'static Protocol) {
    let keep = unit(&peer.connection, "DBG_KEEP").await;
    let asked = request(&peer.connection, "DBG_KEEP", 0, &[], protocol).await;
    let streams = peer.open_streams();
    let session = begin(&peer.connection, asked).await;
    paused(session.first_stop().await);
    peer.fault.stall_reads_after_write_containing("all_source");
    let reading = session.clone();
    let read = tokio::spawn(async move { reading.source(&keep).await });
    peer.stalls().await;

    session.stop().await;

    peer.closes_down_to(streams).await;
    assert_eq!(read.await.expect("the read ended"), Err(DebugError::Ended));
}

// Without ALTER SYSTEM nothing ends a routine that runs under DBMS_DEBUG, and its connection is given up all the same.
async fn a_stop_that_cannot_end_the_routine_closes_its_connections(peer: Peer, protocol: &'static Protocol) {
    let asked = request(&peer.connection, "DBG_TURN", 0, &[], protocol).await;
    let streams = peer.open_streams();
    let session = begin(&peer.connection, asked).await;
    paused(session.first_stop().await);
    let running = session.clone();
    let step = tokio::spawn(async move { running.perform(DebugCommand::Continue).await });
    tokio::time::sleep(Duration::from_secs(1)).await;

    let outcome = session.stop().await;

    peer.closes_down_to(streams).await;
    step.await.expect("the step ended").expect("an answer");
    let left = match outcome {
        DebugStopOutcome::Unconfirmed { session } => session,
        DebugStopOutcome::Ended => None,
    };
    if let Some(end) = left.and_then(|left| left.end_statement) {
        // So that it does not turn for the rest of the test. ORA-00031 only says that the session ends later.
        let _ = apply(peer.connection.as_ref(), WriteKind::SchemaChanges, &[&end]).await;
    }
}

async fn a_start_that_waits_can_be_cancelled(
    peer: Peer,
    protocol: &'static Protocol,
    waits_on: &'static str,
    startup: &'static [&'static str],
) {
    let asked = DebugRequest {
        startup: startup.iter().map(|sql| (*sql).to_owned()).collect(),
        ..request(&peer.connection, "DBG_KEEP", 0, &[], protocol).await
    };
    let streams = peer.open_streams();
    peer.fault.stall_reads_after_write_containing(waits_on);
    let cancel = CancellationToken::new();
    let (connection, cancelled) = (peer.connection.clone(), cancel.clone());
    let starting = tokio::spawn(async move { debugger(&connection).start_debug(asked, cancelled).await.err() });
    peer.stalls().await;

    cancel.cancel();

    let refusal = tokio::time::timeout(PROMPT, starting).await;
    let refusal = refusal.expect("the start ended").expect("the start ran");
    assert_eq!(refusal, Some(DebugError::Driver(DriverError::Cancelled)), "{waits_on}");
    peer.closes_down_to(streams).await;
}

struct Server(OracleFixture);

impl Server {
    // Each scenario breaks the transport it has.
    async fn peer(&self) -> Peer {
        let open = Arc::new(());
        let counted = Counted {
            inner: DirectTcpTransport::new(endpoint(&self.0).await, &test_liveness()),
            open: open.clone(),
        };
        let fault = Arc::new(FaultTransport::new(Arc::new(counted), &test_liveness()).expect("a transport"));
        Peer {
            connection: debugged_over(&self.0, fault.clone()).await,
            fault,
            open,
        }
    }
}

async fn ends(protocol: &'static Protocol) {
    let server = Server(start().await);
    grant(&server.0, &["GRANT DEBUG CONNECT SESSION TO tablepro"]).await;
    allow_connecting_back(&server.0).await;
    let connection = server.peer().await.connection;
    setup(connection.as_ref(), UNITS).await;
    prepare(&connection, "DBG_KEEP").await;
    prepare(&connection, "DBG_TURN").await;
    an_unanswered_commit_is_not_called_a_rollback(server.peer().await, protocol).await;
    a_finished_routine_holds_no_connection(server.peer().await, protocol).await;
    a_stop_closes_what_still_waits_for_an_answer(server.peer().await, protocol).await;
    for (waits_on, startup) in [
        ("current_session_id", &[][..]),
        ("quiet", &["BEGIN /* quiet */ NULL; END;"][..]),
    ] {
        a_start_that_waits_can_be_cancelled(server.peer().await, protocol, waits_on, startup).await;
    }
    a_stop_that_cannot_end_the_routine_closes_its_connections(server.peer().await, protocol).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_end_over_dbms_debug_leaves_nothing_behind() {
    ends(&DBMS_DEBUG).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_end_over_jdwp_leaves_nothing_behind() {
    ends(&JDWP).await;
}
