use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::call_options::{CallOptions, deadline_elapsed};
use crate::engine_stop::{CallResource, EngineStop, StopDelivery, StopScope};
use crate::error::DriverError;
use crate::loss_phase::LossPhase;
use crate::session_fate::SessionFate;
use crate::stop_request::{StopReason, StopRequest};
use crate::timeout_phase::TimeoutPhase;
use crate::write_ledger::WriteLedger;
use crate::write_report::WriteReport;

/// Runs calls that own their connection until they finish.
///
/// Stopping a request is not the same as dropping the future that
/// awaits it. The server keeps working, and some clients borrow the
/// connection for the whole request, so nothing outside can interrupt
/// them. Each call therefore runs in a task that outlives its caller:
/// it carries the stop into the work, sends the engine's own stop where
/// there is one, and decides afterwards whether the connection is clean
/// enough to go back to the pool.
#[derive(Debug)]
pub struct OwnedCalls {
    tracker: TaskTracker,
    shutdown: CancellationToken,
    cancel_grace: Duration,
}

impl OwnedCalls {
    pub fn new(cancel_grace: Duration) -> Self {
        Self {
            tracker: TaskTracker::new(),
            shutdown: CancellationToken::new(),
            cancel_grace,
        }
    }

    /// Run a read. A stop that the engine acknowledges reads as what
    /// asked for it, not as the error the engine raised to report it.
    pub async fn run_read<R, S, T, W, Fut>(
        &self,
        options: CallOptions,
        resource: R,
        stop: Arc<S>,
        work: W,
    ) -> Result<T, DriverError>
    where
        R: CallResource,
        S: EngineStop,
        T: Send + 'static,
        W: FnOnce(R, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = (R, Result<T, DriverError>)> + Send + 'static,
    {
        self.read(options, resource, stop, work, None).await
    }

    /// Run a read on a connection opened for it alone, which `close`
    /// shuts once the work has settled, however it settled. Dropping
    /// such a connection closes its file on a thread of its own, some
    /// time after the call returned, and Windows then refuses to remove
    /// or reopen the file. `close` runs on a task of this tracker, so it
    /// outlives work given up past the grace, and a shutdown waits for
    /// it. After a stop the work gets half the grace and the close the
    /// rest, so the call still answers within its deadline plus the
    /// grace; a close slower than that goes on here without the caller.
    pub async fn run_read_then_close<R, S, T, W, Fut, C>(
        &self,
        options: CallOptions,
        resource: R,
        stop: Arc<S>,
        work: W,
        close: C,
    ) -> Result<T, DriverError>
    where
        R: CallResource,
        S: EngineStop,
        T: Send + 'static,
        W: FnOnce(R, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = (R, Result<T, DriverError>)> + Send + 'static,
        C: Future<Output = ()> + Send + 'static,
    {
        self.read(options, resource, stop, work, Some(Box::pin(close))).await
    }

    async fn read<R, S, T, W, Fut>(
        &self,
        options: CallOptions,
        resource: R,
        stop: Arc<S>,
        work: W,
        close: Option<Closing>,
    ) -> Result<T, DriverError>
    where
        R: CallResource,
        S: EngineStop,
        T: Send + 'static,
        W: FnOnce(R, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = (R, Result<T, DriverError>)> + Send + 'static,
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let abandon = resource.abandon_flag();
        let request = StopRequest::new();
        let running = work(resource, request.clone());
        let shutdown = self.shutdown.clone();
        let grace = self.cancel_grace;
        let work_grace = if close.is_some() { grace / 2 } else { grace };
        let cancel = options.cancel().clone();
        let tracker = self.tracker.clone();

        let spawned = self.tracker.spawn(async move {
            let deadline = options.deadline();
            let caller = options.cancel().clone();
            let settled = Supervisor {
                request,
                stop: stop.clone(),
                options,
                shutdown: shutdown.clone(),
                grace: work_grace,
                abandon,
                ledger: None,
            }
            .run(running)
            .await;
            if let Some(close) = close {
                // The work is over or dropped here, so nothing else holds the connection.
                let answer_by = settled
                    .stopped_at()
                    .map(|at| at + grace)
                    .or(deadline.map(|at| at + grace));
                wait_for_close(&tracker, close, answer_by, &caller, &shutdown, grace).await;
            }
            let outcome = match settled {
                Settled::Finished {
                    resource,
                    result,
                    stopped,
                    stop_settled,
                    ..
                } => {
                    let acknowledged = matches!(&result, Err(error) if stop.acknowledged(error));
                    let lost = matches!(&result, Err(DriverError::ConnectionLost { .. }));
                    release(
                        resource,
                        stop.delivery(),
                        stopped.is_some(),
                        acknowledged,
                        stop_settled,
                        lost,
                    );
                    match (stopped, acknowledged) {
                        (Some(StopReason::Cancelled | StopReason::Shutdown), true) => Err(DriverError::Cancelled),
                        (Some(StopReason::DeadlineElapsed), true) => Err(DriverError::Timeout {
                            phase: TimeoutPhase::Statement,
                            server_cancelled: true,
                        }),
                        _ => result,
                    }
                }
                Settled::Abandoned { .. } => Err(DriverError::ConnectionLost {
                    during: LossPhase::Statement,
                }),
            };
            let _ = sender.send(outcome);
        });

        // Dropping the caller is itself a cancel: the work is already
        // running on the server and has to be stopped, not forgotten. A
        // call that returns leaves the token alone, since the caller may
        // hand the same options to its next call.
        let guard = cancel.drop_guard();
        let received = receiver.await;
        drop(guard.disarm());
        match received {
            Ok(outcome) => outcome,
            Err(_) => {
                spawned.abort();
                Err(DriverError::ConnectionLost {
                    during: LossPhase::Statement,
                })
            }
        }
    }

    /// Run a write. The work reports its own outcome through the
    /// ledger, so its result passes through: only a write abandoned
    /// past the grace is classified here, from what the ledger saw.
    pub async fn run_write<R, S, W, Fut>(
        &self,
        options: CallOptions,
        resource: R,
        stop: Arc<S>,
        ledger: Arc<WriteLedger>,
        work: W,
    ) -> Result<WriteReport, DriverError>
    where
        R: CallResource,
        S: EngineStop,
        W: FnOnce(R, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = (R, Result<WriteReport, DriverError>)> + Send + 'static,
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let abandon = resource.abandon_flag();
        let request = StopRequest::new();
        let running = work(resource, request.clone());
        let shutdown = self.shutdown.clone();
        let grace = self.cancel_grace;
        let cancel = options.cancel().clone();
        let caller_ledger = ledger.clone();

        let spawned = self.tracker.spawn(async move {
            let settled = Supervisor {
                request,
                stop: stop.clone(),
                options,
                shutdown,
                grace,
                abandon,
                ledger: Some(ledger.clone()),
            }
            .run(running)
            .await;
            let outcome = match settled {
                Settled::Finished {
                    resource,
                    result,
                    stopped,
                    stop_settled,
                    ..
                } => {
                    let acknowledged = matches!(&result, Err(error) if stop.acknowledged(error));
                    let lost = matches!(&result, Err(DriverError::ConnectionLost { .. }));
                    release(
                        resource,
                        stop.delivery(),
                        stopped.is_some(),
                        acknowledged,
                        stop_settled,
                        lost,
                    );
                    result
                }
                // The connection is gone with the write half-sent, so
                // what is in the database comes from what the ledger
                // saw go out.
                Settled::Abandoned { reason, .. } => {
                    Err(ledger.interrupted(reason_error(reason), SessionFate::Discarded))
                }
            };
            let _ = sender.send(outcome);
        });

        let guard = cancel.drop_guard();
        let received = receiver.await;
        drop(guard.disarm());
        match received {
            Ok(outcome) => outcome,
            Err(_) => {
                spawned.abort();
                Err(caller_ledger.interrupted(
                    DriverError::ConnectionLost {
                        during: LossPhase::Statement,
                    },
                    SessionFate::Discarded,
                ))
            }
        }
    }

    /// Run work that has to finish even once its caller is gone, such as
    /// closing a connection the caller opened. A shutdown waits for it
    /// within the grace, as it does for a call.
    pub fn spawn_owned<F>(&self, work: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.tracker.spawn(work)
    }

    pub fn cancel_grace(&self) -> Duration {
        self.cancel_grace
    }

    /// Stop every call and wait out the grace for them to settle.
    pub async fn shutdown(&self) {
        self.shutdown.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(self.cancel_grace, self.tracker.wait()).await;
    }
}

type Closing = std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;

enum Settled<R, T> {
    Finished {
        resource: R,
        result: Result<T, DriverError>,
        stopped: Option<StopReason>,
        stopped_at: Option<Instant>,
        stop_settled: bool,
    },
    /// The work was still running when the grace ran out, so its
    /// connection went with it.
    Abandoned { reason: StopReason, at: Instant },
}

impl<R, T> Settled<R, T> {
    fn stopped_at(&self) -> Option<Instant> {
        match self {
            Self::Finished { stopped_at, .. } => *stopped_at,
            Self::Abandoned { at, .. } => Some(*at),
        }
    }
}

/// The close goes on its own tracked task, so it keeps running after the
/// call has answered. The call waits for it the grace at most, and no
/// later than `answer_by`, the stop or the deadline plus the grace, nor
/// past the grace after its caller or a shutdown stops it meanwhile.
async fn wait_for_close(
    tracker: &TaskTracker,
    close: Closing,
    answer_by: Option<Instant>,
    caller: &CancellationToken,
    shutdown: &CancellationToken,
    grace: Duration,
) {
    let (closed, done) = tokio::sync::oneshot::channel::<()>();
    tracker.spawn(async move {
        close.await;
        let _ = closed.send(());
    });
    let mut done = std::pin::pin!(done);
    let within = Instant::now() + grace;
    let bound = tokio::time::sleep_until(answer_by.map_or(within, |at| at.min(within)));
    let stopped = async {
        tokio::select! {
            () = caller.cancelled() => {}
            () = shutdown.cancelled() => {}
        }
        tokio::time::sleep(grace).await;
    };
    tokio::select! {
        _ = &mut done => {}
        () = bound => {}
        () = stopped => {}
    }
}

/// One call's whole context, so the supervisor reads as a sequence of
/// decisions rather than a long argument list.
struct Supervisor<S> {
    request: StopRequest,
    stop: Arc<S>,
    options: CallOptions,
    shutdown: CancellationToken,
    grace: Duration,
    abandon: Arc<AtomicBool>,
    ledger: Option<Arc<WriteLedger>>,
}

impl<S: EngineStop> Supervisor<S> {
    async fn run<R, T, Fut>(self, work: Fut) -> Settled<R, T>
    where
        Fut: Future<Output = (R, Result<T, DriverError>)> + Send,
    {
        let mut work = std::pin::pin!(work);
        let reason = tokio::select! {
            (resource, result) = &mut work => {
                return Settled::Finished { resource, result, stopped: None, stopped_at: None, stop_settled: false };
            }
            () = self.options.cancel().cancelled() => StopReason::Cancelled,
            () = self.shutdown.cancelled() => StopReason::Shutdown,
            () = deadline_elapsed(self.options.deadline()) => StopReason::DeadlineElapsed,
        };
        self.request.request(reason);

        let stopped_at = Instant::now();
        let until = stopped_at + self.grace;
        // A write holds its engine stop until the ledger says the write
        // can survive one: a stop that races a commit turns a knowable
        // outcome into an unknown one.
        let send_stop = matches!(self.stop.delivery(), StopDelivery::OutOfBand(_))
            && self.ledger.as_ref().is_none_or(|ledger| ledger.stop_permitted());
        let stop = self.stop.clone();
        let engine = async {
            if send_stop {
                let _ = stop.stop().await;
            }
        };
        let mut engine = std::pin::pin!(engine);
        let mut stop_settled = !send_stop;

        let finished = loop {
            tokio::select! {
                // The stop goes out first: work that is waiting on the
                // server cannot finish until the server has been told.
                biased;
                () = &mut engine, if !stop_settled => stop_settled = true,
                finished = &mut work => break Some(finished),
                () = tokio::time::sleep_until(until) => break None,
            }
        };

        match finished {
            Some((resource, result)) => {
                // A connection-scoped stop can still be in flight, and
                // it names the connection rather than the statement, so
                // it could hit whatever that connection runs next.
                if !stop_settled && self.stop.delivery() == StopDelivery::OutOfBand(StopScope::Connection) {
                    stop_settled = tokio::time::timeout_at(until, &mut engine).await.is_ok();
                }
                Settled::Finished {
                    resource,
                    result,
                    stopped: Some(reason),
                    stopped_at: Some(stopped_at),
                    stop_settled,
                }
            }
            None => {
                self.abandon.store(true, Ordering::SeqCst);
                Settled::Abandoned { reason, at: stopped_at }
            }
        }
    }
}

/// Give the connection back, or take it out of the pool when it may not
/// be clean.
fn release<R: CallResource>(
    resource: R,
    delivery: StopDelivery,
    stopped: bool,
    acknowledged: bool,
    stop_settled: bool,
    lost: bool,
) {
    let discard = match delivery {
        StopDelivery::OutOfBand(StopScope::Connection) if stopped => !(acknowledged && stop_settled),
        _ => lost,
    };
    if discard {
        resource.discard();
    }
}

fn reason_error(reason: StopReason) -> DriverError {
    match reason {
        StopReason::Cancelled => DriverError::Cancelled,
        StopReason::DeadlineElapsed => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        StopReason::Shutdown => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use async_trait::async_trait;

    use super::*;
    use crate::server_diagnostics::{ServerCode, ServerDiagnostics};

    #[derive(Debug)]
    struct Connection {
        abandon: Arc<AtomicBool>,
        discarded: Arc<AtomicBool>,
    }

    impl Connection {
        fn new() -> (Self, Arc<AtomicBool>, Arc<AtomicBool>) {
            let abandon = Arc::new(AtomicBool::new(false));
            let discarded = Arc::new(AtomicBool::new(false));
            (
                Self {
                    abandon: abandon.clone(),
                    discarded: discarded.clone(),
                },
                abandon,
                discarded,
            )
        }
    }

    impl CallResource for Connection {
        fn abandon_flag(&self) -> Arc<AtomicBool> {
            self.abandon.clone()
        }

        fn discard(self) {
            self.discarded.store(true, Ordering::SeqCst);
        }
    }

    struct Engine {
        delivery: StopDelivery,
        takes: Duration,
        sent: Arc<AtomicUsize>,
        settled: Arc<AtomicUsize>,
    }

    impl Engine {
        fn new(delivery: StopDelivery) -> (Arc<Self>, Arc<AtomicUsize>) {
            let (engine, sent, _settled) = Self::taking(delivery, Duration::ZERO);
            (engine, sent)
        }

        /// An engine whose stop takes `takes` to be acknowledged, as a
        /// cancel request on a second connection does.
        fn taking(delivery: StopDelivery, takes: Duration) -> (Arc<Self>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
            let sent = Arc::new(AtomicUsize::new(0));
            let settled = Arc::new(AtomicUsize::new(0));
            (
                Arc::new(Self {
                    delivery,
                    takes,
                    sent: sent.clone(),
                    settled: settled.clone(),
                }),
                sent,
                settled,
            )
        }
    }

    #[async_trait]
    impl EngineStop for Engine {
        fn delivery(&self) -> StopDelivery {
            self.delivery
        }

        async fn stop(&self) -> Result<(), DriverError> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            if !self.takes.is_zero() {
                tokio::time::sleep(self.takes).await;
            }
            self.settled.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn acknowledged(&self, error: &DriverError) -> bool {
            matches!(error, DriverError::Server(diagnostics) if diagnostics.sqlstate() == Some("57014"))
        }
    }

    fn cancelled_by_server() -> DriverError {
        DriverError::reported(ServerDiagnostics::new(
            Some(ServerCode::SqlState("57014".to_owned())),
            "canceling statement due to user request",
        ))
    }

    fn options(deadline: Option<Instant>, cancel: &CancellationToken) -> CallOptions {
        CallOptions::new(deadline, cancel.clone())
    }

    fn cancel_after(cancel: &CancellationToken, after: Duration) {
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            trigger.cancel();
        });
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_caller_future_still_calls_stop() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Statement));
        let cancel = CancellationToken::new();

