use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, TimeoutPhase, Value};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;
use tablepro_sqlite_dialect::{SqliteVersion, check_runtime_version};

use crate::client::HranaClient;
use crate::errors::statement_error;
use crate::hrana::{PipelineAnswer, Stmt, StmtResult, StreamRequest};

/// Everything needed to reach one server.
pub(crate) struct LibsqlEndpoint {
    client: HranaClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

impl LibsqlEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = HranaClient::new(target, &route, &liveness, environment)?;
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
        }))
    }

    pub(crate) fn client(&self) -> &HranaClient {
        &self.client
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The SQLite the server was built from. The first request is where a
    /// refused token or a failed handshake shows up.
    pub(crate) async fn identify(&self) -> Result<SqliteVersion, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.ask(stage, "SELECT sqlite_version()");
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
        let version = match answer {
            Value::Text(text) => SqliteVersion::parse(&text),
            _ => None,
        }
        .ok_or_else(|| DriverError::Protocol("the server named no SQLite version".to_owned()))?;
        check_runtime_version(&version)?;
        Ok(version)
    }

    pub(crate) async fn explain(&self, error: DriverError) -> DriverError {
        self.route.explain(error).await
    }

    /// A fresh request of its own, asked one trivial question within
    /// `bound`.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = self.ask(RequestStage::Statement, "SELECT 1");
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome.map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }

    /// The one value of a query, on a stream of its own.
    async fn ask(&self, stage: RequestStage, sql: &str) -> Result<Value, DriverError> {
        let requests = [StreamRequest::Execute { stmt: Stmt::query(sql) }, StreamRequest::Close];
        let answer = self.client.pipeline(stage, None, &requests).await?;
        let result = first_result(answer)?;
        let read: StmtResult =
            serde_json::from_str(&result).map_err(|error| DriverError::Protocol(error.to_string()))?;
        read.rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .map(crate::wire_value::WireValue::decode)
            .ok_or_else(|| DriverError::Protocol(format!("`{sql}` gave no value")))
    }
}

fn first_result(answer: PipelineAnswer) -> Result<String, DriverError> {
    let first = answer
        .results
        .into_iter()
        .next()
        .ok_or_else(|| DriverError::Protocol("the server answered no request".to_owned()))?;
    if let Some(error) = first.error {
        return Err(statement_error(error));
    }
    first
        .response
        .and_then(|response| response.result)
        .map(|result| result.get().to_owned())
        .ok_or_else(|| DriverError::Protocol("the server's answer holds no result".to_owned()))
}
