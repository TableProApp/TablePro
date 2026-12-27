use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    LivenessPolicy, NetworkEndpoint, RedirectProblem, Transport, TransportError, TransportKind, TransportRoute,
    TransportStream,
};
use tablepro_net::DirectTcpTransport;
use tokio::sync::oneshot;

// Asks the app for another way through its own tunnel, when the server sends the connection to an address the first
// one doesn't lead to. It is called on a thread of the core's and returns at once; the answer comes through `reply`.
#[uniffi::export(callback_interface)]
pub trait EngineForwarder: Send + Sync {
    fn open_forward(&self, host: String, port: u16, reply: Arc<EngineForwardReply>);
}

// Dropped without an answer, it counts as a refusal.
#[derive(uniffi::Object)]
pub struct EngineForwardReply {
    sender: Mutex<Option<oneshot::Sender<Option<u16>>>>,
}

#[uniffi::export]
impl EngineForwardReply {
    // The port on this machine that leads to the address.
    pub fn opened(&self, local_port: u16) {
        self.answer(Some(local_port));
    }

    pub fn refused(&self) {
        self.answer(None);
    }
}

impl EngineForwardReply {
    fn answer(&self, port: Option<u16>) {
        let sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(sender) = sender {
            let _ = sender.send(port);
        }
    }
}

impl std::fmt::Debug for EngineForwardReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineForwardReply").finish_non_exhaustive()
    }
}

// The app's own tunnel, listening on this machine. The service stays the server's own name, which its certificate is
// checked against.
pub(super) struct AppTunnel {
    service: NetworkEndpoint,
    local: DirectTcpTransport,
    liveness: LivenessPolicy,
    forwarder: Option<Arc<dyn EngineForwarder>>,
}

impl AppTunnel {
    pub(super) fn new(
        service: NetworkEndpoint,
        port: u16,
        liveness: &LivenessPolicy,
        forwarder: Option<Arc<dyn EngineForwarder>>,
    ) -> Result<Self, TransportError> {
        let local = NetworkEndpoint::new("127.0.0.1", port).map_err(|error| TransportError::Unreachable {
            endpoint: service.clone(),
            detail: error.to_string(),
        })?;
        Ok(Self {
            service,
            local: DirectTcpTransport::tunnelled(local, liveness),
            liveness: *liveness,
            forwarder,
        })
    }
}

async fn asked(forwarder: &dyn EngineForwarder, endpoint: &NetworkEndpoint, limit: Duration) -> Option<u16> {
    let (sender, answer) = oneshot::channel();
    let reply = Arc::new(EngineForwardReply {
        sender: Mutex::new(Some(sender)),
    });
    forwarder.open_forward(endpoint.host().to_owned(), endpoint.port(), reply);
    tokio::time::timeout(limit, answer).await.ok()?.ok()?
}

#[async_trait]
impl Transport for AppTunnel {
    fn service_endpoint(&self) -> &NetworkEndpoint {
        &self.service
    }

    // Whatever kind of tunnel it is, the server sees another computer, so no address of this one is guessed for it.
    fn kind(&self) -> TransportKind {
        TransportKind::SshForward {
            destination: self.service.to_string(),
        }
    }

    fn route(&self) -> TransportRoute {
        self.local.route()
    }

    async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
        self.local.open().await
    }

    // Dialled from here, the server's other address would go around the tunnel.
    async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
        let port = match &self.forwarder {
            Some(forwarder) => asked(&**forwarder, &endpoint, self.liveness.connect_timeout).await,
            None => None,
        };
        let Some(port) = port else {
            return Err(TransportError::Redirect {
                target: Some(endpoint),
                problem: RedirectProblem::NotForwarded,
            });
        };
        let tunnel = Self::new(endpoint, port, &self.liveness, self.forwarder.clone())?;
        Ok(Arc::new(tunnel))
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        self.local.explain_closed_stream().await
    }
}

impl std::fmt::Debug for AppTunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppTunnel")
            .field("service", &self.service)
            .field("local", &self.local)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Leads(Option<u16>);

    impl EngineForwarder for Leads {
        fn open_forward(&self, host: String, port: u16, reply: Arc<EngineForwardReply>) {
            assert_eq!((host.as_str(), port), ("node2.example.com", 1522));
            match self.0 {
                Some(port) => reply.opened(port),
                None => drop(reply),
            }
        }
    }

    fn endpoint(host: &str, port: u16) -> NetworkEndpoint {
        NetworkEndpoint::new(host, port).unwrap()
    }

    fn tunnel(forwarder: Option<Arc<dyn EngineForwarder>>) -> AppTunnel {
        AppTunnel::new(
            endpoint("db.example.com", 1521),
            40_000,
            &LivenessPolicy::DESKTOP,
            forwarder,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_redirect_goes_through_the_port_the_app_opened_for_it() {
        let tunnel = tunnel(Some(Arc::new(Leads(Some(40_001)))));

        let next = tunnel.reroute(endpoint("node2.example.com", 1522)).await.unwrap();

        assert_eq!(next.service_endpoint(), &endpoint("node2.example.com", 1522));
        assert_eq!(next.route(), TransportRoute::Tcp(endpoint("127.0.0.1", 40_001)));
        assert!(matches!(next.kind(), TransportKind::SshForward { .. }));
        assert_eq!(tunnel.route(), TransportRoute::Tcp(endpoint("127.0.0.1", 40_000)));
    }

    #[tokio::test]
    async fn a_redirect_the_app_has_no_way_to_names_its_target() {
        for forwarder in [None, Some(Arc::new(Leads(None)) as Arc<dyn EngineForwarder>)] {
            let refused = tunnel(forwarder).reroute(endpoint("node2.example.com", 1522)).await;

            assert_eq!(
                refused.unwrap_err(),
                TransportError::Redirect {
                    target: Some(endpoint("node2.example.com", 1522)),
                    problem: RedirectProblem::NotForwarded,
                }
            );
        }
    }
}
