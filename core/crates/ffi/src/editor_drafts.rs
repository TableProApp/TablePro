use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use tablepro_session::runtime::Tasks;
use tablepro_storage::{DraftId, DraftScope, DraftStore, StorageError};

use crate::error::CoreError;
use crate::library::{parse_id, parse_ids};
use crate::runtime::on_runtime;

// The text of each open editor tab, a file per tab, so it outlives the app being ended. A tab keeps its draft's id, a
// UUID the app makes, beside its other state. A scope groups the drafts that go together, such as one connection's
// window: 1 to 128 letters, digits, dots, underscores and hyphens.
#[derive(uniffi::Object)]
pub struct EditorDraftStore {
    store: DraftStore,
    changes: Arc<Changes>,
    tasks: Tasks,
}

impl EditorDraftStore {
    pub(crate) fn new(store: DraftStore, tasks: Tasks) -> Arc<Self> {
        Arc::new(Self {
            store,
            changes: Arc::default(),
            tasks,
        })
    }
}

#[uniffi::export]
impl EditorDraftStore {
    // Calls for one draft land in the order they were made, also when a cancelled one is still writing.
    pub async fn write(&self, scope: String, id: String, text: String) -> Result<(), CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let (store, changes) = (self.store.clone(), self.changes.clone());
        let turn = changes.turn();
        self.blocking(move || changes.apply(&scope, id, turn, || store.write_blocking(&scope, id, &text)))
            .await
    }

    // None where there is no draft. A file that is not text fails with `storage.draft_not_utf8` and is left as it is:
    // `move_aside` keeps its bytes from the tab's next write.
    pub async fn read(&self, scope: String, id: String) -> Result<Option<String>, CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.blocking(move || store.read_blocking(&scope, id)).await
    }

    // Returns the path the file has now, which neither `retain` nor a write touches.
    pub async fn move_aside(&self, scope: String, id: String) -> Result<String, CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.blocking(move || store.move_aside_blocking(&scope, id, SystemTime::now()))
            .await
            .map(|path| path.display().to_string())
    }

    // For a tab the person closed. A draft that is not there is no error.
    pub async fn delete(&self, scope: String, id: String) -> Result<(), CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let (store, changes) = (self.store.clone(), self.changes.clone());
        let turn = changes.turn();
        self.blocking(move || changes.apply(&scope, id, turn, || store.delete_blocking(&scope, id)))
            .await
    }

    // Deletes the scope's drafts that `keep` does not name, once the tabs are restored. Returns how many went.
    pub async fn retain(&self, scope: String, keep: Vec<String>) -> Result<u64, CoreError> {
        let scope = DraftScope::new(&scope)?;
        let keep = parse_ids(&keep)?.into_iter().map(DraftId::from_uuid).collect();
        let store = self.store.clone();
        let removed = self.blocking(move || store.retain_blocking(&scope, &keep)).await?;
        Ok(u64::try_from(removed).unwrap_or(u64::MAX))
    }

    // Every draft of the scope, those moved aside too, for a connection the person deleted.
    pub async fn delete_scope(&self, scope: String) -> Result<(), CoreError> {
        let scope = DraftScope::new(&scope)?;
        let store = self.store.clone();
        self.blocking(move || store.delete_scope_blocking(&scope)).await
    }
}

impl EditorDraftStore {
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, CoreError> {
        let tasks = self.tasks.clone();
        on_runtime(&self.tasks, async move {
            tasks
                .spawn_blocking_task(work)
                .await
                .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))?
                .map_err(CoreError::from)
        })
        .await
    }
}

fn address(scope: &str, id: &str) -> Result<(DraftScope, DraftId), CoreError> {
    Ok((DraftScope::new(scope)?, DraftId::from_uuid(parse_id(id)?)))
}

// Blocking work starts in any order, so each change takes its turn as it is called and one that a newer change of the
// same draft overtook is dropped.
#[derive(Default)]
struct Changes {
    turns: AtomicU64,
    applied: Mutex<HashMap<(DraftScope, DraftId), u64>>,
}

impl Changes {
    fn turn(&self) -> u64 {
        self.turns.fetch_add(1, Ordering::Relaxed)
    }

    fn apply(
        &self,
        scope: &DraftScope,
        id: DraftId,
        turn: u64,
        change: impl FnOnce() -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let mut applied = self.applied.lock().unwrap_or_else(PoisonError::into_inner);
        let draft = (scope.clone(), id);
        if applied.get(&draft).is_some_and(|last| *last > turn) {
            return Ok(());
        }
        change()?;
        applied.insert(draft, turn);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_a_newer_one_overtook_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = DraftStore::new(dir.path().to_owned());
        let changes = Changes::default();
        let scope = DraftScope::default();
        let (typed, closed) = (DraftId::new(), DraftId::new());
        let [older, newer] = [changes.turn(), changes.turn()];
        let write = |id, turn, text| {
            changes
                .apply(&scope, id, turn, || store.write_blocking(&scope, id, text))
                .unwrap();
        };

        write(typed, newer, "SELECT 2");
        write(typed, older, "SELECT 1");
        changes
            .apply(&scope, closed, newer, || store.delete_blocking(&scope, closed))
            .unwrap();
        write(closed, older, "SELECT 1");

        assert_eq!(store.read_blocking(&scope, typed).unwrap().as_deref(), Some("SELECT 2"));
        assert_eq!(
            store.read_blocking(&scope, closed).unwrap(),
            None,
            "a late write brought a closed tab back"
        );
    }

    #[test]
    fn a_change_that_failed_leaves_the_turn_to_the_next() {
        let changes = Changes::default();
        let scope = DraftScope::default();
        let id = DraftId::new();
        let [older, newer] = [changes.turn(), changes.turn()];
        let mut written = false;

        let failed = changes.apply(&scope, id, older, || Err(StorageError::Schema("full".to_owned())));
        changes
            .apply(&scope, id, newer, || {
                written = true;
                Ok(())
            })
            .unwrap();

        assert!(failed.is_err());
        assert!(written);
    }
}
