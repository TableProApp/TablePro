use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sqlx::Connection as _;
use sqlx::sqlite::SqliteConnection as SqlxConnection;
use tablepro_core::{CallResource, DriverError, LossPhase};
use tokio::sync::{Mutex, OwnedMappedMutexGuard, OwnedMutexGuard};
use tokio::task::JoinHandle;

/// A connection opened for one call and closed after it, as a streamed
/// read uses.
///
/// Dropped, a connection closes its file on its worker thread some time
/// after the call returned, and a caller that removes the file next can
/// still find it open, which Windows refuses. So nothing here is dropped
/// open: the open runs on a task of its own, which a stop never cuts
/// short, and the close the call's tracked work runs takes the
/// connection once the open and the read are done with it.
#[derive(Debug)]
pub(crate) struct SqliteStandalone {
    slot: Arc<Mutex<Opened>>,
    abandon: Arc<AtomicBool>,
}

#[derive(Debug)]
pub(crate) enum Opened {
    Opening(JoinHandle<Result<SqlxConnection, DriverError>>),
    Open(SqlxConnection),
    Failed(DriverError),
    Closed,
}

impl Opened {
    // A wait cut short leaves the open running and its handle here, for the next one to wait on.
    async fn settle(&mut self) {
        let Self::Opening(open) = self else {
            return;
        };
        *self = match open.await {
            Ok(Ok(connection)) => Self::Open(connection),
            Ok(Err(error)) => Self::Failed(error),
            Err(error) => Self::Failed(DriverError::Protocol(format!(
                "opening the database file stopped: {error}"
            ))),
        };
    }
}

impl SqliteStandalone {
    /// Starts `open`, and returns the call's resource with the future
    /// that closes what the open made, for `OwnedCalls::run_read_then_close`.
    pub(crate) fn opening<O>(open: O) -> (Self, impl Future<Output = ()> + Send + 'static)
    where
        O: Future<Output = Result<SqlxConnection, DriverError>> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(Opened::Opening(tokio::spawn(open))));
        let closing = slot.clone();
        let standalone = Self {
            slot,
            abandon: Arc::new(AtomicBool::new(false)),
        };
        (standalone, close(closing))
    }

    /// The connection once the open is done, or why there is none.
    pub(crate) async fn connection(&self) -> Result<OwnedMappedMutexGuard<Opened, SqlxConnection>, DriverError> {
        let mut opened = self.slot.clone().lock_owned().await;
        opened.settle().await;
        OwnedMutexGuard::try_map(opened, |opened| match opened {
            Opened::Open(connection) => Some(connection),
            Opened::Opening(_) | Opened::Failed(_) | Opened::Closed => None,
        })
        .map_err(|mut opened| match std::mem::replace(&mut *opened, Opened::Closed) {
            Opened::Failed(error) => error,
            Opened::Opening(_) | Opened::Open(_) | Opened::Closed => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
        })
    }
}

async fn close(slot: Arc<Mutex<Opened>>) {
    let mut opened = slot.lock().await;
    opened.settle().await;
    let Opened::Open(connection) = std::mem::replace(&mut *opened, Opened::Closed) else {
        return;
    };
    if let Err(error) = connection.close().await {
        tracing::debug!(%error, "a read's own connection did not close cleanly");
    }
}

impl CallResource for SqliteStandalone {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    /// The close the call runs shuts the connection, whatever happens to
    /// this handle.
    fn discard(self) {}
}
