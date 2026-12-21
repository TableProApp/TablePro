use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use sqlx::Connection as _;
use sqlx::sqlite::SqliteConnection as SqlxConnection;
use tablepro_core::CallResource;
use tokio::sync::{Mutex, MutexGuard};

/// A connection opened for one call and closed after it, as a streamed
/// read uses. The call keeps a handle of its own, so it still closes the
/// connection when the supervisor drops a read that outlasted its grace.
#[derive(Debug, Clone)]
pub(crate) struct SqliteStandalone {
    connection: Arc<Mutex<Option<SqlxConnection>>>,
    abandon: Arc<AtomicBool>,
}

impl SqliteStandalone {
    pub(crate) fn new(connection: SqlxConnection) -> Self {
        Self {
            connection: Arc::new(Mutex::new(Some(connection))),
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    /// None once closed.
    pub(crate) async fn lock(&self) -> MutexGuard<'_, Option<SqlxConnection>> {
        self.connection.lock().await
    }

    pub(crate) async fn close(&self, within: Duration) {
        let closed = tokio::time::timeout(within, async {
            if let Some(connection) = self.connection.lock().await.take() {
                connection.close().await
            } else {
                Ok(())
            }
        })
        .await;
        log_close(closed);
    }
}

/// Dropped, a connection's worker thread closes the file some time after
/// the call returns, so a caller that removes the file next can still find
/// it open, which Windows refuses. Closed here, the file is shut before
/// the call returns.
pub(crate) async fn close(connection: SqlxConnection, within: Duration) {
    log_close(tokio::time::timeout(within, connection.close()).await);
}

fn log_close(closed: Result<Result<(), sqlx::Error>, tokio::time::error::Elapsed>) {
    match closed {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(%error, "a read's own connection did not close cleanly"),
        Err(_) => tracing::debug!("a read's own connection is still closing"),
    }
}

impl CallResource for SqliteStandalone {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    /// The call closes the connection itself once the read is over.
    fn discard(self) {}
}
