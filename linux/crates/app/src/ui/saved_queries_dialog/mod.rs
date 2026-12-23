mod imp;
mod keyword_prompt;
mod saved_query_listing;
mod saved_query_object;
mod saved_query_object_imp;
mod saved_query_row;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_session::runtime::{ProcessHold, TaskFailure, Tasks, WatchForwarder};
use tablepro_storage::{SavedQueries, SavedQueryFolder, SavedQueryFolders, StorageError};
use uuid::Uuid;

use crate::i18n::{gettext, gettext_f};
use crate::runtime::{spawn_and_deliver, spawn_held};
use crate::services::saved_connection_list::SavedConnectionList;
use crate::services::share_subject::ShareSubject;
use crate::ui::history_dialog::QueryDestination;
pub(crate) use keyword_prompt::{KeywordPrompt, keyword_failure_text};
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
}

// What the last search matched. None shows every query.
type Matched = Rc<RefCell<Option<HashSet<Uuid>>>>;

struct DialogParts {
    store: Option<SavedQueries>,
    folders: Option<SavedQueryFolders>,
    active_connection: Option<Uuid>,
    saved: Rc<SavedConnectionList>,
    tasks: Tasks,
    hold: Rc<dyn ProcessHold>,
    selection: gtk::SingleSelection,
    items: gio::ListStore,
    matched: Matched,
    filter: gtk::CustomFilter,
    sorted: gtk::SortListModel,
}

#[derive(Debug, Clone, Copy)]
enum StoreChange {
    Rename,
    Keyword,
    Move,
    Delete,
}

impl StoreChange {
    fn failure_text(self, error: Option<&StorageError>) -> String {
        match (self, error) {
            (Self::Rename, Some(error)) => rename_failure_text(error),
            (Self::Rename, None) => gettext("The saved query could not be renamed."),
            (Self::Keyword, Some(error)) => keyword_failure_text(error),
            (Self::Keyword, None) => gettext("The keyword could not be set."),
            (Self::Move, Some(error)) => move_failure_text(error, &gettext("Could not move that saved query.")),
            (Self::Move, None) => gettext("Could not move that saved query."),
            (Self::Delete, _) => gettext("Could not delete that saved query."),
        }
    }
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

