use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{
    ConnectEnvironment, DriverError, LivenessPolicy, LossPhase, NetworkTarget, ServerInfo, StopReason, StopRequest,
    TimeoutPhase,
};
use tablepro_net::http::{HttpRoute, RequestStage};
use tablepro_net::tls::CertificateRequests;
use tokio::time::Instant;

use crate::client::{Answer, SnowflakeClient};
use crate::rest::{Parameters, RowType, StatementRequest, StatementResponse};

/// How often a long statement is polled while the server runs it.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Everything needed to reach one Snowflake account.
pub(crate) struct SnowflakeEndpoint {
    client: SnowflakeClient,
    route: HttpRoute,
    liveness: LivenessPolicy,
    certificate_requests: CertificateRequests,
    database: Option<String>,
}

/// One statement's finished result: its columns and every cell as text.
pub(crate) struct Resultset {
    pub columns: Vec<RowType>,
    pub rows: Vec<Vec<Option<String>>>,
}

impl SnowflakeEndpoint {
    pub(crate) fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Arc<Self>, DriverError> {
        let route = HttpRoute::new(target, &liveness);
        let (client, certificate_requests) = SnowflakeClient::new(target, &route, &liveness, environment)?;
        Ok(Arc::new(Self {
            client,
            route,
            liveness,
            certificate_requests,
            database: target.database.clone().filter(|name| !name.is_empty()),
        }))
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The version the account runs, asked as the login: the first
    /// request is where a refused token or a failed handshake shows up.
    pub(crate) async fn identify(&self) -> Result<ServerInfo, DriverError> {
        let bound = self.liveness.connect_timeout + self.liveness.login_timeout;
        let attempt = self.certificate_requests.attempt();
        let stage = RequestStage::Login {
            tls_requested: self.route.tls_requested(),
        };
        let asking = self.ask(stage, "SELECT CURRENT_VERSION()");
        let value = match tokio::time::timeout(bound, asking).await {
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
            Ok(Ok(value)) => value,
        };
        let version = value.unwrap_or_default();
        let (major, minor, patch) = version_numbers(&version);
        Ok(ServerInfo::new("Snowflake", version, major, minor, patch))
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

    /// Build a statement request for `sql`, naming the connection's
    /// database. The server cap is the deadline in whole seconds, one
    /// at least, so the server never stops a statement before the app
    /// would.
    pub(crate) fn request<'a>(&'a self, sql: &'a str, deadline: Option<Instant>) -> StatementRequest<'a> {
        StatementRequest {
            statement: sql,
            timeout: deadline.map(|deadline| {
                let remaining = deadline.saturating_duration_since(Instant::now());
                (remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0)).max(1)
            }),
            database: self.database.as_deref(),
            schema: None,
            warehouse: None,
            role: None,
            parameters: Parameters::default(),
        }
    }

    /// Run a statement to its end and gather up to `row_cap` rows across
    /// every partition. A stop posts the cancel endpoint and gives back
    /// what stopped the call.
    pub(crate) async fn run(
        &self,
        stage: RequestStage,
        request: &StatementRequest<'_>,
        row_cap: Option<u64>,
        stop: &StopRequest,
    ) -> Result<Resultset, DriverError> {
        let response = self
            .await_result(stage, self.client.submit(stage, request).await?, stop)
            .await?;
        let handle = response.statement_handle.clone();
        let columns = response.result_set_meta_data.row_type.clone();
        let partitions = response.result_set_meta_data.partition_info.len();
        let mut rows = response.data;
        let mut partition = 1;
        while partition < partitions && under_cap(rows.len(), row_cap) {
            if stop.is_requested() {
                return Err(self.stopped(handle.as_deref(), stop).await);
            }
            let Some(handle) = handle.as_deref() else {
                break;
            };
            let more = self
                .await_result(
                    stage,
                    self.client.fetch(stage, handle, Some(partition as u64)).await?,
                    stop,
                )
                .await?;
            rows.extend(more.data);
            partition += 1;
        }
        Ok(Resultset { columns, rows })
    }

    /// Poll a submitted statement until it is finished, stopping if asked.
    async fn await_result(
        &self,
        stage: RequestStage,
        mut answer: Answer,
        stop: &StopRequest,
    ) -> Result<StatementResponse, DriverError> {
        loop {
            let handle = match answer {
                Answer::Ready(response) => return Ok(*response),
                Answer::Running(handle) => handle,
            };
            tokio::select! {
                biased;
                () = stop.requested() => return Err(self.stopped(Some(&handle), stop).await),
                () = tokio::time::sleep(POLL_INTERVAL) => {}
            }
            answer = self.client.fetch(stage, &handle, None).await?;
        }
    }

    /// Post the cancel endpoint for a running statement, then report what
    /// stopped the call.
    async fn stopped(&self, handle: Option<&str>, stop: &StopRequest) -> DriverError {
        if let Some(handle) = handle {
            let _ = self.client.cancel(handle).await;
        }
        stop_cause(stop.reason())
    }

    /// The one value of a query, with no stop and no partitions.
    async fn ask(&self, stage: RequestStage, sql: &str) -> Result<Option<String>, DriverError> {
        let request = self.request(sql, None);
        let stop = StopRequest::new();
        let result = self.run(stage, &request, Some(1), &stop).await?;
        Ok(result
            .rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .flatten())
    }
}

fn under_cap(read: usize, cap: Option<u64>) -> bool {
    cap.is_none_or(|cap| u64::try_from(read).is_ok_and(|read| read <= cap))
}

pub(crate) fn stop_cause(reason: Option<StopReason>) -> DriverError {
    match reason {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        },
        Some(StopReason::Shutdown) => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
        Some(StopReason::Cancelled) | None => DriverError::Cancelled,
    }
}

/// `8.40.3` is major 8, minor 40.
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
        assert_eq!(version_numbers("8.40.3"), (8, 40, 3));
        assert_eq!(version_numbers("not a version"), (0, 0, 0));
    }

    #[test]
    fn a_row_cap_bounds_how_many_partitions_are_fetched() {
        assert!(under_cap(5, Some(10)));
        assert!(under_cap(10, Some(10)));
        assert!(!under_cap(11, Some(10)));
        assert!(under_cap(1_000, None));
    }
}
