mod imp;
mod saved_query_listing;
mod saved_query_object;
mod saved_query_object_imp;
mod saved_query_row;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_session::runtime::{ProcessHold, TaskFailure, Tasks, WatchForwarder};
use tablepro_storage::saved_queries::{SavedQuery, SavedQueryFolder, SavedQueryFolders};
use tablepro_storage::{SavedQueries, StorageError};
use uuid::Uuid;

use crate::i18n::gettext;
use crate::runtime::{spawn_and_deliver, spawn_held};
use crate::services::saved_connection_list::SavedConnectionList;
use crate::services::share_subject::ShareSubject;
use crate::ui::history_dialog::QueryDestination;
use crate::ui::saved_query_commands::{
    self, COPY, DELETE, KEYWORD, KeywordPrompt, MOVE, OPEN, QueryChange, RENAME, REPLACE, SHARE,
};
use crate::ui::workspace::folder_destinations;
use saved_query_listing::{Listing, matches};
use saved_query_object::SavedQueryObject;
pub(super) use saved_query_row::SavedQueryRow;

glib::wrapper! {
    pub struct SavedQueriesDialog(ObjectSubclass<imp::SavedQueriesDialog>)
        @extends adw::Dialog, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub(crate) struct SavedQueriesDialogInit {
    pub store: Option<SavedQueries>,
    pub folders: Option<SavedQueryFolders>,
    // Its connection's queries are listed first.
    pub active_connection: Option<Uuid>,
    // Its scope narrows the list, and its scope signal reads it again.
    pub saved: Rc<SavedConnectionList>,
    pub tasks: Tasks,
    pub hold: Rc<dyn ProcessHold>,
    // Opens the sheet that makes a link of the query.
    pub share: Rc<dyn Fn(ShareSubject)>,
}

const ACTIONS: &str = "saved";

// What the last search matched. None shows every query.
type Matched = Rc<RefCell<Option<HashSet<Uuid>>>>;

struct DialogParts {
    store: Option<SavedQueries>,
    folders: Option<SavedQueryFolders>,
    active_connection: Option<Uuid>,
    saved: Rc<SavedConnectionList>,
    tasks: Tasks,
    hold: Rc<dyn ProcessHold>,
    share: Rc<dyn Fn(ShareSubject)>,
    selection: gtk::SingleSelection,
    items: gio::ListStore,
    matched: Matched,
    filter: gtk::CustomFilter,
    sorted: gtk::SortListModel,
}

impl SavedQueriesDialog {
    pub(crate) fn new(init: SavedQueriesDialogInit) -> Self {
        let dialog: Self = glib::Object::new();
        let items = gio::ListStore::new::<SavedQueryObject>();
        let matched = Matched::default();
        let filter = matching_filter(matched.clone());
        let filtered = gtk::FilterListModel::new(Some(items.clone()), Some(filter.clone()));
        let sorted = gtk::SortListModel::new(Some(filtered), None::<gtk::Sorter>);
        sorted.set_section_sorter(Some(&by_group()));
        let selection = gtk::SingleSelection::builder()
            .model(&sorted)
            .autoselect(false)
            .can_unselect(true)
            .build();
        let changes = init.store.as_ref().map(SavedQueries::changes);
        let weak = dialog.downgrade();
        // The load starts a new generation, so a list of the old scope on its way is dropped.
        let observer = init.saved.connect_scope_changed(move || {
            if let Some(dialog) = weak.upgrade() {
                dialog.load();
            }
        });
        dialog.imp().scope_observer.set(Some(observer));
        // The workspace keeps a closed dialog until the next one opens.
        dialog.connect_closed(|dialog| dialog.imp().unfollow_scope());
        let _ = dialog.imp().parts.set(DialogParts {
            store: init.store,
            folders: init.folders,
            active_connection: init.active_connection,
            saved: init.saved,
            tasks: init.tasks,
            hold: init.hold,
            share: init.share,
            selection,
            items,
            matched,
            filter,
            sorted,
        });
        dialog.setup_list();
        dialog.connect_controls();
        let loading = adw::StatusPage::builder()
            .title(gettext("Loading Saved Queries"))
            .paintable(&adw::SpinnerPaintable::new(Some(&dialog)))
            .build();
        dialog.imp().stack.add_named(&loading, Some("loading"));
        dialog.imp().stack.set_visible_child_name("loading");
        if let Some(changes) = changes {
            let weak = dialog.downgrade();
            dialog.imp().changes.replace(Some(WatchForwarder::new(
                changes,
                move |_| {
                    if let Some(dialog) = weak.upgrade() {
                        dialog.load();
                    }
                },
                |future| {
                    glib::spawn_future_local(future);
                },
            )));
        } else {
            dialog.load_failed();
        }
        dialog
    }

    pub(crate) fn connect_query_chosen<F: Fn(&Self, QueryDestination, String) + 'static>(&self, f: F) {
        let f = Rc::new(f);
        for destination in [QueryDestination::NewTab, QueryDestination::CurrentTab] {
            let f = f.clone();
            self.connect_closure(
                destination.signal(),
                false,
                glib::closure_local!(move |dialog: &Self, query: String| f(dialog, destination, query)),
            );
        }
    }

    fn setup_list(&self) {
        let imp = self.imp();
        let Some(parts) = imp.parts.get() else {
            return;
        };
        let list_view = imp.list_view.get();
        list_view.set_model(Some(&parts.selection));
        list_view.set_factory(Some(&self.row_factory()));
        list_view.set_header_factory(Some(&connection_header_factory()));
        let dialog = self.downgrade();
        list_view.connect_activate(move |list_view, position| {
            let id = list_view
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<SavedQueryObject>()
                .and_then(|object| object.id());
            if let (Some(dialog), Some(id)) = (dialog.upgrade(), id) {
                dialog.send_query(id, QueryDestination::NewTab);
            }
        });
    }

    fn connect_controls(&self) {
        let imp = self.imp();
        let dialog = self.downgrade();
        imp.search_entry.connect_search_changed(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.search();
            }
        });
        let dialog = self.downgrade();
        imp.retry_button.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.load();
            }
        });
    }

    fn row_factory(&self) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let dialog = self.downgrade();
        factory.connect_setup(move |_, object| {
            let (Some(item), Some(dialog)) = (object.downcast_ref::<gtk::ListItem>(), dialog.upgrade()) else {
                return;
            };
            let row = SavedQueryRow::default();
            row.insert_action_group(ACTIONS, Some(&dialog.row_actions(&row)));
            item.set_child(Some(&row));
        });
        factory.connect_bind(|_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let (Some(row), Some(saved)) = (
                item.child().and_downcast::<SavedQueryRow>(),
                item.item().and_downcast::<SavedQueryObject>(),
            ) {
                row.bind(&saved);
            }
        });
        factory.connect_unbind(|_, object| {
            if let Some(row) = object
                .downcast_ref::<gtk::ListItem>()
                .and_then(|item| item.child().and_downcast::<SavedQueryRow>())
            {
                row.unbind();
            }
        });
        factory
    }

    fn row_actions(&self, row: &SavedQueryRow) -> gio::SimpleActionGroup {
        let actions = gio::SimpleActionGroup::new();
        actions.add_action_entries([
            self.row_action(row, OPEN, |dialog, id| dialog.send_query(id, QueryDestination::NewTab)),
            self.row_action(row, REPLACE, |dialog, id| {
                dialog.send_query(id, QueryDestination::CurrentTab)
            }),
            self.row_action(row, COPY, Self::copy_query),
            self.row_action(row, RENAME, Self::prompt_rename),
            self.row_action(row, KEYWORD, Self::prompt_keyword),
            self.row_action(row, MOVE, Self::prompt_folder),
            self.row_action(row, SHARE, Self::share_query),
            self.row_action(row, DELETE, Self::confirm_delete),
        ]);
        actions
    }

    // Acts on whichever query the row shows when it is picked, since the
    // list view binds its rows again as it scrolls.
    fn row_action(
        &self,
        row: &SavedQueryRow,
        name: &str,
        act: fn(&Self, Uuid),
    ) -> gio::ActionEntry<gio::SimpleActionGroup> {
        let (dialog, row) = (self.downgrade(), row.downgrade());
        gio::ActionEntry::<gio::SimpleActionGroup>::builder(name)
            .activate(move |_, _, _| {
                if let (Some(dialog), Some(id)) = (dialog.upgrade(), row.upgrade().and_then(|row| row.id())) {
                    act(&dialog, id);
                }
            })
            .build()
    }

    fn object_by_id(&self, id: Uuid) -> Option<SavedQueryObject> {
        let parts = self.imp().parts.get()?;
        parts
            .items
            .iter::<SavedQueryObject>()
            .filter_map(Result::ok)
            .find(|object| object.id() == Some(id))
    }

    fn query_by_id(&self, id: Uuid) -> Option<SavedQuery> {
        self.object_by_id(id).and_then(|object| object.saved().cloned())
    }

    fn send_query(&self, id: Uuid, destination: QueryDestination) {
        let Some(query) = self
            .object_by_id(id)
            .and_then(|object| object.query().map(str::to_owned))
        else {
            return;
        };
        self.emit_by_name::<()>(destination.signal(), &[&query]);
        self.close();
    }

    fn copy_query(&self, id: Uuid) {
        if let Some(query) = self
            .object_by_id(id)
            .and_then(|object| object.query().map(str::to_owned))
        {
            crate::ui::clipboard::copy_text(self, query, |message| self.add_toast(message));
        }
    }

    fn prompt_rename(&self, id: Uuid) {
        let Some(query) = self.query_by_id(id) else {
            return;
        };
        let dialog = self.downgrade();
        saved_query_commands::ask_name(Some(self), &query, move |name| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.rename(id, name);
            }
        });
    }

    fn prompt_keyword(&self, id: Uuid) {
        if let Some(prompt) = self.keyword_prompt(id) {
            prompt.alert.present(Some(self));
        }
    }

    fn keyword_prompt(&self, id: Uuid) -> Option<KeywordPrompt> {
        let parts = self.imp().parts.get()?;
        let store = parts.store.clone()?;
        let query = self.query_by_id(id)?;
        let prompt = KeywordPrompt::new(query.keyword.as_deref().unwrap_or_default());
        prompt.follow(store, parts.tasks.clone(), query.connection_id, id);
        let dialog = self.downgrade();
        prompt.connect_set(move |keyword| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.set_keyword(id, keyword);
            }
        });
        Some(prompt)
    }

    fn prompt_folder(&self, id: Uuid) {
        let Some(parts) = self.imp().parts.get() else {
            return;
        };
        let (Some(store), Some(query)) = (parts.folders.clone(), self.query_by_id(id)) else {
            return;
        };
        // No connection has the nil id, so this lists only the folders every connection shows, which are the
        // ones a query of every connection can be filed in.
        let owner = query.connection_id.unwrap_or_default();
        let dialog = self.downgrade();
        drop(spawn_and_deliver(
            &parts.tasks,
            async move { store.list(owner).await },
            move |listed| {
                // A closed dialog has nowhere to ask.
                if let Some(dialog) = dialog.upgrade().filter(|dialog| dialog.is_mapped()) {
                    dialog.folders_arrived(&query, listed);
                }
            },
        ));
    }

    fn folders_arrived(
        &self,
        query: &SavedQuery,
        listed: Result<Result<Vec<SavedQueryFolder>, StorageError>, TaskFailure>,
    ) {
        let folders = match listed {
            Ok(Ok(folders)) => folder_destinations(folders, query.connection_id),
            Ok(Err(error)) => {
                tracing::warn!(%error, "could not read the saved query folders");
                None
            }
            Err(failure) => {
                tracing::warn!(%failure, "the saved query folders read did not finish");
                None
            }
        };
        let Some(folders) = folders else {
            self.add_toast(&QueryChange::Move.failure_text(None));
            return;
        };
        let (dialog, id) = (self.downgrade(), query.id);
        saved_query_commands::ask_folder(Some(self), query, folders, move |folder| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.move_to(id, folder);
            }
        });
    }

    fn share_query(&self, id: Uuid) {
        let (Some(parts), Some(query)) = (self.imp().parts.get(), self.query_by_id(id)) else {
            return;
        };
        // A subject with no dialect takes the engine in front, which another connection's query is not for.
        // An empty one names no engine.
        let dialect = query
            .connection_id
            .filter(|connection| parts.active_connection != Some(*connection))
            .map(|connection| {
                parts
                    .saved
                    .get(connection)
                    .map(|saved| saved.driver_id)
                    .unwrap_or_default()
            });
        (parts.share)(ShareSubject::query(query.name, query.query, dialect));
    }

    fn confirm_delete(&self, id: Uuid) {
        let Some(query) = self.query_by_id(id) else {
            return;
        };
        let dialog = self.downgrade();
        saved_query_commands::ask_deletion(Some(self), &query, move || {
            if let Some(dialog) = dialog.upgrade() {
                dialog.delete(id);
            }
        });
    }

    fn rename(&self, id: Uuid, name: String) {
        self.change(QueryChange::Rename, move |store| async move {
            store.rename(id, &name).await
        });
    }

    fn set_keyword(&self, id: Uuid, keyword: String) {
        self.change(QueryChange::Keyword, move |store| async move {
            store.set_keyword(id, Some(&keyword)).await
        });
    }

    fn move_to(&self, id: Uuid, folder: Option<Uuid>) {
        self.change(QueryChange::Move, move |store| async move {
            store.set_folder(id, folder).await
        });
    }

    fn delete(&self, id: Uuid) {
        self.change(QueryChange::Delete, move |store| async move { store.delete(id).await });
    }

    fn change<W>(&self, change: QueryChange, work: impl FnOnce(SavedQueries) -> W + Send + 'static)
    where
        W: Future<Output = Result<(), StorageError>> + Send + 'static,
    {
        let Some(parts) = self.imp().parts.get() else {
            return;
        };
        let Some(store) = parts.store.clone() else {
            return;
        };
        let (send, received) = tokio::sync::oneshot::channel();
        spawn_held(&parts.tasks, parts.hold.as_ref(), async move {
            let _ = send.send(work(store).await);
        });
        let dialog = self.downgrade();
        glib::spawn_future_local(async move {
            let done = received.await;
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let failure = match done {
                Ok(Ok(())) => None,
                Ok(Err(error)) => {
                    tracing::warn!(%error, ?change, "a saved query change failed");
                    Some(change.failure_text(Some(&error)))
                }
                Err(failure) => {
                    tracing::warn!(%failure, ?change, "a saved query change did not finish");
                    Some(change.failure_text(None))
                }
            };
            if let Some(message) = failure {
                dialog.add_toast(&message);
                dialog.load();
            }
        });
    }

    fn load(&self) {
        let imp = self.imp();
        let Some(parts) = imp.parts.get() else {
            return;
        };
        let Some(store) = parts.store.clone() else {
            return;
        };
        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);
        let active = parts.active_connection;
        let scope = parts.saved.scope().map(|scope| scope.with(active));
        let dialog = self.downgrade();
        drop(spawn_and_deliver(
            &parts.tasks,
            async move {
                let queries = match scope {
                    Some(scope) => store.list_for(&scope.connections).await,
                    None => store.list(None).await,
                };
                queries.map(|queries| Listing::new(queries, active))
            },
            move |listed| {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.list_arrived(generation, listed);
                }
            },
        ));
    }

    fn list_arrived(&self, generation: u64, listed: Result<Result<Listing, StorageError>, TaskFailure>) {
        let imp = self.imp();
        if imp.load_generation.get() != generation {
            return;
        }
        let listing = match listed {
            Ok(Ok(listing)) => listing,
            Ok(Err(error)) => {
                tracing::warn!(%error, "could not read the saved queries");
                self.load_failed();
                return;
            }
            Err(failure) => {
                tracing::warn!(%failure, "the saved queries read did not finish");
                self.load_failed();
                return;
            }
        };
        let Some(parts) = imp.parts.get() else {
            return;
        };
        let selected = parts
            .selection
            .selected_item()
            .and_downcast::<SavedQueryObject>()
            .and_then(|object| object.id());
        let objects: Vec<SavedQueryObject> = listing
            .queries
            .into_iter()
            .map(|(group, saved)| SavedQueryObject::new(saved, group))
            .collect();
        parts.items.splice(0, parts.items.n_items(), &objects);
        imp.snapshot.replace(listing.snapshot);
        imp.listed.set(true);
        // The ids the search matched may have changed with the list.
        self.search();
        if let Some(id) = selected {
            let position = (0..parts.sorted.n_items()).find(|&position| {
                parts
                    .sorted
                    .item(position)
                    .and_downcast::<SavedQueryObject>()
                    .and_then(|object| object.id())
                    == Some(id)
            });
            parts
                .selection
                .set_selected(position.unwrap_or(gtk::INVALID_LIST_POSITION));
        }
        self.show_results();
    }

    fn load_failed(&self) {
        let imp = self.imp();
        let reason = gettext("The saved queries file could not be read. It may be damaged.");
        if imp.listed.get() {
            self.add_toast(&reason);
            return;
        }
        imp.error_page.set_description(Some(&reason));
        imp.stack.set_visible_child_name("error");
    }

    // Matching runs on the blocking pool over the snapshot the last read
    // built, and only the newest search's answer is applied.
    fn search(&self) {
        let imp = self.imp();
        let Some(parts) = imp.parts.get() else {
            return;
        };
        let generation = imp.search_generation.get().wrapping_add(1);
        imp.search_generation.set(generation);
        let needle = imp.search_entry.text().to_string();
        if needle.trim().is_empty() {
            self.apply_matches(None);
            return;
        }
        let snapshot = imp.snapshot.borrow().clone();
        let matching = parts.tasks.spawn_blocking_task(move || matches(&snapshot, &needle));
        let dialog = self.downgrade();
        glib::spawn_future_local(async move {
            let found = matching.await;
            if let Some(dialog) = dialog.upgrade() {
                dialog.search_finished(generation, found);
            }
        });
    }

    fn search_finished(&self, generation: u64, found: Result<HashSet<Uuid>, TaskFailure>) {
        if self.imp().search_generation.get() != generation {
            return;
        }
        match found {
            Ok(found) => self.apply_matches(Some(found)),
            Err(failure) => tracing::warn!(%failure, "the saved queries search did not finish"),
        }
    }

    fn apply_matches(&self, found: Option<HashSet<Uuid>>) {
        let Some(parts) = self.imp().parts.get() else {
            return;
        };
        parts.matched.replace(found);
        parts.filter.changed(gtk::FilterChange::Different);
        self.show_results();
    }

    fn show_results(&self) {
        let imp = self.imp();
        let Some(parts) = imp.parts.get() else {
            return;
        };
        if !imp.listed.get() {
            return;
        }
        if parts.sorted.n_items() > 0 {
            imp.stack.set_visible_child_name("list");
            return;
        }
        let page = &imp.status_page;
        if imp.search_entry.text().trim().is_empty() {
            page.set_icon_name(Some(crate::ui::icons::SAVED_QUERY));
            page.set_title(&gettext("No Saved Queries"));
            page.set_description(Some(&gettext(
                "Save a query from the editor and it will be listed here.",
            )));
        } else {
            page.set_icon_name(Some(crate::ui::icons::SYSTEM_SEARCH));
            page.set_title(&gettext("No Matches"));
            page.set_description(Some(&gettext("Try a different search term.")));
        }
        imp.stack.set_visible_child_name("empty");
    }

    fn add_toast(&self, message: &str) {
        self.imp().toast_overlay.add_toast(crate::ui::plain_toast(message));
    }
}