    pub(crate) fn connect_share_requested<F: Fn(&Self, ShareSubject) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "share-requested",
            false,
            glib::closure_local!(move |dialog: &Self, payload: glib::BoxedAnyObject| {
                f(dialog, payload.borrow::<ShareSubject>().clone());
            }),
        )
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
            row.insert_action_group("saved", Some(&dialog.row_actions(&row)));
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
            self.row_action(row, "open", |dialog, id| {
                dialog.send_query(id, QueryDestination::NewTab)
            }),
            self.row_action(row, "replace", |dialog, id| {
                dialog.send_query(id, QueryDestination::CurrentTab)
            }),
            self.row_action(row, "copy", Self::copy_query),
            self.row_action(row, "rename", Self::prompt_rename),
            self.row_action(row, "keyword", Self::prompt_keyword),
            self.row_action(row, "move", Self::prompt_move),
            self.row_action(row, "share", Self::share_query),
            self.row_action(row, "delete", Self::confirm_delete),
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
        let Some(current) = self
            .object_by_id(id)
            .and_then(|object| object.name().map(str::to_owned))
        else {
            return;
        };
        let dialog = self.downgrade();
        prompt_rename_saved_query(Some(self), current, move |name| {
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
        let object = self.object_by_id(id)?;
        let dialog = self.downgrade();
        Some(saved_query_keyword_prompt(
            store,
            parts.tasks.clone(),
            object.connection_id(),
            id,
            object.keyword().unwrap_or_default(),
            move |keyword| {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.set_keyword(id, keyword);
                }
            },
        ))
    }

    fn prompt_move(&self, id: Uuid) {
        let Some(parts) = self.imp().parts.get() else {
            return;
        };
        let Some(folders) = parts.folders.clone() else {
            return;
        };
        let Some(query) = self.object_by_id(id).and_then(|object| object.saved_query()) else {
            return;
        };
        let owner = query.connection_id;
        let lookup = owner.or(parts.active_connection).unwrap_or_else(Uuid::nil);
        let dialog = self.downgrade();
        drop(spawn_and_deliver(
            &parts.tasks,
            async move {
                let mut list = folders.list(lookup).await?;
                // A global query only fits in a folder with no connection; list() needs a Uuid so filter here.
                if owner.is_none() {
                    list.retain(|folder| folder.connection_id.is_none());
                }
                Ok::<_, StorageError>(folder_destinations(&list))
            },
            move |listed| {
                let Some(dialog) = dialog.upgrade() else {
                    return;
                };
                let destinations = match listed {
                    Ok(Ok(destinations)) => destinations,
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "could not read saved query folders");
                        dialog.add_toast(&move_failure_text(&error, &gettext("Could not read folders.")));
                        return;
                    }
                    Err(failure) => {
                        tracing::warn!(%failure, "reading saved query folders did not finish");
                        dialog.add_toast(&gettext("Could not read folders."));
                        return;
                    }
                };
                let weak = dialog.downgrade();
                let id = query.id;
                prompt_move_saved_query(
                    Some(&dialog),
                    &query.name,
                    query.folder_id,
                    destinations,
                    move |folder| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.move_query(id, folder);
                        }
                    },
                );
            },
        ));
    }

    fn share_query(&self, id: Uuid) {
        let Some(query) = self.object_by_id(id).and_then(|object| object.saved_query()) else {
            return;
        };
        let payload = glib::BoxedAnyObject::new(ShareSubject::query(query.name, query.query, None));
        self.emit_by_name::<()>("share-requested", &[&payload]);
    }

    fn confirm_delete(&self, id: Uuid) {
        let Some(name) = self
            .object_by_id(id)
            .and_then(|object| object.name().map(str::to_owned))
        else {
            return;
        };
        let dialog = self.downgrade();
        confirm_delete_saved_query(Some(self), &name, move || {
            if let Some(dialog) = dialog.upgrade() {
                dialog.delete(id);
            }
        });
    }

    fn rename(&self, id: Uuid, name: String) {
        self.change(StoreChange::Rename, move |store| async move {
            store.rename(id, &name).await
        });
    }

    // A blank keyword takes the query's away.
    fn set_keyword(&self, id: Uuid, keyword: String) {
        self.change(StoreChange::Keyword, move |store| async move {
            store.set_keyword(id, Some(&keyword)).await
        });
    }

    fn move_query(&self, id: Uuid, folder: Option<Uuid>) {
        self.change(StoreChange::Move, move |store| async move {
            store.set_folder(id, folder).await
        });
    }

    fn delete(&self, id: Uuid) {
        self.change(StoreChange::Delete, move |store| async move { store.delete(id).await });
    }

    fn change<W>(&self, change: StoreChange, work: impl FnOnce(SavedQueries) -> W + Send + 'static)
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
            page.set_icon_name(Some(crate::ui::icons::DOCUMENT_OPEN_RECENT));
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

// What a failed rename tells the user. A taken name is the one the user
// can fix from the dialog.
pub(crate) fn rename_failure_text(error: &StorageError) -> String {
    match error {
        StorageError::NameTaken => gettext("That name is already used by another saved query."),
        StorageError::TooLarge { .. } => gettext("That name is too long."),
        StorageError::EmptyName => gettext("Enter a name for the saved query."),
        StorageError::NotFound => gettext("That saved query was deleted elsewhere."),
        StorageError::NotInitialised => gettext("Saved queries are unavailable. Restart TablePro to try again."),
        _ => gettext("The saved query could not be renamed."),
    }
}

pub(crate) fn move_failure_text(error: &StorageError, fallback: &str) -> String {
    match error {
        StorageError::NotFound => gettext("The saved query or destination folder was deleted elsewhere."),
        StorageError::NotInitialised => gettext("Saved queries are unavailable. Restart TablePro to try again."),
        _ => fallback.to_owned(),
    }
}

pub(crate) fn prompt_rename_saved_query(
    parent: Option<&impl IsA<gtk::Widget>>,
    current: String,
    on_rename: impl Fn(String) + 'static,
) {
    let alert = adw::AlertDialog::new(Some(&gettext("Rename Saved Query")), None);
    let entry = adw::EntryRow::builder()
        .title(gettext("Name"))
        .activates_default(true)
        .build();
    entry.set_text(&current);
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    alert.set_extra_child(Some(&group));
    alert.add_response("cancel", &gettext("Cancel"));
    alert.add_response("rename", &gettext("Rename"));
    alert.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("rename"));
    alert.set_close_response("cancel");
    crate::ui::name_entry::require_name(&alert, "rename", &entry);
    alert.set_focus(Some(&entry));

    let entry_ref = entry.downgrade();
    alert.connect_response(None, move |_, response| {
        if response != "rename" {
            return;
        }
        let Some(entry) = entry_ref.upgrade() else {
            return;
        };
        let name = entry.text().trim().to_owned();
        if !name.is_empty() && name != current {
            on_rename(name);
        }
    });
    alert.present(parent);
}

pub(crate) fn confirm_delete_saved_query(
    parent: Option<&impl IsA<gtk::Widget>>,
    name: &str,
    on_delete: impl Fn() + 'static,
) {
    let alert = adw::AlertDialog::new(
        Some(&gettext_f("Delete “{name}”?", &[("name", name)])),
        Some(&gettext(
            "The saved query is deleted. The SQL itself is not run or changed.",
        )),
    );
    alert.add_response("cancel", &gettext("Cancel"));
    alert.add_response("delete", &gettext("Delete"));
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.connect_response(None, move |_, response| {
        if response == "delete" {
            on_delete();
        }
    });
    alert.present(parent);
}

