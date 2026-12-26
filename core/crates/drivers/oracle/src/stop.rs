use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::{
    DriverError, EngineStop, LossPhase, StopDelivery, StopReason, StopRequest, StopScope, TimeoutPhase,
};

use crate::relay::Relay;

// A break names the connection, not the statement: one that finds nothing running ends the next call instead. So one
// call sends one break at most, and a connection whose break nobody saw answered is not reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Break {
    Allowed,
    Held,
    Sent,
    Answered,
}

#[derive(Debug)]
pub(crate) struct StopGate {
    relay: Arc<Relay>,
    state: Mutex<Break>,
    // While a COMMIT has no answer yet.
    committing: AtomicBool,
}

impl StopGate {
    pub(crate) fn new(relay: Arc<Relay>) -> Self {
        Self {
            relay,
            state: Mutex::new(Break::Allowed),
            committing: AtomicBool::new(false),
        }
    }

    pub(crate) fn stop(&self) {
        self.with(|state| {
            if *state == Break::Allowed {
                self.relay.break_statement();
                *state = Break::Sent;
            }
        });
    }

    // Keeps breaks off what comes next, a COMMIT for one. False when one is already on its way.
    pub(crate) fn hold(&self) -> bool {
        self.with(|state| match *state {
            Break::Allowed | Break::Held => {
                *state = Break::Held;
                true
            }
            Break::Sent => false,
            Break::Answered => true,
        })
    }

    // Lets the next statement be stopped again.
    pub(crate) fn allow(&self) {
        self.with(|state| {
            if *state == Break::Held {
                *state = Break::Allowed;
            }
        });
    }

    pub(crate) fn answered(&self) {
        self.with(|state| {
            if *state == Break::Sent {
                *state = Break::Answered;
            }
        });
    }

    pub(crate) fn is_unanswered(&self) -> bool {
        self.with(|state| *state == Break::Sent)
    }

    pub(crate) fn set_committing(&self, committing: bool) {
        self.committing.store(committing, Ordering::SeqCst);
    }

    pub(crate) fn is_committing(&self) -> bool {
        self.committing.load(Ordering::SeqCst)
    }

    fn with<T>(&self, change: impl FnOnce(&mut Break) -> T) -> T {
        change(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

// A stop that came before anything was sent. One whose limit passed says nothing about the server, which may be gone.
pub(crate) fn unsent(request: &StopRequest) -> DriverError {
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

#[derive(Default)]
pub(crate) struct OracleStop {
    armed: Mutex<Option<Arc<StopGate>>>,
}

impl OracleStop {
    pub(crate) fn arm(&self, gate: Arc<StopGate>) {
        *self.armed.lock().unwrap_or_else(PoisonError::into_inner) = Some(gate);
    }
}

#[async_trait]
impl EngineStop for OracleStop {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::OutOfBand(StopScope::Connection)
    }

    async fn stop(&self) -> Result<(), DriverError> {
        let gate = self.armed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(gate) = gate {
            gate.stop();
        }
        Ok(())
    }

    fn acknowledged(&self, error: &DriverError) -> bool {
        matches!(error, DriverError::Cancelled)
    }
}
