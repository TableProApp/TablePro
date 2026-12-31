use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UnsupportedFeature, UserSql,
};
use tokio_util::sync::CancellationToken;

use crate::editor_run::EditorRun;
use crate::endpoint::MemcachedEndpoint;
use crate::link::Link;

/// One editor tab's own link to the server. Memcached keeps no state on
/// a connection between commands, but the text protocol cannot share a
/// link: one request runs at a time, and a stopped request closes the
/// link, so a tab holds its own and never one behind another tab.
pub(crate) struct MemcachedEditorSession {
    id: EditorSessionId,
    link: Arc<Mutex<Option<Link>>>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

impl MemcachedEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<MemcachedEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let link = tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = endpoint.open() => opened,
        }?;
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            link: Arc::new(Mutex::new(Some(link))),
            status: Arc::new(EditorSessionStatus::new()),
            read_only,
            statement_timeout: options.statement_timeout,
            shutdown: CancellationToken::new(),
        }))
    }

    fn take_link(&self) -> Option<Link> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

#[async_trait]
impl EditorSession for MemcachedEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    /// The run goes on a task of its own, so a dropped caller stops it:
    /// the task sees the cancel, the send is dropped, and the link is
    /// poisoned and left behind, so the session is lost and reopens.
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let Some(mut link) = self.take_link() else {
            self.status.lose();
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let guard = options.cancel.clone().drop_guard();
        let run = EditorRun {
            read_only: self.read_only,
            statement_timeout: self.statement_timeout,
            shutdown: self.shutdown.clone(),
        };
        let status = self.status.clone();
        let slot = self.link.clone();
        let running = tokio::spawn(async move {
            let (outcome, in_step) = run.run(&mut link, sql, options, sink).await;
            if outcome.is_ok() && in_step && link.is_reusable() {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(link);
                status.finish();
            } else {
                status.lose();
            }
            outcome
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.take_link();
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

    // Memcached has one flat keyspace, so there is no database to name or move to.
    fn database(&self) -> Option<String> {
        None
    }

    async fn use_database(&self, _database: &str, _options: CallOptions) -> Result<(), DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseSwitching,
        })
    }

    /// A run still going is stopped, and dropping the link closes it.
    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
        self.take_link();
    }
}
