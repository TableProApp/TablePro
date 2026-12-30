use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use tablepro_core::{
    DriverError, EngineStop, ErrorCategory, LossPhase, StopDelivery, StopReason, StopRequest, StopScope, TimeoutPhase,
};

use crate::client::TrinoClient;
use crate::errors::acknowledges_stop;

/// How far a call's DELETE got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopProgress {
    NotSent,
    /// Nothing of the call was running on the coordinator yet.
    NothingToStop,
    /// The DELETE was still out when the call returned.
    InFlight,
    /// The coordinator answered the DELETE, so it is reachable.
    Delivered,
    /// The DELETE never reached the coordinator.
    Unreachable,
}

/// Trino's query stop: a DELETE of the query's own URI, which names the
/// statement and so cannot hit the next one on the connection.
pub(crate) struct TrinoStop {
    client: Arc<TrinoClient>,
    cancel_uri: Mutex<Option<String>>,
    progress: Mutex<StopProgress>,
    withheld: AtomicBool,
}

impl TrinoStop {
    pub(crate) fn new(client: Arc<TrinoClient>) -> Self {
        Self {
            client,
            cancel_uri: Mutex::new(None),
            progress: Mutex::new(StopProgress::NotSent),
            withheld: AtomicBool::new(false),
        }
    }

    /// The URI a stop now deletes, as each poll learns the next one.
    pub(crate) fn track(&self, uri: Option<String>) {
        *lock(&self.cancel_uri) = uri;
    }

    /// The URI a stop would delete right now.
    pub(crate) fn current_uri(&self) -> Option<String> {
        lock(&self.cancel_uri).clone()
    }

    /// Delete the query on the coordinator, wherever it has reached.
    pub(crate) async fn cancel_now(&self) {
        if let Some(uri) = self.current_uri()
            && let Err(error) = self.client.cancel(&uri).await
        {
            tracing::debug!(%error, "the DELETE that stops an editor query failed");
        }
    }

    pub(crate) fn progress(&self) -> StopProgress {
        *lock(&self.progress)
    }

    pub(crate) fn withhold(&self) {
        self.withheld.store(true, Ordering::SeqCst);
    }

    pub(crate) fn withheld(&self) -> bool {
        self.withheld.load(Ordering::SeqCst)
    }

    /// What a call stopped before it reached the coordinator reads as.
    pub(crate) fn interrupted(&self, request: &StopRequest) -> DriverError {
        match request.reason() {
            Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            },
            Some(StopReason::Shutdown) => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
            Some(StopReason::Cancelled) | None => DriverError::Cancelled,
        }
    }

    fn set(&self, progress: StopProgress) {
        *lock(&self.progress) = progress;
    }
}

#[async_trait]
impl EngineStop for TrinoStop {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::OutOfBand(StopScope::Statement)
    }

    async fn stop(&self) -> Result<(), DriverError> {
        let uri = lock(&self.cancel_uri).clone();
        let Some(uri) = uri else {
            self.set(StopProgress::NothingToStop);
            return Ok(());
        };
        self.set(StopProgress::InFlight);
        let outcome = self.client.cancel(&uri).await;
        self.set(match &outcome {
            Err(error) if unreachable(error) => StopProgress::Unreachable,
            _ => StopProgress::Delivered,
        });
        outcome
    }

    fn acknowledged(&self, error: &DriverError) -> bool {
        self.progress() != StopProgress::NotSent && acknowledges_stop(error)
    }
}

fn unreachable(error: &DriverError) -> bool {
    matches!(
        error.category(),
        ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Timeout | ErrorCategory::Tls
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
