use std::sync::Arc;

use tablepro_core::DriverError;
use tokio_postgres::CancelToken;

use super::cockroach_session::CursorSession;
use crate::physical::PgEndpoint;

/// How to stop what a session's connection is running.
#[derive(Clone)]
pub(crate) struct RunningStatement {
    endpoint: Arc<PgEndpoint>,
    token: CancelToken,
    cursor: Option<CursorSession>,
}

impl RunningStatement {
    pub(crate) fn new(endpoint: Arc<PgEndpoint>, token: CancelToken, cursor: Option<CursorSession>) -> Self {
        Self {
            endpoint,
            token,
            cursor,
        }
    }

    /// Returns once the server has acted on every request, so nothing
    /// sent after it can be what it stops.
    pub(crate) async fn stop(self) -> Result<(), DriverError> {
        let request = self.endpoint.cancel_request(&self.token);
        let Some(cursor) = self.cursor else {
            return request.await;
        };
        let behind = async {
            match cursor.cancel_sql().await {
                Some(sql) => self.endpoint.run_alone(sql).await,
                None => Ok(()),
            }
        };
        let (requested, stopped) = futures_util::join!(request, behind);
        requested.and(stopped)
    }
}
