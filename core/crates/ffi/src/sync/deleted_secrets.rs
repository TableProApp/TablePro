// The secrets of a connection another device deleted. Its envelopes take them only while passwords sync, so the store
// lists them with the deletion and this side deletes them after each store write (core ADR 0170).

use std::sync::Arc;

use tablepro_session::runtime::Tasks;
use tablepro_storage::{ConnectionListSnapshot, ConnectionStore};
use tokio::sync::watch;
use tokio_util::task::AbortOnDropHandle;

use crate::host::SecretDeleter;
use crate::library::{LibraryWrites, deleting};

#[derive(Clone)]
pub(crate) struct DeletedSecrets {
    pub(crate) store: ConnectionStore,
    pub(crate) writes: LibraryWrites,
    pub(crate) deleter: Arc<dyn SecretDeleter>,
    pub(crate) tasks: Tasks,
}

impl DeletedSecrets {
    // Ends when the handle drops, with the service.
    pub(crate) fn start(self) -> AbortOnDropHandle<()> {
        let changes = self.store.subscribe();
        let tasks = self.tasks.clone();
        tasks.spawn_owned(self.run(changes))
    }

    // One the system refused stays listed, and the next store write or start tries again.
    async fn run(self, mut changes: watch::Receiver<ConnectionListSnapshot>) {
        loop {
            self.settle().await;
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    // The library's lock keeps a pulled secret from landing for an id the same moment brings back.
    async fn settle(&self) {
        // That host checks the file first, and `forget_deleted_elsewhere` deletes them then.
        if self.store.is_vouched_for_by_its_host() {
            return;
        }
        let store = self.store.clone();
        let waiting = self
            .tasks
            .spawn_blocking_task(move || store.has_secrets_to_delete_blocking())
            .await;
        if !matches!(waiting, Ok(Ok(true))) {
            return;
        }
        let held = Arc::clone(&self.writes).lock_owned().await;
        let (store, delete) = (self.store.clone(), deleting(self.deleter.clone()));
        let settled = self
            .tasks
            .spawn_blocking_task(move || {
                let _held = held;
                store.delete_waiting_secrets_blocking(delete)
            })
            .await;
        match settled {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(code = error.code(), "a deleted connection's secrets stay listed"),
            Err(_) => tracing::warn!("deleting a deleted connection's secrets stopped"),
        }
    }
}
