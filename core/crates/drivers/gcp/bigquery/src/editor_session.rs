use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, ResultSink,
    RunEnd, RunOptions, RunSummary, TransactionState, UserSql, WorkspaceSettings,
};

use crate::connection::{emit, run_query};
use crate::rest::BigQueryApi;

/// One editor tab's BigQuery session. First pass runs one statement per
/// run through jobs.query; it does not drive a multi-statement script or
/// a transaction, so it always reports `Idle`.
pub(crate) struct BigQueryEditorSession {
    api: Arc<BigQueryApi>,
    settings: WorkspaceSettings,
    id: EditorSessionId,
    running: AtomicBool,
    closed: AtomicBool,
}

impl BigQueryEditorSession {
    pub(crate) fn open(
        api: Arc<BigQueryApi>,
        settings: WorkspaceSettings,
        _options: EditorSessionOptions,
    ) -> Arc<dyn EditorSession> {
        Arc::new(Self {
            api,
            settings,
            id: EditorSessionId::new(),
            running: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        })
    }

    fn timeout_ms(&self, options: &RunOptions) -> u64 {
        let remaining = options.deadline.unwrap_or(self.settings.statement_timeout);
        u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX).max(1_000)
    }
}

#[async_trait]
impl EditorSession for BigQueryEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        if self.closed.load(Ordering::SeqCst) {
            EditorSessionState::Lost
        } else if self.running.load(Ordering::SeqCst) {
            EditorSessionState::Running
        } else {
            EditorSessionState::Ready
        }
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err(DriverError::EditorSessionBusy);
        }
        let started = std::time::Instant::now();
        let outcome = {
            let query = sql.as_str().to_owned();
            let limit = options.row_limit;
            let timeout_ms = self.timeout_ms(&options);
            let work = async {
                let response = run_query(&self.api, query, Some(limit), timeout_ms).await?;
                emit(response, Some(limit), sink.as_mut()).await
            };
            tokio::select! {
                () = options.cancel.cancelled() => Err(DriverError::Cancelled),
                result = work => result,
            }
        };
        self.running.store(false, Ordering::SeqCst);
        let end = match outcome {
            Ok(()) => RunEnd::Completed,
            // A SQL error the server reported ends the run; the session
            // lives. A lost link or a cancel is the session failing.
            Err(error) if is_statement_failure(&error) => RunEnd::Failed(error),
            Err(DriverError::Cancelled) => RunEnd::Cancelled,
            Err(DriverError::Timeout { server_cancelled, .. }) => RunEnd::TimedOut { server_cancelled },
            Err(error) => return Err(error),
        };
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state: TransactionState::Idle,
        })
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

fn is_statement_failure(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}
