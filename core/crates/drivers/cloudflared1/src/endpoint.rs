use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, TimeoutPhase, Value};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;
use tablepro_sqlite_dialect::{d1_marks_integers, reports_changes};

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
    fn new(raw: RawResult, sql: &str, large: LargeNumber) -> Self {
        let columns = raw.results.columns;
        let large: Vec<LargeNumber> = columns
            .iter()
            .map(|name| match large {
                LargeNumber::Marked if !d1_marks_integers(sql, name) => LargeNumber::Real,
                _ => large,
            })
            .collect();
        Self {
            columns,
            rows: raw
                .results
                .rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .zip(&large)
                        .map(|(cell, large)| decode(cell, *large))
                        .collect()
                })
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
        Ok(D1Statement::new(first, sql, large))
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

    /// Whether the API still answers this token within `bound`.
    pub(crate) async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        let checking = self.client.reach(RequestStage::Statement);
        match tokio::time::timeout(bound, checking).await {
            Ok(outcome) => outcome,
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

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnDefault, ColumnInfo};
    use tablepro_core::dialect::SqlDialect;
    use tablepro_sqlite_dialect::{SqliteDialect, SqliteVersion};

    use super::*;

    #[test]
    fn a_mark_counts_only_in_a_column_the_read_marks() {
        let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));
        let select = |declared: &str| {
            let column = ColumnInfo {
                name: "a \"b".to_owned(),
                column_type: d1.parse_type(declared).unwrap(),
                nullable: true,
                primary_key: false,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment: None,
            };
            format!("SELECT {} FROM t", d1.projection(&column))
        };
        let text = "tablepro:int64:9007199254740993";
        let read = |sql: &str| {
            let answer = serde_json::json!({ "results": { "columns": ["a \"b"], "rows": [[text]] } });
            let statement = D1Statement::new(serde_json::from_value(answer).unwrap(), sql, LargeNumber::Marked);
            statement.rows[0][0].clone()
        };

        assert_eq!(read(&select("INTEGER")), Value::Int(9_007_199_254_740_993));
        assert_eq!(read(&select("TEXT")), Value::Text(text.to_owned()));
    }
}
