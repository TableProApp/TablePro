use std::sync::{Mutex, PoisonError};

use tablepro_core::{DriverError, LossPhase};
use tokio_util::sync::{CancellationToken, DropGuard};

pub(super) const CLOSED: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Idle,
};

// Who may use the person's session. Asked as the app calls and not as the call's task starts, so nothing asked for after
// a stream goes before it.
#[derive(Default)]
pub(super) struct Turns {
    taken: Mutex<Vec<Taken>>,
    closing: CancellationToken,
}

struct Taken {
    // Set on a stream, which has the session to itself until it was told to stop.
    stream: Option<CancellationToken>,
    ended: CancellationToken,
}

impl Taken {
    fn is_live_stream(&self) -> bool {
        self.stream.as_ref().is_some_and(|stop| !stop.is_cancelled())
    }
}

// The right to use the session, given back when it is dropped.
pub(super) struct Turn {
    stopping: Vec<CancellationToken>,
    closing: CancellationToken,
    _ended: DropGuard,
}

impl Turns {
    // Beside other calls, which the engine orders itself.
    pub(super) fn call(&self) -> Result<Turn, DriverError> {
        self.take(None, Taken::is_live_stream)
    }

    pub(super) fn stream(&self, stop: CancellationToken) -> Result<Turn, DriverError> {
        self.take(Some(stop), |taken| taken.stream.is_none() || taken.is_live_stream())
    }

    fn take(
        &self,
        stream: Option<CancellationToken>,
        in_the_way: impl Fn(&Taken) -> bool,
    ) -> Result<Turn, DriverError> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        if self.closing.is_cancelled() {
            return Err(CLOSED);
        }
        taken.retain(|taken| !taken.ended.is_cancelled());
        if taken.iter().any(in_the_way) {
            return Err(DriverError::EditorSessionBusy);
        }
        let ended = CancellationToken::new();
        let stopping = taken.iter().filter(|taken| taken.stream.is_some());
        let turn = Turn {
            stopping: stopping.map(|taken| taken.ended.clone()).collect(),
            closing: self.closing.clone(),
            _ended: ended.clone().drop_guard(),
        };
        taken.push(Taken { stream, ended });
        Ok(turn)
    }

    // Nothing gets a turn after this. A stream is stopped, since its rows may wait for an app that asks for no more.
    pub(super) fn close(&self) {
        let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        self.closing.cancel();
        taken
            .iter()
            .filter_map(|taken| taken.stream.as_ref())
            .for_each(CancellationToken::cancel);
    }
}

impl Turn {
    // Waits for the streams before it that were told to stop.
    pub(super) async fn comes(&self, cancel: &CancellationToken) -> Result<(), DriverError> {
        for ended in &self.stopping {
            cancel
                .run_until_cancelled(ended.cancelled())
                .await
                .ok_or(DriverError::Cancelled)?;
        }
        Ok(())
    }

    // Waits for a login under way, which `stop` ends when the session closes meanwhile.
    pub(super) async fn unless_closed<T>(
        &self,
        opening: impl Future<Output = Result<T, DriverError>>,
        stop: &CancellationToken,
    ) -> Result<T, DriverError> {
        tokio::pin!(opening);
        let opened = tokio::select! {
            biased;
            () = self.closing.cancelled() => {
                stop.cancel();
                opening.await
            }
            opened = &mut opening => opened,
        };
        match self.closing.is_cancelled() {
            true => Err(CLOSED),
            false => opened,
        }
    }
}
