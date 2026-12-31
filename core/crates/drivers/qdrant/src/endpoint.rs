use std::time::Duration;

use http::Method;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::rest::QdrantHttp;

/// Qdrant has one flat namespace of collections, shown under a single
/// group so the sidebar has a database to open.
pub(crate) const GROUP: &str = "default";

/// Everything needed to reach one server: the HTTP client over the
/// transport and the route behind it, for what only the route can say
/// about a failure.
pub(crate) struct QdrantEndpoint {
    http: QdrantHttp,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl QdrantEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (http, certificate_requests) = QdrantHttp::new(target, &route, &liveness, environment)?;
        Ok(Self {
            http,
            route,
            liveness,
            certificate_requests,
        })
    }

    pub(crate) fn http(&self) -> &QdrantHttp {
        &self.http
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// What the server is, proven against the API key. `GET /collections`
    /// is the first authenticated request, so a wrong key or a failed
    /// handshake shows up here; the version is read from the unauthenticated
    /// root and left empty when it cannot be.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let attempt = self.certificate_requests.attempt();
        let answered = self
            .http
            .send_within(Method::GET, "/collections", None, stage, bound)
            .await;
        let collections = match answered {
            Ok(answer) => answer,
            Err(error) => {
                let failed = attempt.explain(self.explain(error).await);
                return Err(self.route.refused_in_the_clear(failed).await);
            }
        };
        collections.result(stage)?;
        Ok(self.server_info(bound).await)
    }

    async fn server_info(&self, bound: Duration) -> ServerInfo {
        let answered = self
            .http
            .send_within(Method::GET, "/", None, RequestStage::Statement, bound)
            .await;
        let version = answered
            .ok()
            .filter(crate::rest::Answer::ok)
            .and_then(|answer| serde_json::from_slice::<serde_json::Value>(&answer.body).ok())
            .and_then(|root| root.get("version").and_then(|value| value.as_str().map(str::to_owned)))
            .unwrap_or_default();
        let (major, minor, patch) = version_numbers(&version);
        ServerInfo::new("Qdrant", version, major, minor, patch)
    }

    /// A fresh request of its own, the readiness check, within `bound`.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let answered = self
            .http
            .send_within(Method::GET, "/readyz", None, RequestStage::Statement, bound)
            .await?;
        if answered.ok() {
            return Ok(());
        }
        Err(crate::errors::status_error(
            answered.status,
            &answered.body,
            RequestStage::Statement,
        ))
    }

    /// A stream that closed may be the transport's doing, such as an SSH
    /// master that exited, which says more than "connection lost".
    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    pub(crate) fn probe_timeout(&self) -> Duration {
        self.liveness.probe_timeout
    }
}

/// `1.12.4` is major 1, minor 12, patch 4. A build suffix after a dash
/// is ignored.
fn version_numbers(version: &str) -> (u32, u32, u32) {
    let release = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts = release.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    (next(), next(), next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_splits_into_major_minor_and_patch() {
        assert_eq!(version_numbers("1.12.4"), (1, 12, 4));
        assert_eq!(version_numbers("1.13.0-dev"), (1, 13, 0));
        assert_eq!(version_numbers("not a version"), (0, 0, 0));
    }
}
