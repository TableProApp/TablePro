use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::client::EtcdClient;
use crate::wire::{RangeRequest, RangeResponse, StatusResponse};

/// Everything needed to reach one etcd gateway: the route, the HTTP
/// client with its token, and the TLS the connect negotiated.
pub(crate) struct EtcdEndpoint {
    client: EtcdClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl EtcdEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = EtcdClient::new(target, &route, &liveness, environment)?;
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
        }))
    }

    pub(crate) fn client(&self) -> &EtcdClient {
        &self.client
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The first request proves the connection: it signs in, then reads
    /// the server's version. A refused token or a failed handshake shows
    /// up here.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        match tokio::time::timeout(bound, self.first_request(stage)).await {
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Login,
                server_cancelled: false,
            }),
            Ok(Err(error)) => {
                let failed = attempt.explain(self.explain(error).await);
                Err(self.route.refused_in_the_clear(failed).await)
            }
            Ok(Ok(info)) => Ok(info),
        }
    }

    async fn first_request(&self, stage: RequestStage) -> Result<ServerInfo, DriverError> {
        self.client.authenticate(stage).await?;
        // Maintenance is a root-only operation on most servers, so a user
        // who may not read the status still connects, without a version.
        #[expect(
            clippy::disallowed_types,
            reason = "empty request body; the status call takes no arguments"
        )]
        let body = serde_json::json!({});
        match self
            .client
            .post::<_, StatusResponse>(stage, "maintenance/status", &body)
            .await
        {
            Ok(status) => Ok(server_info(status.version.as_deref())),
            Err(DriverError::Server(_)) => {
                self.health(stage).await?;
                Ok(server_info(None))
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// A fresh request within `bound`, for `probe` and the link check.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        match tokio::time::timeout(bound, self.health(RequestStage::Statement)).await {
            Ok(outcome) => outcome,
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    /// A one-key range that asks for nothing but that the gateway
    /// answered. A refusal is still an answer, so the session is live.
    async fn health(&self, stage: RequestStage) -> Result<(), DriverError> {
        let probe = RangeRequest {
            limit: Some(1),
            keys_only: Some(true),
            ..RangeRequest::single(b"health".to_vec())
        };
        match self.client.post::<_, RangeResponse>(stage, "kv/range", &probe).await {
            Ok(_) | Err(DriverError::Server(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// `etcd`, named from a version string such as `3.5.9`.
fn server_info(version: Option<&str>) -> ServerInfo {
    let version = version.unwrap_or("").trim();
    let mut parts = version.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    ServerInfo::new(
        "etcd",
        if version.is_empty() { "unknown" } else { version },
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_string_becomes_its_parts() {
        let info = server_info(Some("3.5.9"));
        assert_eq!((info.major, info.minor, info.patch), (3, 5, 9));
        assert_eq!(info.version, "3.5.9");
        assert_eq!(info.product, "etcd");

        let unknown = server_info(None);
        assert_eq!((unknown.major, unknown.minor, unknown.patch), (0, 0, 0));
        assert_eq!(unknown.version, "unknown");
    }
}
