use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::client::InfluxClient;
use crate::response::QueryResponse;

/// Everything needed to reach one InfluxDB server.
pub(crate) struct InfluxEndpoint {
    client: InfluxClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl InfluxEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = InfluxClient::new(target, &route, &liveness, environment)?;
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
        }))
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The server's version, and the first request a refused token fails
    /// on. The health check carries the version, then `SHOW DATABASES`
    /// proves the credentials, since `/ping` takes no auth.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let identifying = async {
            let version = self.client.ping(stage).await?;
            // Proves the token: `/ping` answers without one.
            self.client.run(stage, "", "SHOW DATABASES").await?.first()?;
            Ok::<_, DriverError>(version)
        };
        let version = match tokio::time::timeout(bound, identifying).await {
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
        let (release, major, minor, patch) = parse_version(&version);
        Ok(ServerInfo::new("InfluxDB", release, major, minor, patch))
    }

    /// One InfluxQL statement against a database, with the route's own
    /// account of a transport failure.
    pub(crate) async fn run(&self, database: &str, influxql: &str) -> Result<QueryResponse, DriverError> {
        match self.client.run(RequestStage::Statement, database, influxql).await {
            Ok(response) => Ok(response),
            Err(error) => Err(self.explain(error).await),
        }
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// A fresh request of its own, asked one trivial question within
    /// `bound`, for the probe and the link check.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = self.client.run(RequestStage::Statement, "", "SHOW DATABASES");
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome.and_then(QueryResponse::first).map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }
}

/// `1.8.10` or `v2.7.4` as a release string and its three numbers. An
/// unparsed part is zero, so a server that names only `2.7` still sorts.
fn parse_version(header: &str) -> (String, u32, u32, u32) {
    let release = header.trim();
    let release = if release.is_empty() { "unknown" } else { release };
    let digits = release.trim_start_matches(['v', 'V']);
    let mut parts = digits.split('.').map(|part| {
        part.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    });
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (release.to_owned(), major, minor, patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_header_becomes_three_numbers() {
        assert_eq!(parse_version("1.8.10"), ("1.8.10".to_owned(), 1, 8, 10));
        assert_eq!(parse_version("v2.7.4"), ("v2.7.4".to_owned(), 2, 7, 4));
        assert_eq!(parse_version(""), ("unknown".to_owned(), 0, 0, 0));
    }
}
