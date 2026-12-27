use std::net::SocketAddr;
use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{
    LivenessPolicy, NetworkEndpoint, RedirectProblem, TimeoutPhase, Transport, TransportError, TransportKind,
    TransportRoute, TransportStream,
};
use tokio::time::Instant;

use crate::dial::dial_addresses;
use crate::local_network;

#[derive(Debug, Clone)]
pub struct DirectTcpTransport {
    endpoint: NetworkEndpoint,
    liveness: LivenessPolicy,
    tunnelled: bool,
}

impl DirectTcpTransport {
    pub fn new(endpoint: NetworkEndpoint, liveness: &LivenessPolicy) -> Self {
        Self {
            endpoint,
            liveness: *liveness,
            tunnelled: false,
        }
    }

    /// The near end of a tunnel someone else opened. It leads to one
    /// address, so a server that names another is not followed.
    pub fn tunnelled(endpoint: NetworkEndpoint, liveness: &LivenessPolicy) -> Self {
        Self {
            tunnelled: true,
            ..Self::new(endpoint, liveness)
        }
    }
}

#[async_trait]
impl Transport for DirectTcpTransport {
    fn service_endpoint(&self) -> &NetworkEndpoint {
        &self.endpoint
    }

    fn kind(&self) -> TransportKind {
        TransportKind::DirectTcp
    }

    fn route(&self) -> TransportRoute {
        TransportRoute::Tcp(self.endpoint.clone())
    }

    async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
        // The lookup shares the dial's deadline, since callers bound the whole open by the connect timeout.
        let deadline = Instant::now() + self.liveness.connect_timeout;
        let resolving = tokio::net::lookup_host((self.endpoint.host(), self.endpoint.port()));
        let addresses: Vec<SocketAddr> = match tokio::time::timeout_at(deadline, resolving).await {
            Ok(Ok(addresses)) => addresses.collect(),
            Ok(Err(error)) => {
                return Err(TransportError::NameResolution {
                    host: self.endpoint.host().to_owned(),
                    detail: error.to_string(),
                });
            }
            Err(_) => {
                return Err(TransportError::Timeout {
                    phase: TimeoutPhase::Connect,
                });
            }
        };
        if addresses.is_empty() {
            return Err(TransportError::NameResolution {
                host: self.endpoint.host().to_owned(),
                detail: "the name resolved to no addresses".to_owned(),
            });
        }
        let stream = dial_addresses(addresses, &self.endpoint, &self.liveness, deadline).await?;
        Ok(Box::new(stream))
    }

    async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
        if self.tunnelled {
            return Err(TransportError::Redirect {
                target: Some(endpoint),
                problem: RedirectProblem::NotForwarded,
            });
        }
        Ok(Arc::new(Self::new(endpoint, &self.liveness)))
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        None
    }

    async fn held_back(&self, endpoints: &[NetworkEndpoint]) -> TransportError {
        local_network::held_back(endpoints, local_network::block_check()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lookup_failure_is_name_resolution() {
        let endpoint = NetworkEndpoint::new("tablepro.invalid", 5432).unwrap();
        let transport = DirectTcpTransport::new(endpoint, &LivenessPolicy::DESKTOP);
        assert!(matches!(
            transport.open().await,
            Err(TransportError::NameResolution { host, .. }) if host == "tablepro.invalid"
        ));
        assert_eq!(transport.kind(), TransportKind::DirectTcp);
    }

    #[tokio::test]
    async fn a_tunnel_s_near_end_leads_nowhere_else() {
        let near = NetworkEndpoint::new("127.0.0.1", 50_000).unwrap();
        let other = NetworkEndpoint::new("node2.example.com", 1521).unwrap();
        let tunnel = DirectTcpTransport::tunnelled(near.clone(), &LivenessPolicy::DESKTOP);

        assert_eq!(
            tunnel.reroute(other.clone()).await.err(),
            Some(TransportError::Redirect {
                target: Some(other.clone()),
                problem: RedirectProblem::NotForwarded,
            })
        );
        let direct = DirectTcpTransport::new(near, &LivenessPolicy::DESKTOP);
        assert_eq!(direct.reroute(other.clone()).await.unwrap().service_endpoint(), &other);
    }
}
