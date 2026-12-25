use std::sync::Arc;

use tablepro_core::DriverError;
use tokio_postgres::CancelToken;

use super::cockroach_session::CockroachSession;
use crate::physical::PgEndpoint;

/// How to stop what a session's connection is running.
#[derive(Clone)]
pub(crate) struct RunningStatement {
    endpoint: Arc<PgEndpoint>,
    token: CancelToken,
    cockroach: Option<CockroachSession>,
}

impl RunningStatement {
    pub(crate) fn new(endpoint: Arc<PgEndpoint>, token: CancelToken, cockroach: Option<CockroachSession>) -> Self {
        Self {
            endpoint,
            token,
            cockroach,
        }
    }

    /// Returns once the server has acted on every request, so nothing
    /// sent after it can be what it stops.
    pub(crate) async fn stop(self) -> Result<(), DriverError> {
        let request = self.endpoint.cancel_request(&self.token);
        match &self.cockroach {
            None => request.await,
            Some(session) => {
                let behind = self.endpoint.run_alone(session.cancel_sql());
                let (requested, stopped) = futures_util::join!(request, behind);
                requested.and(stopped)
            }
        }
    }
}
