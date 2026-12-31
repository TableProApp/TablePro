use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::client::SurrealClient;
use crate::scope::Scope;
use crate::server_version;

/// Everything needed to reach one server over HTTP.
pub(crate) struct SurrealEndpoint {
    client: SurrealClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
    scope: Scope,
}

impl SurrealEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = SurrealClient::new(target, &route, &liveness, environment)?;
        // The connection's namespace is the database name the form carries.
        // A SurrealDB database below it is a form field the connect dialog
        // does not offer yet, so a query tab sets it.
        let scope = Scope::new(target.database.clone(), None);
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
            scope,
        }))
    }

    pub(crate) fn client(&self) -> &SurrealClient {
        &self.client
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    pub(crate) fn scope(&self) -> &Scope {
        &self.scope
    }

    /// What the server is, from the `version` RPC. The first authenticated
    /// request, so a refused password or a failed handshake is the
    /// connect's error.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.client.version(stage, &self.scope);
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
            Ok(Ok(version)) => version,
        };
        let info = server_version::server_info(&answer);
        server_version::check_supported(&info)?;
        Ok(info)
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// A trivial query on a request of its own, for the health probe.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        #[expect(
            clippy::disallowed_types,
            reason = "empty bindings object; the probe takes no parameters"
        )]
        let checking = self
            .client
            .query(RequestStage::Statement, &self.scope, "RETURN 1;", serde_json::json!({}));
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome.map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    pub(crate) fn cancel_grace(&self) -> Duration {
        self.liveness.cancel_grace
    }
}
