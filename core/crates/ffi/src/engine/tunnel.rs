use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    LivenessPolicy, NetworkEndpoint, Transport, TransportError, TransportKind, TransportRoute, TransportStream,
};
use tablepro_net::DirectTcpTransport;

// The app's own tunnel, listening on this machine. The service stays the server's own name, which its certificate is
// checked against.
#[derive(Debug)]
pub(super) struct AppTunnel {
    service: NetworkEndpoint,
    local: DirectTcpTransport,
}

impl AppTunnel {
    pub(super) fn new(service: NetworkEndpoint, local: NetworkEndpoint, liveness: &LivenessPolicy) -> Self {
        Self {
            service,
            local: DirectTcpTransport::new(local, liveness),
        }
    }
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
        Err(TransportError::Unreachable {
            detail: format!("the tunnel leads to {} only", self.service),
            endpoint,
        })
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        self.local.explain_closed_stream().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_redirect_names_the_address_the_tunnel_does_not_lead_to() {
        let service = NetworkEndpoint::new("db.example.com", 1521).unwrap();
        let local = NetworkEndpoint::new("127.0.0.1", 40000).unwrap();
        let tunnel = AppTunnel::new(service.clone(), local.clone(), &LivenessPolicy::DESKTOP);
        let other = NetworkEndpoint::new("node2.example.com", 1521).unwrap();

        let refused = tunnel.reroute(other.clone()).await;

        assert!(matches!(refused, Err(TransportError::Unreachable { endpoint, .. }) if endpoint == other));
        assert_eq!(tunnel.service_endpoint(), &service);
        assert_eq!(tunnel.route(), TransportRoute::Tcp(local));
    }
}
