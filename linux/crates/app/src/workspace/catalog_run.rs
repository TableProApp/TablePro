use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;

use gtk4::glib::thread_guard::ThreadGuard;
use tablepro_session::Session;
use tokio_util::sync::CancellationToken;

use super::{CloseScope, SaveTicket, WorkspaceHandle};

/// One save of the drops and truncates that wait. Whoever holds it runs
/// the next of them; dropping it ends the save, and leaves what did not
/// land waiting.
pub struct CatalogRun {
    /// The window's messages have to be `Send`, and a database's drop
    /// travels in one with its save. It never leaves the main thread.
    handle: ThreadGuard<WorkspaceHandle>,
    session: Arc<Session>,
    ticket: SaveTicket,
}

impl CatalogRun {
    pub(super) fn new(handle: WorkspaceHandle, session: Arc<Session>, ticket: SaveTicket) -> Self {
        handle.catalog().set_saving(true);
        Self {
            handle: ThreadGuard::new(handle),
            session,
            ticket,
        }
    }

    /// The session the user saved on, which is the only one it runs on.
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    pub(super) fn cancel(&self) -> CancellationToken {
        self.ticket.cancel.clone()
    }

    pub fn is_stopped(&self) -> bool {
        self.ticket.cancel.is_cancelled()
    }

    /// Whether a prompt closing the whole session waits for this save. A
    /// question asked from it would wait for that prompt in turn.
    pub fn holds_up_a_close(&self) -> bool {
        self.handle.asking() == Some(CloseScope::Window)
    }

    /// Wait for `work`, or for Stop Saving. False once stopped.
    pub async fn unless_stopped(&self, work: impl Future<Output = ()>) -> bool {
        let work = pin!(work);
        let stopped = pin!(self.ticket.cancel.cancelled());
        futures::future::select(work, stopped).await;
        !self.is_stopped()
    }
}

impl fmt::Debug for CatalogRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CatalogRun")
            .field("ticket", &self.ticket)
            .finish_non_exhaustive()
    }
}

impl Drop for CatalogRun {
    fn drop(&mut self) {
        // First, so a close the ledger wakes reads what waits as it is now.
        self.handle.catalog().set_saving(false);
        self.handle.ledger().settle(self.ticket.id);
    }
}
