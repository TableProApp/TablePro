use std::sync::Arc;
use std::time::Duration;

use http::Method;
use serde::Deserialize;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::client::WeaviateClient;
use crate::errors::refused;
use crate::server_version::server_info;

/// Everything needed to reach one Weaviate cluster.
pub(crate) struct WeaviateEndpoint {
    client: WeaviateClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

#[derive(Debug, Deserialize)]
struct Meta {
    #[serde(default)]
    version: String,
}

impl WeaviateEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = WeaviateClient::new(target, &route, &liveness, environment)?;
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
        }))
    }

    pub(crate) fn client(&self) -> &WeaviateClient {
        &self.client
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// `/v1/meta` names the version and is where a refused key or a failed
    /// handshake shows up.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.client.send(stage, Method::GET, "/v1/meta", None);
        let answer = match tokio::time::timeout(bound, asking).await {
            Err(_) => {
                return Err(DriverError::Timeout {
                    phase: TimeoutPhase::Login,
                    server_cancelled: false,
                });
            }
            Ok(Err(error)) => {
                let failed = attempt.explain(self.explain(error).await);
                return Err(self.route.refused_in_the_clear(failed).await);
            }
            Ok(Ok(answer)) => answer,
        };
        if !answer.status.is_success() {
            let failed = self
                .route
                .refused_in_the_clear(refused(answer.status, &answer.body))
                .await;
            return Err(failed);
        }
        let meta: Meta = serde_json::from_slice(&answer.body)
            .map_err(|error| DriverError::Protocol(format!("`/v1/meta` could not be read: {error}")))?;
        Ok(server_info(&meta.version))
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// A readiness request of its own, within `bound`. Any HTTP answer, a
    /// 503 Not Ready included, is the server answering.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = self
            .client
            .send(RequestStage::Statement, Method::GET, "/v1/.well-known/ready", None);
        match tokio::time::timeout(bound, checking).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(self.explain(error).await),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }
}