pub(crate) fn saved_query_keyword_prompt(
    store: SavedQueries,
    tasks: Tasks,
    connection: Option<Uuid>,
    id: Uuid,
    current: &str,
    on_set: impl Fn(String) + 'static,
) -> KeywordPrompt {
    let prompt = KeywordPrompt::new(current);
    prompt.follow(store, tasks, connection, id);
    let entry = prompt.entry.downgrade();
    prompt.alert.connect_response(None, move |_, response| {
        if response != keyword_prompt::SET {
            return;
        }
        if let Some(entry) = entry.upgrade() {
            on_set(keyword_prompt::keyword_in(&entry));
        }
    });
    prompt
}

pub(crate) fn folder_destinations(folders: &[SavedQueryFolder]) -> Vec<(Uuid, String)> {
    let ids: HashSet<Uuid> = folders.iter().map(|folder| folder.id).collect();
    let mut children: HashMap<Option<Uuid>, Vec<&SavedQueryFolder>> = HashMap::new();
    for folder in folders {
        // A parent this slice does not hold reads as the top level (core ADR 0052).
        let parent = folder.parent_id.filter(|parent| ids.contains(parent));
        children.entry(parent).or_default().push(folder);
    }
    let mut pending = vec![(None, String::new())];
    let mut visited = HashSet::new();
    let mut destinations = Vec::new();
    while let Some((parent, path)) = pending.pop() {
        for folder in children.get(&parent).into_iter().flatten() {
            if !visited.insert(folder.id) {
                continue;
            }
            let name = folder.name.replace('\\', "\\\\").replace('/', "\\/");
            let path = format!("{path}/{name}");
            destinations.push((folder.id, path.clone()));
            pending.push((Some(folder.id), path));
        }
    }
    destinations.sort_by_cached_key(|(id, path)| (path.to_lowercase(), path.clone(), *id));
    destinations
}

pub(crate) fn prompt_move_saved_query(
    parent: Option<&impl IsA<gtk::Widget>>,
    name: &str,
    current_folder: Option<Uuid>,
    folders: Vec<(Uuid, String)>,
    on_move: impl Fn(Option<Uuid>) + 'static,
) {
    let top = gettext("No Folder");
    let names: Vec<&str> = std::iter::once(top.as_str())
        .chain(folders.iter().map(|(_, path)| path.as_str()))
        .collect();
    let choice = gtk::DropDown::from_strings(&names);
    choice.set_enable_search(true);
    choice.update_property(&[gtk::accessible::Property::Label(&gettext("Folder"))]);
    let at = match current_folder {
        None => 0,
        Some(id) => folders
            .iter()
            .position(|(held, _)| *held == id)
            .and_then(|position| u32::try_from(position + 1).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION),
    };
    choice.set_selected(at);
    choice.set_tooltip_text(names.get(at as usize).copied());
    let dialog = adw::AlertDialog::new(Some(&gettext_f("Move “{name}”", &[("name", name)])), None);
    dialog.set_extra_child(Some(&choice));
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("move", &gettext("Move"));
    dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("move"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("move", false);
    choice.connect_selected_notify(glib::clone!(
        #[weak]
        dialog,
        move |choice| {
            dialog.set_response_enabled(
                "move",
                choice.selected() != gtk::INVALID_LIST_POSITION && choice.selected() != at,
            );
            let label = choice
                .selected_item()
                .and_downcast::<gtk::StringObject>()
                .map(|item| item.string());
            choice.set_tooltip_text(label.as_deref());
        }
    ));
    dialog.set_focus(Some(&choice));
    let choice_ref = choice.downgrade();
    dialog.connect_response(None, move |_, response| {
        if response != "move" {
            return;
        }
        let Some(choice) = choice_ref.upgrade() else {
            return;
        };
        let Some(folder) = folder_destination(&folders, choice.selected()) else {
            return;
        };
        if folder != current_folder {
            on_move(folder);
        }
    });
    dialog.present(parent);
}

pub(crate) fn folder_destination(folders: &[(Uuid, String)], selected: u32) -> Option<Option<Uuid>> {
    if selected == 0 {
        Some(None)
    } else {
        folders.get(selected as usize - 1).map(|(id, _)| Some(*id))
    }
}

pub(crate) fn query_menu(prefix: &str, target: Option<&glib::Variant>) -> gio::Menu {
    let menu = gio::Menu::new();
    let add = |section: &gio::Menu, label: String, action: &str| {
        let item = gio::MenuItem::new(Some(&label), None);
        item.set_action_and_target_value(Some(&format!("{prefix}.{action}")), target);
        section.append_item(&item);
    };
    let open_section = gio::Menu::new();
    add(&open_section, gettext("_Open in New Tab"), "open");
    add(&open_section, gettext("_Replace Current Tab"), "replace");
    add(&open_section, gettext("_Copy SQL"), "copy");
    menu.append_section(None, &open_section);
    let edit_section = gio::Menu::new();
    add(&edit_section, gettext("Re_name…"), "rename");
    add(&edit_section, gettext("Set _Keyword…"), "keyword");
    add(&edit_section, gettext("_Move to Folder…"), "move");
    add(&edit_section, gettext("S_hare…"), "share");
    menu.append_section(None, &edit_section);
    let danger_section = gio::Menu::new();
    add(&danger_section, gettext("_Delete…"), "delete");
    menu.append_section(None, &danger_section);
    menu
}
