// A saved plan lives as long as its connection. The connection can go by the person's own delete, a pull, a team that
// deletes it or lets the account go, or a wiped account, so no screen is asked to clean up: the plans are checked against
// what this device holds when the history opens and whenever that changes.

use std::sync::Arc;
use std::time::Duration;

use tablepro_session::runtime::Tasks;
use tablepro_storage::query_history::held_connections_blocking;
use tablepro_storage::{ConnectionStore, QueryHistory, StoragePaths};
use tokio::sync::Notify;
use tokio_util::task::AbortOnDropHandle;

use crate::error::CoreError;

const RETRY_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub(crate) struct PlanCleanup {
    work: Work,
    asked: Arc<Notify>,
    _running: Arc<AbortOnDropHandle<()>>,
}

#[derive(Clone)]
struct Work {
    history: QueryHistory,
    paths: StoragePaths,
    library: ConnectionStore,
    tasks: Tasks,
}

impl PlanCleanup {
    // Ends when the last handle drops, with the history.
    pub(crate) fn start(history: QueryHistory, paths: StoragePaths, library: ConnectionStore, tasks: &Tasks) -> Self {
        let work = Work {
            history,
            paths,
            library,
            tasks: tasks.clone(),
        };
        let asked = Arc::new(Notify::new());
        let running = tasks.spawn_owned(work.clone().run_when_asked(asked.clone()));
        Self {
            work,
            asked,
            _running: Arc::new(running),
        }
    }

    pub(crate) fn ask(&self) {
        self.asked.notify_one();
    }

    pub(crate) async fn run(&self) -> Result<(), CoreError> {
        self.work.run().await
    }
}

impl Work {
    async fn run_when_asked(self, asked: Arc<Notify>) {
        let mut library = self.library.subscribe();
        loop {
            let failed = match self.run().await {
                Ok(()) => false,
                Err(error) => {
                    tracing::warn!(%error, "the plans of deleted connections are still here, and the cleanup runs again");
                    true
                }
            };
            tokio::select! {
                () = asked.notified() => {}
                changed = library.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = tokio::time::sleep(RETRY_AFTER), if failed => {}
            }
        }
    }

    async fn run(&self) -> Result<(), CoreError> {
        // The plans come first: a connection made after this read has none of them.
        let named = self.history.connections_with_plans().await?;
        if named.is_empty() {
            return Ok(());
        }
        let (paths, library) = (self.paths.clone(), self.library.clone());
        let held = self
            .tasks
            .spawn_blocking_task(move || held_connections_blocking(&paths, &library))
            .await
            .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))??;
        for connection in named {
            if !held.contains(&connection) {
                self.history.delete_plans_for_connection(connection).await?;
                tracing::info!(%connection, "deleted the plans of a connection that is gone");
            }
        }
        Ok(())
    }
}
