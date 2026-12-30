use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    ByteLimitSink, CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunEnd, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::editor_run::{EditorRun, Halt, Interrupt, Stop};
use crate::endpoint::D1Endpoint;

/// One editor tab's session.
///
/// D1 keeps nothing between two requests: no transaction, no temporary
/// table, no setting. So a session holds no connection of its own, each
/// run is a request on its own, and the transaction state is always idle.
/// The session exists only to run one statement at a time.
pub(crate) struct D1EditorSession {
    id: EditorSessionId,
    endpoint: Arc<D1Endpoint>,
    status: Arc<EditorSessionStatus>,
    statement_timeout: Option<Duration>,
    read_only: bool,
    shutdown: CancellationToken,
}

impl D1EditorSession {
    /// Open with one trivial question, so a database the token cannot
    /// reach fails here rather than on the first run.
    pub(crate) async fn open(
        endpoint: Arc<D1Endpoint>,
        options: EditorSessionOptions,
        read_only: bool,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let bound = endpoint.liveness().connect_timeout + endpoint.liveness().login_timeout;
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            opened = endpoint.check(bound) => opened,
        };
        if let Err(error) = opened {
            return Err(endpoint.explain(error).await);
        }
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            status: Arc::new(EditorSessionStatus::new()),
            statement_timeout: options.statement_timeout,
            read_only,
            shutdown: CancellationToken::new(),
        }))
    }
}

/// The REST API has no cancel, so a run past its deadline ran to the end
/// on the server. A link that still answers says the session is fine.
async fn timed_out(endpoint: &D1Endpoint) -> Result<RunEnd, DriverError> {
    match endpoint.check(endpoint.liveness().cancel_grace).await {
        Err(error) if error.means_link_lost() => Err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }),
        _ => Ok(RunEnd::TimedOut {
            server_cancelled: false,
        }),
    }
}

#[async_trait]
impl EditorSession for D1EditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    /// The run goes on a task of its own, so dropping the caller is a
    /// cancel: the task sees it, stops waiting on the request and settles
    /// the session.
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let endpoint = self.endpoint.clone();
        let status = self.status.clone();
        let shutdown = self.shutdown.clone();
        let read_only = self.read_only;
        let statement_timeout = self.statement_timeout;
        let running = tokio::spawn(async move {
            let started = Instant::now();
            let deadline = options.deadline.or(statement_timeout).map(|limit| started + limit);
            // D1 holds the whole set before it answers, so the byte limit
            // is applied here rather than by stopping the server.
            let mut sink: Box<dyn ResultSink> = Box::new(ByteLimitSink::new(sink, options.byte_limit));
            let run = EditorRun {
                endpoint: endpoint.clone(),
                read_only,
                stop: Stop {
                    cancel: options.cancel.clone(),
                    shutdown: shutdown.clone(),
                    deadline,
                },
            };
            let end = match run.run(&sql, &options, sink.as_mut()).await {
                Ok(()) => RunEnd::Completed,
                Err(Halt::Failed(error)) => RunEnd::Failed(error),
                Err(Halt::Stopped(Interrupt::Cancelled)) => RunEnd::Cancelled,
                Err(Halt::Stopped(Interrupt::DeadlineElapsed)) => match timed_out(&endpoint).await {
                    Ok(end) => end,
                    Err(error) => {
                        status.lose();
                        return Err(error);
                    }
                },
                Err(Halt::Lost(error)) => {
                    status.lose();
                    return Err(endpoint.explain(error).await);
                }
            };
            let end = match end {
                RunEnd::Failed(DriverError::Cancelled) => RunEnd::Cancelled,
                end => end,
            };
            // A refused statement leaves the session usable, since nothing
            // on the server was holding its state.
            status.finish();
            Ok(RunSummary {
                elapsed: started.elapsed(),
                end,
                transaction_state: TransactionState::Idle,
            })
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(TransactionState::Idle),
        }
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}
