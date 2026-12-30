use std::sync::atomic::{AtomicU8, Ordering};

use tokio_util::sync::WaitForCancellationFutureOwned;

use crate::editor_session::EditorSessionState;
use crate::error::DriverError;
use crate::link_watch::LinkWatch;
use crate::loss_phase::LossPhase;

const READY: u8 = 0;
const RUNNING: u8 = 1;
const LOST: u8 = 2;

/// What an editor session handle answers without waiting for a run.
#[derive(Debug)]
pub struct EditorSessionStatus {
    state: AtomicU8,
    lost: LinkWatch,
}

impl EditorSessionStatus {
    pub fn new() -> Self {
        Self {
            state: AtomicU8::new(READY),
            lost: LinkWatch::new(),
        }
    }

    pub fn state(&self) -> EditorSessionState {
        match self.state.load(Ordering::SeqCst) {
            READY => EditorSessionState::Ready,
            RUNNING => EditorSessionState::Running,
            _ => EditorSessionState::Lost,
        }
    }

    /// Claim the session for one run: a session runs one at a time.
    pub fn begin(&self) -> Result<(), DriverError> {
        match self
            .state
            .compare_exchange(READY, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => Ok(()),
            Err(RUNNING) => Err(DriverError::EditorSessionBusy),
            Err(_) => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
        }
    }

    // A session lost while it ran stays lost.
    pub fn finish(&self) {
        let _ = self
            .state
            .compare_exchange(RUNNING, READY, Ordering::SeqCst, Ordering::SeqCst);
    }

    pub fn lose(&self) {
        self.state.store(LOST, Ordering::SeqCst);
        self.lost.mark_lost();
    }

    pub fn lost(&self) -> WaitForCancellationFutureOwned {
        self.lost.lost()
    }
}

impl Default for EditorSessionStatus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_run_is_busy_and_a_lost_session_refuses_runs() {
        let status = EditorSessionStatus::new();
        assert!(status.begin().is_ok());
        assert_eq!(status.begin(), Err(DriverError::EditorSessionBusy));

        status.finish();
        assert_eq!(status.state(), EditorSessionState::Ready);

        status.lose();
        assert!(matches!(status.begin(), Err(DriverError::ConnectionLost { .. })));
        status.finish();
        assert_eq!(
            status.state(),
            EditorSessionState::Lost,
            "a finished run revived a lost session"
        );
    }

    #[tokio::test]
    async fn lost_resolves_immediately_when_already_lost() {
        let status = EditorSessionStatus::new();
        status.lose();

        tokio::time::timeout(std::time::Duration::from_secs(1), status.lost())
            .await
            .expect("lost future should resolve immediately");
    }

    #[tokio::test]
    async fn lose_wakes_a_waiting_lost_future() {
        let status = EditorSessionStatus::new();
        let waiter = tokio::spawn(status.lost());
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        status.lose();

        tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("lost future should wake on lose")
            .expect("waiter task should succeed");
    }
}
