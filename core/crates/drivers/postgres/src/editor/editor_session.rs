use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, CopyInRows, CopyInSummary, DriverError, EditorSession, EditorSessionId, EditorSessionOptions,
    EditorSessionState, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::actor::{Command, session_actor};
use super::cockroach_session::CockroachSession;
use super::notice_queue::{NOTICES_PER_RUN, notice_channel};
use super::session_core::SessionCore;
use super::session_status::SessionStatus;
use crate::physical::PgEndpoint;
use crate::server_product::ServerProduct;

/// One editor tab's own connection, run by an actor task that owns it.
///
/// No session-level SET is ever sent: behind a transaction pooler the
/// server connection is shared, and a session setting would follow it
/// to other clients. Read-only is applied per transaction and deadlines
/// are enforced with cancel requests. CockroachDB's own sessions are no
/// pooler's, and there a read-only transaction alone lets a schema change
/// through, so `CockroachSession` and the endpoint set the session too.
pub(crate) struct PgEditorSession {
    id: EditorSessionId,
    /// A connection stays in the database it opened in.
    database: Option<String>,
    commands: mpsc::Sender<Command>,
    status: Arc<SessionStatus>,
    shutdown: CancellationToken,
    actor: Mutex<Option<JoinHandle<()>>>,
    close_timeout: Duration,
}

impl PgEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<PgEndpoint>,
        product: ServerProduct,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let (client, mut connection) = endpoint.open(&cancel).await?;
        let cockroach = match product {
            ServerProduct::PostgreSql => None,
            ServerProduct::CockroachDb => Some(tokio::select! {
                () = cancel.cancelled() => return Err(DriverError::Cancelled),
                session = CockroachSession::read(&client, &mut connection, read_only) => session?,
            }),
        };
        let database = endpoint.database().map(str::to_owned);
        let close_timeout = endpoint.liveness().close_timeout;
        let (notice_sender, notices) = notice_channel(NOTICES_PER_RUN);
        // PostgreSQL has defaulted to on since 9.1; the server reports
        // its own value at startup and on every change.
        let conforming = Arc::new(AtomicBool::new(true));
        let core = SessionCore::new(
            client,
            endpoint,
            cockroach,
            read_only,
            options.statement_timeout,
            notices,
            conforming,
        );
        let (commands, receiver) = mpsc::channel(1);
        let status = Arc::new(SessionStatus::new());
        let shutdown = CancellationToken::new();
        // The tab owns the session, and it outlives the workspace
        // connection, so the actor is not on the workspace's tracker.
        let actor = tokio::spawn(session_actor(
            core,
            connection,
            notice_sender,
            receiver,
            status.clone(),
            shutdown.clone(),
            close_timeout,
        ));
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            database,
            commands,
            status,
            shutdown,
            actor: Mutex::new(Some(actor)),
            close_timeout,
        }))
    }

    /// Hand the actor a command the session was claimed for, and wait for
    /// its answer.
    async fn ask<T>(
        &self,
        command: Command,
        answer: oneshot::Receiver<Result<T, DriverError>>,
        cancel: CancellationToken,
    ) -> Result<T, DriverError> {
        // Dropping the caller is itself a cancel: the statement is
        // already running on the server and has to be stopped.
        let guard = cancel.drop_guard();
        if self.commands.send(command).await.is_err() {
            self.status.lose();
            return Err(lost());
        }
        let outcome = answer.await.unwrap_or_else(|_| Err(lost()));
        drop(guard.disarm());
        outcome
    }
}

#[async_trait]
impl EditorSession for PgEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    fn database(&self) -> Option<String> {
        self.database.clone()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let cancel = options.cancel.clone();
        let (reply, answer) = oneshot::channel();
        let command = Command::Run {
            sql,
            options,
            sink,
            reply,
        };
        self.ask(command, answer, cancel).await
    }

    async fn copy_in(
        &self,
        statement: UserSql,
        rows: CopyInRows,
        options: RunOptions,
    ) -> Result<CopyInSummary, DriverError> {
        self.status.begin()?;
        let cancel = options.cancel.clone();
        let (reply, answer) = oneshot::channel();
        let command = Command::CopyIn {
            statement,
            rows,
            options,
            reply,
        };
        self.ask(command, answer, cancel).await
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(lost()),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(self.status.transaction()),
        }
    }

    async fn close(&self) {
        self.shutdown.cancel();
        let _ = self.commands.try_send(Command::Close);
        let actor = self.actor.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut actor) = actor
            && tokio::time::timeout(self.close_timeout, &mut actor).await.is_err()
        {
            actor.abort();
        }
        self.status.lose();
    }
}

fn lost() -> DriverError {
    DriverError::ConnectionLost {
        during: LossPhase::Idle,
    }
}
