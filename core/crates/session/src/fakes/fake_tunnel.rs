use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures::future::BoxFuture;
use tablepro_core::{LivenessPolicy, NetworkEndpoint, SshFailure, Transport, TransportError};
use tablepro_net::DirectTcpTransport;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::connect::SshTunnel;

// An SSH session whose every forward goes straight to `to`, wherever the forward names, and records what it named.
#[derive(Debug)]
pub struct FakeTunnel {
    to: NetworkEndpoint,
    closed: CancellationToken,
    forwards: AtomicUsize,
    targets: Mutex<Vec<NetworkEndpoint>>,
}

impl FakeTunnel {
    pub fn to(to: NetworkEndpoint) -> Arc<Self> {
        Arc::new(Self {
            to,
            closed: CancellationToken::new(),
            forwards: AtomicUsize::new(0),
            targets: Mutex::new(Vec::new()),
        })
    }

    // Ends the session: a forward after it fails as a lost one does.
    pub fn close(&self) {
        self.closed.cancel();
    }

    pub fn forwards(&self) -> usize {
        self.forwards.load(Ordering::SeqCst)
    }

    pub fn targets(&self) -> Vec<NetworkEndpoint> {
        self.targets.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl SshTunnel for FakeTunnel {
    fn forward(
        self: Arc<Self>,
        target: NetworkEndpoint,
        liveness: LivenessPolicy,
    ) -> BoxFuture<'static, Result<Arc<dyn Transport>, TransportError>> {
        self.forwards.fetch_add(1, Ordering::SeqCst);
        self.targets.lock().unwrap_or_else(PoisonError::into_inner).push(target);
        Box::pin(async move {
            if self.closed.is_cancelled() {
                return Err(SshFailure::MasterExited {
                    status: None,
                    detail: "closed".to_owned(),
                }
                .into());
            }
            Ok(Arc::new(DirectTcpTransport::new(self.to.clone(), &liveness)) as Arc<dyn Transport>)
        })
    }

    fn closed(&self) -> WaitForCancellationFutureOwned {
        self.closed.clone().cancelled_owned()
    }

    fn destination(&self) -> &str {
        "fake"
    }

    fn first_hop_endpoint(&self) -> Option<&NetworkEndpoint> {
        None
    }

    fn process_id(&self) -> Option<u32> {
        None
    }
}
