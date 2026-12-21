use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sqlx::Connection as _;
use sqlx::sqlite::SqliteConnection as SqlxConnection;
use tablepro_core::CallResource;

/// A connection opened for one call and closed after it, as a streamed
/// read uses.
#[derive(Debug)]
pub(crate) struct SqliteStandalone {
    connection: Option<SqlxConnection>,
    abandon: Arc<AtomicBool>,
}

impl SqliteStandalone {
    pub(crate) fn new(connection: SqlxConnection) -> Self {
        Self {
            connection: Some(connection),
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    /// None once closed.
    pub(crate) fn connection(&mut self) -> Option<&mut SqlxConnection> {
        self.connection.as_mut()
    }

    /// Dropped, the connection's worker thread closes the file some time
    /// after the call returns, so a caller that removes the file next can
    /// still find it open, which Windows refuses. Closed here, the file is
    /// shut before the call returns.
    pub(crate) async fn close(&mut self) {
        if let Some(connection) = self.connection.take()
            && let Err(error) = connection.close().await
        {
            tracing::debug!(%error, "the read's own connection did not close cleanly");
        }
    }
}

impl CallResource for SqliteStandalone {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    /// Dropping a connection still open ends its worker thread, which
    /// closes the file once the statement it is running has stopped.
    fn discard(self) {}
}
