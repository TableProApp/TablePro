use std::sync::Arc;
use std::time::Duration;

use http::StatusCode;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, TimeoutPhase};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;

use crate::errors::{api_error, malformed};
use crate::http_client::HttpClient;
use crate::wire::{Envelope, QueryBody, RequestBody};

/// The catalog statements R2 SQL answers without scanning data.
pub(crate) const SHOW_NAMESPACES: &str = "SHOW NAMESPACES";

/// Everything needed to reach one bucket's R2 SQL endpoint.
pub(crate) struct R2SqlEndpoint {
    client: HttpClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl R2SqlEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = HttpClient::new(target, &route, &liveness, environment)?;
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

    /// The first request, which proves the token and the handshake. R2
    /// SQL names no version, so it only has to answer.
    pub(crate) async fn identify(&self) -> Result<(), DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.run(stage, SHOW_NAMESPACES);
        match tokio::time::timeout(bound, asking).await {
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Login,
                server_cancelled: false,
            }),
            Ok(Err(error)) => {
                let failed = attempt.explain(self.explain(error).await);
                Err(self.route.refused_in_the_clear(failed).await)
            }
            Ok(Ok(_)) => Ok(()),
        }
    }

    /// A fresh request of its own, asked the cheapest catalog question
    /// within `bound`, for the probe.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = self.run(RequestStage::Statement, SHOW_NAMESPACES);
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome.map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// Run one statement and read its result body.
    pub(crate) async fn run(&self, stage: RequestStage, sql: &str) -> Result<QueryBody, DriverError> {
        let body = serde_json::to_vec(&RequestBody { query: sql })
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let (status, body) = self.client.post(stage, body).await?;
        decode(status, &body)
    }
}

/// Read the envelope, or fail by its status: a decoded answer that is not
/// a success is the server's refusal, and one that will not decode is a
/// protocol error.
fn decode(status: StatusCode, body: &[u8]) -> Result<QueryBody, DriverError> {
    let Ok(envelope) = serde_json::from_slice::<Envelope>(body) else {
        return Err(malformed(status, body));
    };
    if !envelope.success || !status.is_success() {
        return Err(api_error(status, &envelope.errors));
    }
    Ok(envelope.result.unwrap_or_default())
}

impl Default for QueryBody {
    fn default() -> Self {
        Self {
            schema: Vec::new(),
            rows: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_successful_envelope_yields_its_result() {
        let body = br#"{"success":true,"errors":[],"result":{"schema":[],"rows":[]}}"#;

        assert!(decode(StatusCode::OK, body).is_ok());
    }

    #[test]
    fn a_failed_envelope_is_the_servers_refusal() {
        let body = br#"{"success":false,"errors":[{"code":10001,"message":"bad query"}]}"#;

        let error = decode(StatusCode::BAD_REQUEST, body);
        assert!(matches!(error, Err(DriverError::Server(_))), "{error:?}");
    }

    #[test]
    fn a_two_hundred_with_success_false_still_fails() {
        let body = br#"{"success":false,"errors":[{"code":0,"message":"nope"}]}"#;

        assert!(decode(StatusCode::OK, body).is_err());
    }

    #[test]
    fn an_unreadable_body_is_a_protocol_error() {
        assert!(matches!(
            decode(StatusCode::OK, b"not json"),
            Err(DriverError::Protocol(_))
        ));
    }
}
