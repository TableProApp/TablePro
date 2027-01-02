use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, TimeoutPhase, Value};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;
use tablepro_sqlite_dialect::reports_changes;

use crate::client::D1Client;
use crate::value::{LargeNumber, decode};
use crate::wire::{QueryBody, RawResult};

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

impl D1Statement {
    fn new(raw: RawResult, large: LargeNumber) -> Self {
        Self {
            columns: raw.results.columns,
            rows: raw
                .results
                .rows
                .into_iter()
                .map(|row| row.into_iter().map(|cell| decode(cell, large)).collect())
                .collect(),
            changes: raw.meta.changes,
        }
    }
}

fn own_changes(count: &RawResult) -> Option<u64> {
    count.results.rows.first()?.first()?.as_u64()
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

    /// One statement to the API, its single result decoded. A write is
    /// counted by the rows it changed itself, not those of its triggers.
    pub(crate) async fn query_one(
        &self,
        stage: RequestStage,
        sql: &str,
        params: &[Json],
        large: LargeNumber,
    ) -> Result<D1Statement, DriverError> {
        let writes = reports_changes(sql);
        let results = if writes {
            let count = QueryBody {
                sql: "SELECT changes()",
                params: &[],
            };
            self.client.batch(stage, &[QueryBody { sql, params }, count]).await?
        } else {
            self.client.query(stage, sql, params).await?
        };
        let mut results = results.into_iter();
        let mut first = results
            .next()
            .ok_or_else(|| DriverError::Protocol("the server answered no statement".to_owned()))?;
        // A `WITH` that only reads changes nothing and leaves `changes()`
        // at an earlier statement's count.
        if first.meta.changes > 0
            && let Some(own) = results.next().as_ref().and_then(own_changes)
        {
            first.meta.changes = own;
        }
        Ok(D1Statement::new(first, large))
    }

    /// The first request is where a refused token or a failed handshake
    /// shows up. D1 refuses `sqlite_version()`, so it asks for nothing.
    pub(crate) async fn log_in(&self) -> Result<(), DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.ask(stage, "SELECT 1");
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
        let statement = self.query_one(stage, sql, &[], LargeNumber::Unmarked).await?;
        statement
            .rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .ok_or_else(|| DriverError::Protocol(format!("`{sql}` gave no value")))
    }
}