        // The timeout polls the call once, so its work is running, and
        // then drops it the way a closed tab drops its future.
        let dropped = tokio::time::timeout(
            Duration::from_millis(5),
            calls.run_read::<_, _, u8, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
            ),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(10)).await;

        assert!(dropped.is_err(), "the call finished before it could be dropped");
        assert!(cancel.is_cancelled(), "dropping the caller did not cancel the call");
        assert_eq!(
            sent.load(Ordering::SeqCst),
            1,
            "the server was left running a call nobody waits for"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn connection_scope_waits_for_stop_before_release() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, discarded) = Connection::new();
        let stop_takes = Duration::from_millis(200);
        let (engine, _sent, settled) = Engine::taking(StopDelivery::OutOfBand(StopScope::Connection), stop_takes);
        let cancel = CancellationToken::new();
        cancel_after(&cancel, Duration::from_millis(10));
        let started = Instant::now();

        let answer = calls
            .run_read::<_, _, u8, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
            )
            .await;

        assert!(matches!(answer, Err(DriverError::Cancelled)), "got {answer:?}");
        assert_eq!(
            settled.load(Ordering::SeqCst),
            1,
            "the connection went back while a stop naming it was still out"
        );
        assert!(
            started.elapsed() >= stop_takes,
            "the call returned before its stop settled"
        );
        assert!(
            !discarded.load(Ordering::SeqCst),
            "a connection whose stop was acknowledged and settled was thrown away"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn statement_scope_releases_immediately() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, discarded) = Connection::new();
        let stop_takes = Duration::from_millis(200);
        let (engine, sent, _settled) = Engine::taking(StopDelivery::OutOfBand(StopScope::Statement), stop_takes);
        let cancel = CancellationToken::new();
        cancel_after(&cancel, Duration::from_millis(10));
        let started = Instant::now();

        let answer = calls
            .run_read::<_, _, u8, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
            )
            .await;

        assert!(matches!(answer, Err(DriverError::Cancelled)), "got {answer:?}");
        assert_eq!(sent.load(Ordering::SeqCst), 1, "the engine's own stop was not sent");
        assert!(
            started.elapsed() < stop_takes,
            "a stop that names only the statement held the connection back"
        );
        assert!(
            !discarded.load(Ordering::SeqCst),
            "a statement-scoped stop discarded the connection"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn in_band_delivery_cancels_stop_request_and_never_calls_stop() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, discarded) = Connection::new();
        let (engine, sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        cancel_after(&cancel, Duration::from_millis(10));

        let answer = calls
            .run_read(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Ok(stop.reason()))
                },
            )
            .await;

        assert_eq!(
            answer.ok().flatten(),
            Some(StopReason::Cancelled),
            "the work never saw why it was stopped"
        );
        assert_eq!(
            sent.load(Ordering::SeqCst),
            0,
            "an in-band engine was sent an out-of-band stop"
        );
        assert!(!discarded.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_call_that_finishes_gives_its_answer_and_keeps_the_connection() {
        let calls = OwnedCalls::new(Duration::from_secs(1));
        let (connection, _abandon, discarded) = Connection::new();
        let (engine, sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Connection));
        let cancel = CancellationToken::new();

        let answer = calls
            .run_read(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move { (resource, Ok(7)) },
            )
            .await;

        assert_eq!(answer.expect("the answer"), 7);
        assert!(
            !discarded.load(Ordering::SeqCst),
            "a finished call discarded its connection"
        );
        assert_eq!(
            sent.load(Ordering::SeqCst),
            0,
            "a stop was sent for a call that finished"
        );
    }

    /// One operation hands the same options to each of its calls, as a
    /// page does for its columns, its row identity and its rows.
    #[tokio::test]
    async fn a_finished_call_leaves_the_callers_options_usable() {
        let calls = OwnedCalls::new(Duration::from_secs(1));
        let (engine, _sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Statement));
        let cancel = CancellationToken::new();
        let shared = options(None, &cancel);

        let first = calls
            .run_read(
                shared.clone(),
                Connection::new().0,
                engine.clone(),
                |resource, _stop| async move { (resource, Ok(1)) },
            )
            .await;
        let write = calls
            .run_write(
                shared.clone(),
                Connection::new().0,
                engine.clone(),
                Arc::new(WriteLedger::new(crate::write_ledger::WriteAtomicity::Transactional)),
                |resource, _stop| async move { (resource, Ok(WriteReport::default())) },
            )
            .await;
        let second = calls
            .run_read(shared, Connection::new().0, engine, |resource, _stop| async move {
                (resource, Ok(2))
            })
            .await;

        assert_eq!(first.expect("the first call"), 1);
        assert!(write.is_ok(), "{write:?}");
        assert_eq!(second.expect("a later call with the same options"), 2);
        assert!(!cancel.is_cancelled(), "a finished call cancelled its caller's token");
    }

    #[tokio::test(start_paused = true)]
    async fn a_deadline_stops_the_work_and_reads_as_a_timeout() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, discarded) = Connection::new();
        let (engine, sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Statement));
        let cancel = CancellationToken::new();
        let deadline = Instant::now() + Duration::from_millis(100);

        let answer = calls
            .run_read::<_, _, u8, _, _>(
                options(Some(deadline), &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
            )
            .await;

        assert!(
            matches!(
                answer,
                Err(DriverError::Timeout {
                    phase: TimeoutPhase::Statement,
                    server_cancelled: true
                })
            ),
            "got {answer:?}"
        );
        assert_eq!(sent.load(Ordering::SeqCst), 1, "the engine's own stop was not sent");
        assert!(
            !discarded.load(Ordering::SeqCst),
            "a statement-scoped stop discarded the connection"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_call_reads_as_cancelled_not_as_the_engines_error() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trigger.cancel();
        });

        let answer = calls
            .run_read::<_, _, u8, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
            )
            .await;

        assert!(matches!(answer, Err(DriverError::Cancelled)), "got {answer:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn work_that_ignores_the_stop_loses_its_connection() {
        let calls = OwnedCalls::new(Duration::from_millis(50));
        let (connection, abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trigger.cancel();
        });

        let answer = calls
            .run_read::<_, _, u8, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    (resource, Ok(1))
                },
            )
            .await;

        assert!(
            matches!(
                answer,
                Err(DriverError::ConnectionLost {
                    during: LossPhase::Statement
                })
            ),
            "got {answer:?}"
        );
        assert!(
            abandon.load(Ordering::SeqCst),
            "the pool was not told to reject the connection"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_scoped_stop_that_may_still_land_takes_the_connection_with_it() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Connection));
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trigger.cancel();
        });

        // The work finishes on its own rather than by acknowledging the
        // stop, so the stop is still out there with this connection's
        // name on it.
        let answer = calls
            .run_read(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    (resource, Ok(3))
                },
            )
            .await;

        assert_eq!(answer.expect("the answer"), 3);
        assert!(
            discarded.load(Ordering::SeqCst),
            "a connection a stop may still hit went back to the pool"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_lost_past_the_grace_reports_what_the_ledger_saw() {
        let calls = OwnedCalls::new(Duration::from_millis(50));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let ledger = Arc::new(WriteLedger::new(crate::write_ledger::WriteAtomicity::Transactional));
        ledger.statement_confirmed(0);
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trigger.cancel();
        });

        let answer = calls
            .run_write(
                options(None, &cancel),
                connection,
                engine,
                ledger.clone(),
                |resource, _stop| async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    (resource, Ok(WriteReport::default()))
                },
            )
            .await;

        assert!(
            matches!(answer, Err(DriverError::RolledBack { .. })),
            "a write lost before its commit did not report a rollback: {answer:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_holds_its_engine_stop_while_a_statement_is_in_flight() {
        let calls = OwnedCalls::new(Duration::from_millis(50));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Connection));
        let ledger = Arc::new(WriteLedger::new(
            crate::write_ledger::WriteAtomicity::StatementByStatement,
        ));
        ledger.statement_sending(0);
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            trigger.cancel();
        });

        let _ = calls
            .run_write(
                options(None, &cancel),
                connection,
                engine,
                ledger,
                |resource, _stop| async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    (resource, Ok(WriteReport::default()))
                },
            )
            .await;

        assert_eq!(
            sent.load(Ordering::SeqCst),
            0,
            "a statement that cannot be taken back was stopped anyway"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_stops_the_calls_that_are_still_running() {
        let calls = Arc::new(OwnedCalls::new(Duration::from_millis(50)));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();

        let running = {
            let calls = calls.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                calls
                    .run_read::<_, _, u8, _, _>(
                        CallOptions::new(None, cancel),
                        connection,
                        engine,
                        |resource, stop| async move {
                            stop.requested().await;
                            (resource, Err(cancelled_by_server()))
                        },
                    )
                    .await
            })
        };

        tokio::time::sleep(Duration::from_millis(10)).await;
        calls.shutdown().await;

        let answer = running.await.expect("the call finished");
        assert!(matches!(answer, Err(DriverError::Cancelled)), "got {answer:?}");
    }
    /// The close a call owns, which records when it ended.
    fn closing(
        takes: Duration,
    ) -> (
        impl Future<Output = ()> + Send + 'static,
        Arc<std::sync::Mutex<Option<Instant>>>,
    ) {
        let ended = Arc::new(std::sync::Mutex::new(None));
        let recorded = ended.clone();
        let close = async move {
            tokio::time::sleep(takes).await;
            if let Ok(mut ended) = recorded.lock() {
                *ended = Some(Instant::now());
            }
        };
        (close, ended)
    }

    fn ended_at(ended: &std::sync::Mutex<Option<Instant>>) -> Option<Instant> {
        ended.lock().ok().and_then(|ended| *ended)
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_that_finishes_answers_once_its_close_has_ended() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::OutOfBand(StopScope::Statement));
        let cancel = CancellationToken::new();
        let (close, ended) = closing(Duration::from_millis(30));

        let answer = calls
            .run_read_then_close(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move { (resource, Ok(7)) },
                close,
            )
            .await;
        let returned = Instant::now();

        assert_eq!(answer.expect("the answer"), 7);
        assert!(
            ended_at(&ended).is_some_and(|ended| ended <= returned),
            "the read answered before its connection was closed"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_given_up_past_its_grace_closes_before_it_answers() {
        let grace = Duration::from_millis(100);
        let calls = OwnedCalls::new(grace);
        let (connection, abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        cancel_after(&cancel, Duration::from_millis(10));
        let started = Instant::now();
        let (close, ended) = closing(Duration::from_millis(20));

        let answer = calls
            .run_read_then_close::<_, _, u8, _, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move {
                    // A sink blocked on a slow disk, which no stop reaches.
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    (resource, Ok(1))
                },
                close,
            )
            .await;
        let returned = Instant::now();

        assert!(
            matches!(
                answer,
                Err(DriverError::ConnectionLost {
                    during: LossPhase::Statement
                })
            ),
            "got {answer:?}"
        );
        assert!(
            abandon.load(Ordering::SeqCst),
            "the pool was not told to reject the connection"
        );
        assert!(
            ended_at(&ended).is_some_and(|ended| ended <= returned),
            "the read answered with its connection still open"
        );
        assert!(
            returned - started <= Duration::from_millis(10) + grace,
            "the read answered past its stop plus the grace"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_close_slower_than_the_grace_goes_on_and_a_shutdown_waits_for_it() {
        let grace = Duration::from_millis(100);
        let calls = OwnedCalls::new(grace);
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        cancel_after(&cancel, Duration::from_millis(10));
        let started = Instant::now();
        let (close, ended) = closing(Duration::from_millis(150));

        let answer = calls
            .run_read_then_close::<_, _, u8, _, _, _>(
                options(None, &cancel),
                connection,
                engine,
                |resource, stop| async move {
                    stop.requested().await;
                    (resource, Err(cancelled_by_server()))
                },
                close,
            )
            .await;
        let returned = Instant::now();

        assert!(matches!(answer, Err(DriverError::Cancelled)), "got {answer:?}");
        assert!(
            returned - started <= Duration::from_millis(10) + grace,
            "the read waited on its close past the stop plus the grace"
        );
        assert!(ended_at(&ended).is_none(), "the close ended sooner than it takes");
        calls.shutdown().await;
        assert!(ended_at(&ended).is_some(), "a shutdown left a call's close running");
    }
    #[tokio::test(start_paused = true)]
    async fn a_stop_after_the_read_bounds_the_wait_for_its_close() {
        let grace = Duration::from_millis(100);
        let calls = OwnedCalls::new(grace);
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        let started = Instant::now();
        cancel_after(&cancel, Duration::from_millis(10));
        let (close, ended) = closing(Duration::from_secs(600));

        let answer = calls
            .run_read_then_close(
                options(Some(started + Duration::from_secs(1800)), &cancel),
                connection,
                engine,
                |resource, _stop| async move { (resource, Ok(3)) },
                close,
            )
            .await;
        let returned = Instant::now();

        assert_eq!(answer.expect("the answer"), 3);
        assert!(ended_at(&ended).is_none(), "the close ended sooner than it takes");
        assert!(
            returned - started <= Duration::from_millis(10) + grace,
            "the read waited on its close past the stop plus the grace"
        );
    }
    #[tokio::test(start_paused = true)]
    async fn a_read_with_no_deadline_waits_for_its_close_the_grace_at_most() {
        let grace = Duration::from_millis(100);
        let calls = OwnedCalls::new(grace);
        let (connection, _abandon, _discarded) = Connection::new();
        let (engine, _sent) = Engine::new(StopDelivery::InBand);
        let cancel = CancellationToken::new();
        let started = Instant::now();
        let (close, ended) = closing(Duration::from_secs(600));

        let answer = calls
            .run_read_then_close(
                options(None, &cancel),
                connection,
                engine,
                |resource, _stop| async move { (resource, Ok(5)) },
                close,
            )
            .await;

        assert_eq!(answer.expect("the answer"), 5);
        assert!(ended_at(&ended).is_none(), "the close ended sooner than it takes");
        assert!(
            started.elapsed() <= grace,
            "the read waited on its close past the grace"
        );
    }
}
