use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::dialect::TrinoDialect;
use crate::result_stream::collect_rows;

/// Everything needed to reach one coordinator.
pub(crate) struct TrinoEndpoint {
    client: Arc<TrinoClient>,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
    /// The catalog unqualified names resolve to, as the connect form set
    /// it. `None` where the login named none.
    catalog: Option<String>,
}

impl TrinoEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = TrinoClient::new(target, &route, &liveness, environment)?;
        Ok(Self {
            client: Arc::new(client),
            route,
            liveness,
            certificate_requests,
            catalog: target.database.clone().filter(|name| !name.is_empty()),
        })
    }

    pub(crate) fn client(&self) -> Arc<TrinoClient> {
        self.client.clone()
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    pub(crate) fn catalog(&self) -> Option<&str> {
        self.catalog.as_deref()
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// What the coordinator says it is, asked as the login: the first
    /// query is where a refused password or a failed handshake shows up.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        match tokio::time::timeout(bound, self.read_version(stage)).await {
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Login,
                server_cancelled: false,
            }),
            Ok(Err(error)) => {
                let failed = attempt.explain(self.explain(error).await);
                Err(self.route.refused_in_the_clear(failed).await)
            }
            Ok(Ok(version)) => {
                let (major, minor, patch) = version_numbers(&version);
                Ok(ServerInfo::new("Trino", version, major, minor, patch))
            }
        }
    }

    async fn read_version(&self, stage: RequestStage) -> Result<String, DriverError> {
        let dialect = TrinoDialect::new(&ServerInfo::new("Trino", "0", 0, 0, 0));
        let stop = TrinoStop::new(self.client.clone());
        let rows = collect_rows(&self.client, &stop, &dialect, "SELECT version()", stage).await?;
        match rows.into_iter().next().and_then(|row| row.into_iter().next()) {
            Some(tablepro_core::value::Value::Text(version)) => Ok(version),
            other => Err(DriverError::Protocol(format!("version() returned {other:?}"))),
        }
    }

    /// A fresh query of its own, asked one trivial question within
    /// `bound`.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let dialect = TrinoDialect::new(&ServerInfo::new("Trino", "0", 0, 0, 0));
        let stop = TrinoStop::new(self.client.clone());
        let checking = collect_rows(&self.client, &stop, &dialect, "SELECT 1", RequestStage::Statement);
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome.map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }
}

/// `435` is major 435; `414-12.0.0` is major 414. A build with no leading
/// number, such as `dev`, is major 0.
fn version_numbers(version: &str) -> (u32, u32, u32) {
    let digits: String = version.chars().take_while(char::is_ascii_digit).collect();
    (digits.parse().unwrap_or(0), 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_reads_its_leading_number() {
        assert_eq!(version_numbers("435"), (435, 0, 0));
        assert_eq!(version_numbers("414-12.0.0"), (414, 0, 0));
        assert_eq!(version_numbers("dev"), (0, 0, 0));
    }
}
