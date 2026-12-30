use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, TimeoutPhase, Value};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;
use tablepro_sqlite_dialect::{SqliteVersion, check_runtime_version};

use crate::client::D1Client;
use crate::value::decode;
use crate::wire::RawResult;

/// Everything needed to reach one D1 database.
pub(crate) struct D1Endpoint {
    client: D1Client,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
}

/// One statement's result, decoded.
pub(crate) struct D1Statement {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub changes: u64,
}

impl From<RawResult> for D1Statement {
    fn from(raw: RawResult) -> Self {
        Self {
            columns: raw.results.columns,
            rows: raw
                .results
                .rows
                .into_iter()
                .map(|row| row.into_iter().map(decode).collect())
                .collect(),
            changes: raw.meta.changes,
        }
    }
}

impl D1Endpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = D1Client::new(target, &route, &liveness, environment)?;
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

    /// One statement to the API, its single result decoded.
    pub(crate) async fn query_one(
        &self,
        stage: RequestStage,
        sql: &str,
        params: &[Json],
    ) -> Result<D1Statement, DriverError> {
        let results = self.client.query(stage, sql, params).await?;
        let first = results
            .into_iter()
            .next()
            .ok_or_else(|| DriverError::Protocol("the server answered no statement".to_owned()))?;
        Ok(D1Statement::from(first))
    }

    /// The SQLite the database runs. The first request is where a refused
    /// token or a failed handshake shows up.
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

    /// A fresh request, asked one trivial question within `bound`.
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

    /// The one value of a query.
    async fn ask(&self, stage: RequestStage, sql: &str) -> Result<Value, DriverError> {
        let statement = self.query_one(stage, sql, &[]).await?;
        statement
            .rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .ok_or_else(|| DriverError::Protocol(format!("`{sql}` gave no value")))
    }
}