fn matching_filter(matched: Matched) -> gtk::CustomFilter {
    gtk::CustomFilter::new(move |object| {
        let matched = matched.borrow();
        let Some(found) = matched.as_ref() else {
            return true;
        };
        object
            .downcast_ref::<SavedQueryObject>()
            .and_then(SavedQueryObject::id)
            .is_some_and(|id| found.contains(&id))
    })
}

// Each connection is a section. Every query within one compares equal,
// so the store's order holds inside it.
fn by_group() -> gtk::CustomSorter {
    gtk::CustomSorter::new(|a, b| {
        let group = |object: &glib::Object| object.downcast_ref::<SavedQueryObject>().map(SavedQueryObject::group);
        group(a).cmp(&group(b)).into()
    })
}

fn connection_header_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(header) = object.downcast_ref::<gtk::ListHeader>() else {
            return;
        };
        let label = gtk::Label::builder()
            .xalign(0.0)
            .margin_top(12)
            .margin_bottom(6)
            .margin_start(6)
            .build();
        label.add_css_class("heading");
        header.set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let Some(header) = object.downcast_ref::<gtk::ListHeader>() else {
            return;
        };
        let Some(label) = header.child().and_downcast::<gtk::Label>() else {
            return;
        };
        let saved = header.item().and_downcast::<SavedQueryObject>();
        label.set_label(&section_title(saved.as_ref()));
    });
    factory
}

// The queries with no connection show in every one, and keep no connection's name.
fn section_title(saved: Option<&SavedQueryObject>) -> String {
    match saved {
        Some(saved) if saved.id().is_some() && saved.connection_id().is_none() => gettext("All Connections"),
        saved => saved
            .and_then(SavedQueryObject::connection_name)
            .unwrap_or_default()
            .to_owned(),
    }
}
