use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::future::BoxFuture;
use tablepro_core::{LivenessPolicy, NetworkEndpoint, SshFailure, Transport, TransportError};
use tablepro_process::{PtyChannel, PtySize};
use tablepro_ssh::{ShellPermit, SshShellError};
use tablepro_test_support::FarShell;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::connect::SshTunnel;

type BeforePermit = Box<dyn FnOnce() + Send>;

// An SSH session that opens a shell the test plays for every ask, or the refusals lined up first.
#[derive(Default)]
pub struct FakeShellTunnel {
    closed: CancellationToken,
    refusals: Mutex<VecDeque<SshShellError>>,
    before_permit: Mutex<Option<BeforePermit>>,
    shells: Mutex<Vec<(PtySize, Arc<FarShell>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeShellTunnel {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn refuse(&self, error: SshShellError) {
        lock(&self.refusals).push_back(error);
    }

    // What changes after the open began and before its permit is asked.
    pub fn before_permit(&self, change: impl FnOnce() + Send + 'static) {
        lock(&self.before_permit).replace(Box::new(change));
    }

    // Ends the session, as a server that went away does.
    pub fn close(&self) {
        self.closed.cancel();
    }

    // Each shell it opened, with the size it was asked for.
    pub fn shells(&self) -> Vec<(PtySize, Arc<FarShell>)> {
        lock(&self.shells).clone()
    }

    fn open(&self, size: PtySize, permit: ShellPermit) -> Result<PtyChannel, SshShellError> {
        if self.closed.is_cancelled() {
            return Err(gone().into());
        }
        if let Some(refusal) = lock(&self.refusals).pop_front() {
            return Err(refusal);
        }
        if let Some(change) = lock(&self.before_permit).take() {
            change();
        }
        if !permit() {
            return Err(SshShellError::NotPermitted);
        }
        let (channel, shell) = FarShell::new();
        lock(&self.shells).push((size, Arc::new(shell)));
        Ok(channel)
    }
}

fn gone() -> TransportError {
    SshFailure::MasterExited {
        status: None,
        detail: "closed".to_owned(),
    }
    .into()
}

impl fmt::Debug for FakeShellTunnel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("FakeShellTunnel").finish_non_exhaustive()
    }
}

impl SshTunnel for FakeShellTunnel {
    fn forward(
        self: Arc<Self>,
        _target: NetworkEndpoint,
        _liveness: LivenessPolicy,
    ) -> BoxFuture<'static, Result<Arc<dyn Transport>, TransportError>> {
        Box::pin(std::future::ready(Err(gone())))
    }

    fn open_shell(
        self: Arc<Self>,
        size: PtySize,
        _liveness: LivenessPolicy,
        permit: ShellPermit,
    ) -> BoxFuture<'static, Result<PtyChannel, SshShellError>> {
        Box::pin(async move { self.open(size, permit) })
    }

    fn closed(&self) -> WaitForCancellationFutureOwned {
        self.closed.clone().cancelled_owned()
    }

    fn destination(&self) -> &str {
        "deploy@bastion"
    }

    fn first_hop_endpoint(&self) -> Option<&NetworkEndpoint> {
        None
    }

    fn process_id(&self) -> Option<u32> {
        None
    }
}
