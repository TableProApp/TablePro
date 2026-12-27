use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tablepro_core::{DriverError, LossPhase};
use tokio_util::sync::CancellationToken;

use super::channel::ChannelError;

pub(super) type CallResult<T> = Result<T, ChannelError>;

// A statement on the target that runs beside the debugger's own calls.
pub(super) struct RoutineCall<T> {
    outcome: Arc<OnceLock<CallResult<T>>>,
    ended: CancellationToken,
}

impl<T> Clone for RoutineCall<T> {
    fn clone(&self) -> Self {
        Self {
            outcome: self.outcome.clone(),
            ended: self.ended.clone(),
        }
    }
}

impl<T: Clone + Send + Sync + 'static> RoutineCall<T> {
    pub(super) fn start(call: impl Future<Output = CallResult<T>> + Send + 'static) -> Self {
        let started = Self {
            outcome: Arc::default(),
            ended: CancellationToken::new(),
        };
        let (outcome, ended) = (started.outcome.clone(), started.ended.clone().drop_guard());
        tokio::spawn(async move {
            let _ = outcome.set(call.await);
            drop(ended);
        });
        started
    }

    pub(super) async fn ended(&self) -> CallResult<T> {
        self.ended.cancelled().await;
        self.outcome.get().cloned().unwrap_or_else(|| {
            Err(ChannelError::lost(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            }))
        })
    }

    // None while it still runs.
    pub(super) async fn ends_within(&self, limit: Duration) -> Option<CallResult<T>> {
        tokio::time::timeout(limit, self.ended()).await.ok()
    }

    pub(super) fn has_ended(&self) -> bool {
        self.ended.is_cancelled()
    }

    // The end of the call proves the end of the routine only when the server answered it: a call whose own connection
    // failed may have left the session running, with its locks.
    pub(super) fn ended_on_server(&self) -> bool {
        self.outcome.get().is_some_and(answered_by_server)
    }

    pub(super) async fn ends_on_server_within(&self, limit: Duration) -> bool {
        let _ = self.ends_within(limit).await;
        self.ended_on_server()
    }
}

pub(super) fn answered_by_server<T>(result: &CallResult<T>) -> bool {
    match result {
        Ok(_) => true,
        Err(error) => error.number.is_some(),
    }
}
