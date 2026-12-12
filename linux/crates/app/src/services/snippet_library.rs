// The built-in snippets and the saved queries' keywords, which expand as the macOS app's do (Linux ADR 0050).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::glib;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_session::runtime::{Tasks, WatchForwarder};
use tablepro_storage::SavedQueries;
pub use tablepro_storage::saved_queries::{OfferedSnippet, SnippetOrigin};
use tablepro_storage::saved_queries::{SavedQuery, offered_snippets};
use uuid::Uuid;

use crate::runtime::spawn_and_deliver;

/// One per application. GTK-thread only.
#[derive(Default)]
pub struct SnippetLibrary {
    keyword_queries: RefCell<Rc<[SavedQuery]>>,
    // Only the newest read lands, so a slow one never puts back what a later write changed.
    reads: Cell<u64>,
    following: RefCell<Option<WatchForwarder>>,
}

impl SnippetLibrary {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn follow(self: &Rc<Self>, store: SavedQueries, tasks: Tasks) {
        let library = Rc::downgrade(self);
        let changes = store.changes();
        let forwarder = WatchForwarder::new(
            changes,
            move |_| {
                if let Some(library) = library.upgrade() {
                    library.read(store.clone(), &tasks);
                }
            },
            |future| {
                glib::spawn_future_local(future);
            },
        );
        self.following.replace(Some(forwarder));
    }

    fn read(self: &Rc<Self>, store: SavedQueries, tasks: &Tasks) {
        let read = self.reads.get().wrapping_add(1);
        self.reads.set(read);
        let library = Rc::downgrade(self);
        drop(spawn_and_deliver(
            tasks,
            async move { store.with_keywords().await },
            move |listed| {
                let Some(library) = library.upgrade() else {
                    return;
                };
                if library.reads.get() != read {
                    return;
                }
                match listed {
                    Ok(Ok(queries)) => {
                        library.keyword_queries.replace(queries.into());
                    }
                    Ok(Err(error)) => tracing::warn!(code = error.code(), "the saved query keywords were not read"),
                    Err(failure) => tracing::warn!(%failure, "the saved query keywords read did not finish"),
                }
            },
        ));
    }

    // A keyword shadows the built-in with its trigger.
    pub fn offered(&self, connection: Option<Uuid>, grammar: SqlGrammar) -> Vec<OfferedSnippet> {
        let queries = self.keyword_queries.borrow().clone();
        offered_snippets(&queries, connection, grammar)
    }
}

impl std::fmt::Debug for SnippetLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnippetLibrary")
            .field("keyword_queries", &self.keyword_queries.borrow().len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "snippet_library_tests.rs"]
mod tests;
