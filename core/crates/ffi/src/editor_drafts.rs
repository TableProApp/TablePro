use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use tablepro_session::runtime::Tasks;
use tablepro_storage::{DraftId, DraftScope, DraftStore, DraftSummary, StorageError};
use tokio::sync::oneshot;

use crate::error::CoreError;
use crate::history::millis;
use crate::library::{parse_id, parse_ids};

// The text of each open editor tab, a file per tab, so it outlives the app being ended. A tab keeps its draft's id, a
// UUID the app makes, beside its other state. A scope groups the drafts that go together, such as one connection's
// window: 1 to 128 letters, digits, dots, underscores and hyphens. Calls take effect in the order they were made, also
// one whose caller was cancelled, so leaving a screen loses no text and no late write brings back a deleted draft.
#[derive(uniffi::Object)]
pub struct EditorDraftStore {
    store: DraftStore,
    calls: Arc<Calls>,
    tasks: Tasks,
}

// `head` is the text's start, enough to tell the draft from the others.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EditorDraftInfo {
    pub id: String,
    pub edited_at_ms: i64,
    pub head: String,
}

impl From<DraftSummary> for EditorDraftInfo {
    fn from(draft: DraftSummary) -> Self {
        Self {
            id: draft.id.to_string(),
            edited_at_ms: millis(draft.edited_at),
            head: draft.head,
        }
    }
}

impl EditorDraftStore {
    pub(crate) fn new(store: DraftStore, tasks: Tasks) -> Arc<Self> {
        Arc::new(Self {
            store,
            calls: Arc::default(),
            tasks,
        })
    }
}

#[uniffi::export]
impl EditorDraftStore {
    pub async fn write(&self, scope: String, id: String, text: String) -> Result<(), CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.in_order(move || store.write_blocking(&scope, id, &text)).await
    }

    // None where there is no draft. A file that is not text fails with `storage.draft_not_utf8` and is left as it is:
    // `move_aside` keeps its bytes from the tab's next write.
    pub async fn read(&self, scope: String, id: String) -> Result<Option<String>, CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.in_order(move || store.read_blocking(&scope, id)).await
    }

    // The one written last first. For an app that has no tabs, whose drafts are the list of what is open.
    pub async fn list(&self, scope: String) -> Result<Vec<EditorDraftInfo>, CoreError> {
        let scope = DraftScope::new(&scope)?;
        let store = self.store.clone();
        let drafts = self.in_order(move || store.list_blocking(&scope)).await?;
        Ok(drafts.into_iter().map(EditorDraftInfo::from).collect())
    }

    // Returns the path the file has now, which neither `retain` nor a write touches.
    pub async fn move_aside(&self, scope: String, id: String) -> Result<String, CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.in_order(move || store.move_aside_blocking(&scope, id, SystemTime::now()))
            .await
            .map(|path| path.display().to_string())
    }

    // For a tab the person closed. A draft that is not there is no error.
    pub async fn delete(&self, scope: String, id: String) -> Result<(), CoreError> {
        let (scope, id) = address(&scope, &id)?;
        let store = self.store.clone();
        self.in_order(move || store.delete_blocking(&scope, id)).await
    }

    // Deletes the scope's drafts that `keep` does not name, once the tabs are restored. Returns how many went.
    pub async fn retain(&self, scope: String, keep: Vec<String>) -> Result<u64, CoreError> {
        let scope = DraftScope::new(&scope)?;
        let keep = parse_ids(&keep)?.into_iter().map(DraftId::from_uuid).collect();
        let store = self.store.clone();
        let removed = self.in_order(move || store.retain_blocking(&scope, &keep)).await?;
        Ok(u64::try_from(removed).unwrap_or(u64::MAX))
    }

    // Every draft of the scope, those moved aside too, for a connection the person deleted.
    pub async fn delete_scope(&self, scope: String) -> Result<(), CoreError> {
        let scope = DraftScope::new(&scope)?;
        let store = self.store.clone();
        self.in_order(move || store.delete_scope_blocking(&scope)).await
    }
}

impl EditorDraftStore {
    async fn in_order<T: Send + 'static>(
        &self,
        call: impl FnOnce() -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, CoreError> {
        let (answer, answered) = oneshot::channel();
        self.calls.push(Box::new(move || {
            // Nobody waits for a cancelled call's answer.
            let _ = answer.send(call());
        }));
        let calls = self.calls.clone();
        // A dropped handle leaves its task running, so a cancelled caller still has its call made.
        drop(self.tasks.spawn_blocking_task(move || calls.run_next()));
        answered
            .await
            .map_err(|_| CoreError::failed("ffi.panicked", "a call on the drafts panicked".to_owned()))?
            .map_err(CoreError::from)
    }
}

fn address(scope: &str, id: &str) -> Result<(DraftScope, DraftId), CoreError> {
    Ok((DraftScope::new(scope)?, DraftId::from_uuid(parse_id(id)?)))
}

type Call = Box<dyn FnOnce() + Send>;

// Blocking tasks start in any order, so each one makes the call that has waited longest rather than its own.
#[derive(Default)]
struct Calls {
    waiting: Mutex<VecDeque<Call>>,
    running: Mutex<()>,
}

impl Calls {
    fn push(&self, call: Call) {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(call);
    }

    fn run_next(&self) {
        let _running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let next = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
        if let Some(call) = next {
            call();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_call_that_panics_says_so_and_leaves_the_next_to_run() {
        let dir = tempfile::tempdir().unwrap();
        let drafts = EditorDraftStore::new(DraftStore::new(dir.path().to_owned()), crate::runtime::tasks().unwrap());

        let panicked = drafts.in_order::<()>(|| panic!("a full disk")).await.unwrap_err();
        let next = drafts.in_order(|| Ok(7)).await.unwrap();

        assert_eq!(panicked.code(), "ffi.panicked");
        assert_eq!(next, 7);
    }
}
