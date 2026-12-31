use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::api::TypesenseApi;

/// Everything needed to reach one server: the client every request runs
/// on and the route behind it, which alone can say what a closed stream
/// or a login in the clear meant.
pub(crate) struct TypesenseEndpoint {
    api: TypesenseApi,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl TypesenseEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (api, certificate_requests) = TypesenseApi::new(target, &route, &liveness, environment)?;
        Ok(Self {
            api,
            route,
            liveness,
            certificate_requests,
        })
    }

    pub(crate) fn api(&self) -> &TypesenseApi {
        &self.api
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The login's first request, where a wrong key or a failed handshake
    /// shows up, then the version for the dialect.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let attempt = self.certificate_requests.attempt();
        let logging_in = async {
            self.api.health(stage).await?;
            self.api.version().await
        };
        let version = match tokio::time::timeout(bound, logging_in).await {
            Err(_) => {
                return Err(DriverError::Timeout {
                    phase: TimeoutPhase::Login,
                    server_cancelled: false,
                });
            }
            Ok(Err(error)) => {
                let failed = attempt.explain(self.route.explain(error).await);
                return Err(self.route.refused_in_the_clear(failed).await);
            }
            Ok(Ok(version)) => version,
        };
        let (major, minor, patch) = version_numbers(&version);
        Ok(ServerInfo::new("Typesense", version, major, minor, patch))
    }

    /// A fresh request of its own, asked the one trivial question within
    /// `bound`.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        match tokio::time::timeout(bound, self.api.health(RequestStage::Statement)).await {
            Ok(outcome) => outcome,
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }
}

/// `27.1` is major 27, minor 1. An empty or odd version reads as zeros.
fn version_numbers(version: &str) -> (u32, u32, u32) {
    let mut parts = version.split('.').map(|part| part.trim().parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    (next(), next(), next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_splits_into_major_minor_and_patch() {
        assert_eq!(version_numbers("27.1"), (27, 1, 0));
        assert_eq!(version_numbers("0.25.2"), (0, 25, 2));
        assert_eq!(version_numbers(""), (0, 0, 0));
    }
}
