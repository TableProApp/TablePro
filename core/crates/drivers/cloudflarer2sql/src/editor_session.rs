use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunEnd, RunOptions, RunSummary, TransactionState, UserSql,
    WorkspaceSettings,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::endpoint::R2SqlEndpoint;
use crate::result;

/// One editor tab's session.
///
/// R2 SQL keeps no session state: every run is one HTTP request, there is
/// no transaction and nothing to hold between statements. The session is
/// a thin wrapper that runs each statement and reports how it ended.
pub(crate) struct R2SqlEditorSession {
    id: EditorSessionId,
    shared: Arc<Shared>,
}

struct Shared {
    endpoint: Arc<R2SqlEndpoint>,
    status: EditorSessionStatus,
    statement_timeout: Duration,
    shutdown: CancellationToken,
}

impl R2SqlEditorSession {
    pub(crate) fn open(
        endpoint: Arc<R2SqlEndpoint>,
        settings: WorkspaceSettings,
        options: EditorSessionOptions,
    ) -> Self {
        Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                endpoint,
                status: EditorSessionStatus::new(),
                statement_timeout: options.statement_timeout.unwrap_or(settings.statement_timeout),
                shutdown: CancellationToken::new(),
            }),
        }
    }
}

impl Shared {
    async fn execute(
        &self,
        sql: &UserSql,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Result<RunEnd, DriverError> {
        let started = Instant::now();
        let deadline = options
            .deadline
            .or(Some(self.statement_timeout))
            .map(|limit| started + limit);
        let fetching = self.endpoint.run(RequestStage::Statement, sql.as_str());
        let body = tokio::select! {
            biased;
            () = options.cancel.cancelled() => return Ok(RunEnd::Cancelled),
            () = self.shutdown.cancelled() => return Err(DriverError::ConnectionLost { during: LossPhase::Statement }),
            () = until(deadline) => return Ok(TIMED_OUT),
            body = fetching => body,
        };
        let body = match body {
            Ok(body) => body,
            Err(error) => return self.classify(error).await,
        };
        match result::stream_bound(body, options.row_limit, sink).await {
            Ok(()) => Ok(RunEnd::Completed),
            Err(error) => self.classify(error).await,
        }
    }

    /// Tell a statement that failed from the session itself failing: only
    /// a lost link ends the session.
    async fn classify(&self, error: DriverError) -> Result<RunEnd, DriverError> {
        let error = self.endpoint.explain(error).await;
        match error {
            DriverError::Cancelled => Ok(RunEnd::Cancelled),
            DriverError::Timeout { .. } => Ok(TIMED_OUT),
            lost @ DriverError::ConnectionLost { .. } => Err(lost),
            other if other.means_link_lost() => Err(other),
            other => Ok(RunEnd::Failed(other)),
        }
    }
}

/// The request was dropped, so the server saw nothing: a stop it cannot
/// confirm.
const TIMED_OUT: RunEnd = RunEnd::TimedOut {
    server_cancelled: false,
};

/// A future that resolves at `deadline`, or never when there is none.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(instant) => tokio::time::sleep_until(instant).await,
        None => std::future::pending().await,
    }
}

#[async_trait]
impl EditorSession for R2SqlEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.shared.status.state()
    }

    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.shared.status.lost()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.shared.status.begin()?;
        let started = Instant::now();
        let outcome = self.shared.execute(&sql, &options, sink.as_mut()).await;
        match &outcome {
            Ok(_) => self.shared.status.finish(),
            Err(_) => self.shared.status.lose(),
        }
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end: outcome?,
            transaction_state: TransactionState::Idle,
        })
    }

    /// R2 SQL has no transactions.
    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }

    async fn close(&self) {
        self.shared.shutdown.cancel();
        self.shared.status.lose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn until_a_deadline_resolves_and_none_pends() {
        let deadline = Instant::now() + Duration::from_secs(5);
        tokio::select! {
            () = until(Some(deadline)) => {}
            () = tokio::time::sleep(Duration::from_secs(10)) => panic!("the deadline should fire first"),
        }

        let pending = tokio::time::timeout(Duration::from_millis(50), until(None)).await;
        assert!(pending.is_err(), "no deadline never resolves");
    }
}
