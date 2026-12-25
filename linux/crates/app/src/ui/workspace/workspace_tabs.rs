use crate::ui::browse_tab::InitialSort;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;

use tablepro_core::meta::TableRef;
use tablepro_session::{Session, SessionKey};
use tablepro_storage::{DraftId, DraftScope};
use uuid::Uuid;

use crate::ui::browse_tab::{BrowseTabInput, GridInput, PagingInput, SaveInput, TableFilter};
use crate::ui::discard_alert::{RefreshChoice, confirm_refresh};
use crate::ui::editor::SqlEditor;
use crate::ui::structure_tab::StructureMode;
use crate::workspace::{
    CloseScope, EditorFileRecord, PendingState, RestoredDrafts, TabRecord, WorkspaceFileName, WorkspaceLoad,
    WorkspaceRecord, WorkspaceSaveError,
};

use super::editor_label::EditorLabel;
use super::structure_target::StructureTarget;
use super::tab_factory::EditorPreview;
use super::tab_index::TabIndex;
use super::tab_rename::RenameSeed;
use super::tab_spec::{TabSpec, TablePage};
use super::workspace_persistence::reopen;
use super::{
    ClosedTabDescriptor, EditorInput, OpenMode, WorkspaceInput, WorkspaceModel, WorkspaceSender, WorkspaceTab,
};
use crate::runtime::DeliverInput;

impl WorkspaceModel {
    pub(super) fn on_editor_input(&mut self, input: EditorInput) {
        match input {
            EditorInput::RunStateChanged(id, running) => self.on_editor_tab_run_state_changed(id, running),
            EditorInput::RunFinished(id, outcome) => self.on_editor_tab_run_finished(id, outcome),
            EditorInput::ContentChanged(id) => self.on_editor_tab_content_changed(id),
            EditorInput::FileChanged(id) => self.on_editor_tab_file_changed(id),
            EditorInput::DatabaseChanged(id) => self.on_editor_tab_database_changed(id),
            EditorInput::TransactionChanged => self.on_editor_transaction_changed(),
            EditorInput::FollowCatalog {
                tab_id,
                database,
                session,
            } => self.follow_catalog(tab_id, database, session),
            EditorInput::DatabaseOpened(session) => self.on_database_opened(&session),
        }
    }

    /// Read the saved tabs of the session just adopted, and the editor
    /// text that goes with them, off the GTK thread.
    pub(super) fn restore_workspace_tabs(&mut self, key: SessionKey) {
        let input = self.input.clone();
        let loading = self.storage.workspaces().load(&key);
        let store = self.drafts.store().clone();
        let scope = WorkspaceFileName::for_key(&key).draft_scope();
        let tasks = self.tasks.clone();
        glib::spawn_future_local(async move {
            let load = loading.await;
            let referenced: Vec<DraftId> = match &load {
                WorkspaceLoad::Restored(record) => saved_drafts(record).collect(),
                WorkspaceLoad::Empty | WorkspaceLoad::Blocked(_) => Vec::new(),
            };
            let reading = tasks.spawn_blocking_task(move || RestoredDrafts::read_blocking(&store, &scope, referenced));
            let drafts = reading.await.unwrap_or_default();
            input.deliver(WorkspaceInput::WorkspaceLoaded(LoadedWorkspace { key, load, drafts }));
        });
    }

    /// Rebuild the saved tabs, then start writing the tab list.
    ///
    /// Nothing is written for the session before this: a write would
    /// replace the saved tabs before they were read.
    pub(super) fn on_workspace_loaded(&mut self, loaded: LoadedWorkspace) {
        let LoadedWorkspace { key, load, drafts } = loaded;
        let RestoredDrafts { mut texts, unreadable } = drafts;
        match load {
            WorkspaceLoad::Restored(record) => {
                self.retain_drafts(&key, saved_drafts(&record));
                // Selecting moves the focus with it, which a session that
                // joins behind the tab the user works in must not take.
                let shows_none = self.tab_view.selected_page().is_none();
                let active = reopen(record, |tab| self.reopen_tab(tab, &mut texts));
                match active {
                    Some(page) if shows_none => self.tab_view.set_selected_page(&page),
                    Some(page) => {
                        self.index.remember(&page);
                        self.refresh_title();
                    }
                    None => {}
                }
            }
            WorkspaceLoad::Empty => self.retain_drafts(&key, std::iter::empty()),
            // Which drafts the file names is unknown, so none is deleted.
            WorkspaceLoad::Blocked(_) => self.layout_banner.set_revealed(true),
        }
        if unreadable > 0 {
            self.show_toast(&crate::i18n::ngettext_f(
                "Saved text of {n} query tab could not be read. The file was kept.",
                "Saved text of {n} query tabs could not be read. The files were kept.",
                unreadable,
                &[("n", &unreadable.to_string())],
            ));
        }
        self.workspace
            .attach(key, &self.tab_view, self.workspace_tabs.clone(), self.index.clone());
        self.persist_workspace_state();
        for (file, text) in self.loading_scripts.take().unwrap_or_default() {
            self.open_script(&file, text);
        }
    }

    /// Delete the session's drafts that neither the saved tabs nor an
    /// open tab name: those of tabs closed in a session that did not
    /// shut down cleanly.
    fn retain_drafts(&self, key: &SessionKey, saved: impl Iterator<Item = DraftId>) {
        // A copy that Reset moved aside may name drafts the saved tabs
        // do not, and it leads back to them only while they are kept.
        if self.storage.workspaces().has_moved_aside_copy(key) {
            return;
        }
        let scope = WorkspaceFileName::for_key(key).draft_scope();
        let mut keep: HashSet<DraftId> = saved.collect();
        keep.extend(self.workspace_tabs.borrow().values().filter_map(|tab| match tab {
            WorkspaceTab::Editor(slot) => Some(slot.draft),
            _ => None,
        }));
        self.drafts.retain(&scope, keep);
    }

    fn reopen_tab(&mut self, tab: TabRecord, drafts: &mut HashMap<DraftId, String>) -> Option<adw::TabPage> {
        let spec = match tab {
            TabRecord::Table {
                schema,
                table,
                offset,
                page_size,
                sort,
                filter,
            } => TabSpec::Table {
                table: TableRef::new(schema, table),
                page: TablePage {
                    offset,
                    page_size,
                    sort: InitialSort::Kept(sort.map(|sort| (sort.column, sort.ascending))),
                },
                filter: filter.map_or(TableFilter::Remembered, TableFilter::Kept),
            },
            TabRecord::Structure { schema, table } => TabSpec::Structure {
                target: StructureTarget::Existing(TableRef::new(schema, table)),
            },
            TabRecord::Diagram { schema, places } => TabSpec::Diagram { schema, places },
            // Its text is on disk already, or there is none to keep, so
            // nothing is written until the user types.
            TabRecord::Editor {
                draft,
                file,
                database,
                name,
                ordinal,
                untitled,
            } => TabSpec::Editor {
                initial_query: Some(drafts.remove(&draft).unwrap_or_default()),
                draft: Some(draft),
                file,
                database,
                name,
                ordinal: ordinal.and_then(|ordinal| usize::try_from(ordinal).ok()),
                untitled,
            },
            TabRecord::Key { key } => TabSpec::Key { key },
        };
        // Selecting each tab as it opens would show, and so load, every
        // one of them; `reopen` selects the one that was active.
        self.factory.restore(spec)
    }

    /// Move the unreadable saved tabs aside, so the open ones can be
    /// saved in their place.
    pub(super) fn on_reset_workspace_layout(&self) {
        let resetting = self.storage.workspaces().reset(&self.key);
        let input = self.input.clone();
        glib::spawn_future_local(async move {
            let outcome = resetting.await;
            input.deliver(WorkspaceInput::WorkspaceLayoutReset(outcome));
        });
    }

    pub(super) fn on_workspace_layout_reset(&self, outcome: Result<Option<std::path::PathBuf>, WorkspaceSaveError>) {
        match outcome {
            Ok(moved) => {
                if let Some(moved) = moved {
                    tracing::info!(moved = %moved.display(), "moved the unreadable saved tabs aside");
                }
                self.layout_banner.set_revealed(false);
                self.persist_workspace_state();
            }
            // The banner stays, so Reset can be tried again.
            Err(error) => {
                tracing::warn!(%error, "could not move the saved tabs aside");
                self.show_error_alert(
                    &crate::i18n::gettext("Could Not Reset Saved Tabs"),
                    &crate::i18n::gettext(
                        "The unreadable file could not be moved aside, so the open tabs are still not saved.",
                    ),
                );
            }
        }
    }

    /// Build the tab `spec` names and select it.
    pub(super) fn open_tab(&mut self, spec: TabSpec) -> Option<adw::TabPage> {
        let page = self.factory.create(spec)?;
        self.tab_view.set_selected_page(&page);
        Some(page)
    }

    pub(super) fn open_editor_tab(&mut self, initial_query: Option<String>) {
        self.open_editor(TabSpec::new_editor(initial_query));
    }

    pub(super) fn open_sql_in_editor(&mut self, sql: String, database: Option<String>) {
        let own = self
            .context
            .active
            .get()
            .and_then(|session| session.database().map(str::to_owned));
        self.open_editor(TabSpec::Editor {
            initial_query: Some(sql),
            draft: None,
            file: None,
            database: database.filter(|database| own.as_deref() != Some(database.as_str())),
            name: None,
            ordinal: None,
            untitled: false,
        });
    }

    pub(super) fn open_script(&mut self, file: &gio::File, text: String) {
        if let Some(waiting) = self.loading_scripts.as_mut() {
            waiting.push((file.clone(), text));
            return;
        }
        if let Some(id) = self.editor_tab_for(file) {
            self.focus_tab(id);
            return;
        }
        // Released after the saved tabs came back, by which time another window may hold the file.
        let elsewhere = self
            .window
            .upgrade()
            .and_then(|window| window.application())
            .is_some_and(|app| crate::ui::SessionWindow::focus_tab_bound_to(&app, file));
        if elsewhere {
            return;
        }
        self.open_editor(TabSpec::Editor {
            initial_query: Some(text),
            draft: None,
            file: Some(EditorFileRecord {
                uri: file.uri().to_string(),
                modified: false,
            }),
            database: None,
            name: None,
            ordinal: None,
            untitled: false,
        });
    }

    // By location only: the GTK thread reads no file system, so a tab bound through another path is not found.
    pub(super) fn editor_tab_for(&self, file: &gio::File) -> Option<Uuid> {
        self.workspace_tabs.borrow().iter().find_map(|(id, tab)| match tab {
            WorkspaceTab::Editor(slot) if slot.editor.file().is_some_and(|bound| bound.equal(file)) => Some(*id),
            _ => None,
        })
    }

    // AdwTabView moves the focus to the page it selects only from the page
    // that held it, so an editor opened from the sidebar, a header button
    // or a key pressed there would leave the typing where it was.
    fn open_editor(&mut self, spec: TabSpec) {
        if self.open_tab(spec).is_none() {
            return;
        }
        if let Some(id) = self.selected_workspace_tab_id()
            && let Some(WorkspaceTab::Editor(slot)) = self.workspace_tabs.borrow().get(&id)
        {
            slot.editor.focus_text();
        }
    }

    /// The directory this session's editor drafts live in.
    fn draft_scope(&self) -> DraftScope {
        WorkspaceFileName::for_key(&self.key).draft_scope()
    }

    /// Tear down a tab without prompting. Internal helper called once
    /// the close-with-pending dialog (if any) has resolved.
    pub(super) fn finish_close_workspace_tab(&mut self, id: Uuid, tab_view: &adw::TabView) {
        self.tear_down_tab(id, tab_view, true);
    }

    /// Tear down a tab whose table, schema or database is gone, so Reopen
    /// Closed Tab never offers it.
    pub(super) fn forget_workspace_tab(&mut self, id: Uuid, tab_view: &adw::TabView) {
        self.tear_down_tab(id, tab_view, false);
    }

    fn tear_down_tab(&mut self, id: Uuid, tab_view: &adw::TabView, remember: bool) {
        let removed = self.workspace_tabs.borrow_mut().remove(&id);
        let Some(removed) = removed else {
            return;
        };
        // Before the teardown, while the tab still has its page, sort
        // and query.
        if remember
            && let Some(descriptor) = describe_closed_tab(&removed)
            && let (Some(shell), Some(this)) = (self.shell.upgrade(), self.this.upgrade())
        {
            shell.remember_closed_tab(&this, descriptor);
        }
        match &removed {
            WorkspaceTab::Editor(slot) => {
                slot.editor.shutdown();
                self.change_trackers.unregister(id);
                // The record no longer names this draft, so the file has
                // nothing left pointing at it.
                self.drafts.discard(&self.draft_scope(), slot.draft);
            }
            WorkspaceTab::Structure(slot) => {
                slot.structure.shutdown();
                self.structure_trackers.unregister(slot.id);
            }
            WorkspaceTab::Table(slot) => {
                slot.browse.shutdown();
                self.change_trackers.unregister(slot.id);
                if let Some(structure) = &slot.structure {
                    structure.shutdown();
                    self.structure_trackers.unregister(slot.id);
                }
            }
            WorkspaceTab::Diagram(slot) => slot.diagram.shutdown(),
            WorkspaceTab::Key(slot) => slot.tab.shutdown(),
            WorkspaceTab::Processes(slot) => slot.tab.shutdown(),
            WorkspaceTab::Terminal(slot) => {
                slot.closed.store(true, std::sync::atomic::Ordering::Release);
                slot.tab.shutdown();
            }
        }
        let page = removed.page().clone();
        if let Some(shell) = self.shell.upgrade() {
            shell.cancel_rename_of(&page);
        }
        self.index.remove(&page);
        self.move_focus_off(&page);
        // Only a page the view is closing can be finished; one closed from here, as a dropped table's
        // is, starts its close, which no session's handler holds back once the index lets go of it. A
        // page out on another window's bar is not this view's to close.
        if super::page_position(tab_view, &page).is_some() {
            tab_view.close_page(&page);
            if super::page_position(tab_view, &page).is_some() {
                tab_view.close_page_finish(&page, true);
            }
        }
        drop(removed);
        self.persist_workspace_state();
        self.refresh_title();
        self.refresh_unsaved();
        self.refresh_transaction_banner();
        self.report_tabs_changed();
    }

    /// The view's close-page handler takes it from there, as for the
    /// tab's close button. A tab already gone has nothing to close.
    pub(super) fn close_workspace_tab(&mut self, id: Uuid) {
        let page = self.workspace_tabs.borrow().get(&id).map(|tab| tab.page().clone());
        if let Some(page) = page {
            self.tab_view.close_page(&page);
        }
    }

    /// With no tab open, Ctrl+W closes the window, as in GNOME Text
    /// Editor.
    pub(super) fn close_active_workspace_tab(&mut self) {
        match self.tab_view.selected_page() {
            Some(page) => {
                self.tab_view.close_page(&page);
            }
            // The window's close asks this workspace what it would
            // lose, which it cannot answer in the middle of handling
            // this, so the close waits for the main loop.
            None => {
                if let Some(window) = self.window() {
                    glib::idle_add_local_once(move || window.close());
                }
            }
        }
    }

    /// A sidebar click never replaces the active tab: AdwTabView's
    /// close animation overlapped the append and flashed both tabs.
    pub(super) fn dispatch_select_table(&mut self, schema: Option<String>, name: String, open_mode: OpenMode) {
        if self.keys.is_some() {
            self.open_key(name, open_mode);
            return;
        }
        if matches!(open_mode, OpenMode::SwitchOrAppend) {
            // Multiple tabs may be open for the same (schema, table)
            // pair (Ctrl+click duplicates). Prefer the currently-
            // selected tab when it matches, then any other match.
            let existing = {
                let tabs = self.workspace_tabs.borrow();
                let selected_page = self.tab_view.selected_page();
                let matches_slot = |t: &WorkspaceTab| match t {
                    WorkspaceTab::Table(s) if s.schema.as_deref() == schema.as_deref() && s.table == name => {
                        Some(s.page.clone())
                    }
                    _ => None,
                };
                let selected_match = selected_page.and_then(|sp| {
                    let id = self.index.id_of(&sp)?;
                    matches_slot(tabs.get(&id)?)
                });
                selected_match.or_else(|| tabs.values().find_map(matches_slot))
            };
            if let Some(page) = existing {
                self.tab_view.set_selected_page(&page);
                return;
            }
        }
        // Default open path appends a Data-view Browse tab. Structure
        // for the same table opens as its own separate tab via the
        // sidebar right-click "Edit Structure" action.
        let page_size = u64::from(self.settings.default_page_size());
        self.open_tab(TabSpec::Table {
            table: TableRef::new(schema, name),
            page: TablePage::first(page_size),
            filter: TableFilter::Remembered,
        });
    }

    /// A key opens in its tab, the one in front first; a new tab only
    /// when asked for one.
    fn open_key(&mut self, key: String, open_mode: OpenMode) {
        if matches!(open_mode, OpenMode::SwitchOrAppend) {
            let existing = {
                let tabs = self.workspace_tabs.borrow();
                let shows_key = |tab: &WorkspaceTab| match tab {
                    WorkspaceTab::Key(slot) if slot.tab.key() == key => Some(slot.page.clone()),
                    _ => None,
                };
                let selected = self
                    .selected_workspace_tab_id()
                    .and_then(|id| shows_key(tabs.get(&id)?));
                selected.or_else(|| tabs.values().find_map(shows_key))
            };
            if let Some(page) = existing {
                self.tab_view.set_selected_page(&page);
                return;
            }
        }
        self.open_tab(TabSpec::Key { key });
    }

    pub(super) fn refresh_header_actions(&self) {
        let Some(workspace) = self.this.upgrade() else {
            return;
        };
        let can_refresh = self
            .selected_workspace_tab_id()
            .is_some_and(|id| self.workspace_tabs.borrow().get(&id).and_then(refresh_target).is_some());
        use gtk4::subclass::prelude::*;
        if workspace.imp().can_refresh.replace(can_refresh) != can_refresh {
            workspace.notify_can_refresh();
        }
    }

    pub(super) fn on_refresh_page(&self, tab: Option<Uuid>) {
        let Some(id) = tab.or_else(|| self.selected_workspace_tab_id()) else {
            return;
        };
        // Release the tab map before an action emits a workspace signal.
        let target = self.workspace_tabs.borrow().get(&id).and_then(refresh_target);
        match target {
            Some(RefreshTarget::Table(tab)) => tab.send(PagingInput::RequestRefresh),
            Some(RefreshTarget::Diagram(tab)) => tab.refresh(),
            Some(RefreshTarget::Key(tab)) => tab.refresh(),
            Some(RefreshTarget::Processes(tab)) => tab.refresh(),
            None => {}
        }
    }

    pub(super) fn on_refresh_tab(&self, id: Uuid) {
        let (showing_structure, structure) =
            self.workspace_tabs
                .borrow()
                .get(&id)
                .map_or((false, None), |tab| match tab {
                    WorkspaceTab::Table(slot) if slot.browse.shows_structure() => (true, slot.structure.clone()),
                    WorkspaceTab::Structure(slot) => (true, Some(slot.structure.clone())),
                    _ => (false, None),
                });
        if showing_structure {
            if let Some(structure) = structure {
                structure.request_refresh();
            }
            return;
        }
        let browse = self
            .workspace_tabs
            .borrow()
            .get(&id)
            .and_then(|tab| tab.browse_tab())
            .cloned();
        let Some(browse) = browse else {
            return;
        };
        browse.commit_cell_edit();
        let state = self
            .change_trackers
            .get(id)
            .map_or(PendingState::Clean, |tracker| tracker.pending_state());
        if state == PendingState::Saving || self.workspace_handle.ledger().in_flight_in(CloseScope::Tab(id)) > 0 {
            return;
        }
        if state == PendingState::Clean {
            browse.send(PagingInput::Refresh);
            return;
        }
        let unknown = matches!(state, PendingState::OutcomeUnknown(_));
        let body = if unknown {
            crate::i18n::gettext(
                "The last save may have changed the database. Reload to read its current rows and discard these changes.",
            )
        } else {
            crate::i18n::gettext(
                "Refreshing reads the table from the database again. Changes you do not save are lost, and Undo cannot bring them back.",
            )
        };
        let workspace_tabs = self.workspace_tabs.clone();
        let trackers = self.change_trackers.clone();
        let handle = self.workspace_handle.clone();
        let input = self.input.clone();
        confirm_refresh(self.window().as_ref(), &body, unknown, move |choice| {
            let state = trackers
                .get(id)
                .map_or(PendingState::Clean, |tracker| tracker.pending_state());
            if state == PendingState::Saving || handle.ledger().in_flight_in(CloseScope::Tab(id)) > 0 {
                return;
            }
            if !unknown && matches!(state, PendingState::OutcomeUnknown(_)) {
                input.deliver(WorkspaceInput::RefreshTab(id));
                return;
            }
            let browse = workspace_tabs
                .borrow()
                .get(&id)
                .and_then(|tab| tab.browse_tab())
                .cloned();
            let Some(browse) = browse else {
                return;
            };
            match choice {
                RefreshChoice::Discard => browse.send(SaveInput::DiscardAndRefresh),
                // A save that settled while the prompt was open left nothing to write.
                RefreshChoice::Save if state == PendingState::Clean => browse.send(PagingInput::Refresh),
                RefreshChoice::Save => browse.send(SaveInput::SaveAndRefresh),
            }
        });
    }

    /// Write the tab list a moment after the last change.
    pub(super) fn persist_workspace_state(&self) {
        self.workspace.request();
    }
}

impl WorkspaceModel {
    /// Single handler for `WorkspaceTabsChanged`. Persists tab state,
    /// titles the session after its tab in front, and has the tree select
    /// the row that tab shows.
    pub(super) fn on_workspace_tabs_changed(&self) {
        self.persist_workspace_state();
        self.refresh_title();
        self.refresh_transaction_banner();
        self.select_in_tree();
        self.report_tabs_changed();
    }

    pub(super) fn select_in_tree(&self) {
        if !self.is_front() {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let Some(tree) = shell.tree() else {
            return;
        };
        match self.selected_workspace_tab_id() {
            Some(id) => {
                let (shown, catalog) = {
                    let tabs = self.workspace_tabs.borrow();
                    let tab = tabs.get(&id);
                    (
                        tab.and_then(WorkspaceTab::sidebar_object),
                        tab.and_then(|tab| match tab {
                            WorkspaceTab::Editor(slot) => slot.editor.catalog_session(),
                            _ => None,
                        }),
                    )
                };
                let row = catalog
                    .and_then(|catalog| self.sidebar_catalog_session(&shell, &catalog))
                    .unwrap_or_else(|| self.key.clone());
                tree.select(Some(&row), shown.as_ref());
            }
            None => tree.select(None, None),
        }
    }

    fn sidebar_catalog_session(&self, shell: &super::WorkspaceShell, catalog: &Arc<Session>) -> Option<SessionKey> {
        // Completion and the sidebar follow the same accepted session, including
        // a server-default database whose connection request had no name.
        shell.sessions().into_iter().find_map(|workspace| {
            let matches = workspace
                .read(|model| {
                    model
                        .context
                        .active
                        .get()
                        .is_some_and(|session| Arc::ptr_eq(&session, catalog))
                })
                .unwrap_or(false);
            matches.then(|| workspace.key()).flatten()
        })
    }

    pub(super) fn selected_workspace_tab_id(&self) -> Option<Uuid> {
        self.index.id_of(&self.tab_view.selected_page()?)
    }

    /// Stop every tab and let go of the tab view. The pending edits
    /// name rows of the connection going away, so they cannot be saved
    /// after it.
    pub(super) fn close_tabs(&mut self) {
        for (id, tab) in self.workspace_tabs.borrow().iter() {
            match tab {
                WorkspaceTab::Editor(slot) => {
                    slot.editor.shutdown();
                    self.change_trackers.unregister(*id);
                }
                WorkspaceTab::Structure(slot) => {
                    slot.structure.shutdown();
                    self.structure_trackers.unregister(slot.id);
                }
                WorkspaceTab::Table(slot) => {
                    slot.browse.shutdown();
                    self.change_trackers.unregister(slot.id);
                    if let Some(structure) = &slot.structure {
                        structure.shutdown();
                        self.structure_trackers.unregister(slot.id);
                    }
                }
                WorkspaceTab::Diagram(slot) => slot.diagram.shutdown(),
                WorkspaceTab::Key(slot) => slot.tab.shutdown(),
                WorkspaceTab::Processes(slot) => slot.tab.shutdown(),
                WorkspaceTab::Terminal(slot) => {
                    slot.closed.store(true, std::sync::atomic::Ordering::Release);
                    slot.tab.shutdown();
                }
            }
        }
        self.index.clear();
        self.workspace_tabs.borrow_mut().clear();
    }

    pub(super) fn editor_tab(&self, tab_id: Uuid) -> Option<SqlEditor> {
        match self.workspace_tabs.borrow().get(&tab_id) {
            Some(WorkspaceTab::Editor(slot)) => Some(slot.editor.clone()),
            _ => None,
        }
    }

    /// Forward a per-tab Browse input to the `Table` slot's Browse-side
    /// controller.
    pub(super) fn dispatch_to_tab(&self, tab_id: Uuid, msg: impl Into<BrowseTabInput>) {
        let browse = self
            .workspace_tabs
            .borrow()
            .get(&tab_id)
            .and_then(|t| t.browse_tab())
            .cloned();
        if let Some(browse) = browse {
            browse.send(msg);
        }
    }

    /// Name the tab after the start of its script, and write the script
    /// a moment later. Only the first `PREVIEW_CHARS` are read here, so a
    /// long script costs nothing to type in.
    pub(super) fn on_editor_tab_content_changed(&self, id: Uuid) {
        let untitled_changed = {
            let mut tabs = self.workspace_tabs.borrow_mut();
            let Some(WorkspaceTab::Editor(slot)) = tabs.get_mut(&id) else {
                return;
            };
            let was_untitled = slot.is_untitled();
            let buffer = slot.editor.buffer();
            if slot.editor.file().is_none() {
                slot.label = EditorPreview::read(&buffer).label(slot.ordinal);
            }
            self.drafts.schedule(&self.draft_scope(), slot.draft, &buffer);
            slot.is_untitled() != was_untitled
        };
        self.retitle_tab(id);
        // Typing writes only the draft, and a stale mark would restore typed text as `Query N`.
        if untitled_changed {
            self.persist_workspace_state();
        }
    }

    /// A tab saved to a file is named after it, shows whether its text
    /// is saved, and is restored with it.
    pub(super) fn on_editor_tab_file_changed(&self, id: Uuid) {
        let bound = {
            let mut tabs = self.workspace_tabs.borrow_mut();
            let Some(WorkspaceTab::Editor(slot)) = tabs.get_mut(&id) else {
                return;
            };
            slot.editor.file().map(|file| {
                slot.label = EditorLabel::file(&file);
                slot.name = None;
                slot.page.clone()
            })
        };
        if let (Some(page), Some(shell)) = (bound, self.shell.upgrade()) {
            shell.cancel_rename_of(&page);
            shell.refresh_rename_action();
        }
        self.retitle_tab(id);
        self.refresh_unsaved();
        self.persist_workspace_state();
    }

    pub(super) fn on_rename_tab(&self, id: Uuid, text: &str) {
        let name = crate::workspace::normalized_tab_name(text);
        {
            let mut tabs = self.workspace_tabs.borrow_mut();
            let Some(WorkspaceTab::Editor(slot)) = tabs.get_mut(&id) else {
                return;
            };
            // The file may have come while the field was open, and its name wins.
            if slot.editor.file().is_some() || slot.name == name {
                return;
            }
            slot.name = name;
        }
        self.retitle_tab(id);
        self.persist_workspace_state();
    }

    // From the slot, not the page: the page's title carries the connection a shared bar adds.
    pub(super) fn rename_seed(&self, id: Uuid) -> Option<RenameSeed> {
        let tabs = self.workspace_tabs.borrow();
        let Some(WorkspaceTab::Editor(slot)) = tabs.get(&id) else {
            return None;
        };
        if slot.editor.file().is_some() {
            return None;
        }
        let automatic = super::tab_title::resolve_tab_title(
            &super::tab_identity::TabIdentity::Editor(slot.label.clone()),
            self.naming.get(),
        )
        .label;
        Some(RenameSeed {
            shown: slot.name.clone().unwrap_or_else(|| automatic.clone()),
            automatic,
        })
    }

    pub(super) fn on_editor_tab_database_changed(&self, id: Uuid) {
        self.retitle_tab(id);
        self.persist_workspace_state();
        self.follow_editor_database(id);
        self.select_in_tree();
    }

    /// Ask the window for the session of the database tab `tab_id` moved
    /// to, whose catalog its completion reads (0030).
    fn follow_editor_database(&self, tab_id: Uuid) {
        let database = match self.workspace_tabs.borrow().get(&tab_id) {
            Some(WorkspaceTab::Editor(slot)) => slot.editor.tab_database(),
            _ => return,
        };
        if let Some(shell) = self.shell.upgrade() {
            shell.tell_window(crate::ui::SessionWindowInput::MovedTab(crate::ui::MovedTab::Follow {
                key: self.key.clone(),
                tab_id,
                database,
            }));
        }
    }

    pub(super) fn follow_catalog(&self, tab_id: Uuid, database: Option<String>, session: Option<Arc<Session>>) {
        if let Some(WorkspaceTab::Editor(slot)) = self.workspace_tabs.borrow().get(&tab_id) {
            slot.editor.follow_catalog_for(database.as_deref(), session);
        }
        self.select_in_tree();
    }

    pub(super) fn on_database_opened(&self, session: &Arc<Session>) {
        for tab in self.workspace_tabs.borrow().values() {
            if let WorkspaceTab::Editor(slot) = tab {
                slot.editor.follow_catalog(Some(session.clone()));
            }
        }
        self.select_in_tree();
    }

    pub(super) fn on_editor_tab_run_state_changed(&self, id: Uuid, running: bool) {
        if let Some(WorkspaceTab::Editor(slot)) = self.workspace_tabs.borrow().get(&id) {
            slot.page.set_loading(running);
        }
    }

    pub(super) fn on_replace_active_tab_query(&mut self, text: String) {
        if let Some(id) = self.selected_workspace_tab_id()
            && let Some(WorkspaceTab::Editor(slot)) = self.workspace_tabs.borrow().get(&id)
        {
            slot.editor.replace_query(&text);
            return;
        }
        self.open_editor_tab(Some(text));
    }

    /// The SQL in the editor tab the user is looking at, or `None`
    /// when the active tab is not an editor.
    pub(super) fn active_editor_query(&self) -> Option<String> {
        let id = self.selected_workspace_tab_id()?;
        match self.workspace_tabs.borrow().get(&id) {
            Some(WorkspaceTab::Editor(slot)) => Some(whole_text(&slot.editor.buffer())),
            _ => None,
        }
    }

    pub(super) fn on_active_tab_command(&self, command: ActiveTabCommand) {
        match command {
            ActiveTabCommand::SaveQuery => self.on_save_active_query(),
            ActiveTabCommand::ExportResults => self.export_active_results(),
        }
    }

    fn export_active_results(&self) {
        let offered = self
            .selected_workspace_tab_id()
            .is_some_and(|id| self.offer_shown_rows(id));
        if !offered {
            self.show_toast(&crate::i18n::gettext("Nothing to export"));
        }
    }

    fn offer_shown_rows(&self, id: Uuid) -> bool {
        match self.workspace_tabs.borrow().get(&id) {
            // A table tab says itself when it has nothing to export.
            Some(WorkspaceTab::Table(slot)) => {
                if slot.browse.shows_structure() {
                    return false;
                }
                slot.browse.send(GridInput::Export);
                true
            }
            Some(WorkspaceTab::Editor(slot)) => slot.editor.export_shown_result(),
            Some(WorkspaceTab::Key(slot)) => slot.tab.export_shown(),
            Some(
                WorkspaceTab::Structure(_)
                | WorkspaceTab::Diagram(_)
                | WorkspaceTab::Processes(_)
                | WorkspaceTab::Terminal(_),
            )
            | None => false,
        }
    }
}

#[derive(Debug)]
pub(crate) enum ActiveTabCommand {
    SaveQuery,
    ExportResults,
}

/// The tab view's own signals, as the workspace's inputs. The view is
/// the shell's, which every session of the window shares, so a session
/// closes only its own pages and leaves the others to theirs.
pub(super) fn connect_tab_view(tab_view: &adw::TabView, index: &Rc<TabIndex>, input: &WorkspaceSender) -> TabViewWatch {
    let leaving: Rc<RefCell<Vec<adw::TabPage>>> = Rc::default();
    // A tab with unsaved work asks first, so the workspace finishes the
    // close. A page of a session going away asked with the session.
    let close_input = input.clone();
    let close_index = index.clone();
    let close_leaving = leaving.clone();
    let close = tab_view.connect_close_page(move |view, page| {
        if close_leaving.borrow().contains(page) {
            view.close_page_finish(page, true);
            return glib::Propagation::Stop;
        }
        match close_index.id_of(page) {
            Some(id) => {
                close_input.deliver(WorkspaceInput::WorkspaceTabClosed(id));
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });

    // Every session hears the shared view, and only one whose tab came
    // or left the front, or whose tabs moved, has anything to do.
    let selected_input = input.clone();
    let selected_index = index.clone();
    let selected = tab_view.connect_selected_page_notify(move |view| {
        if selected_index.note_selected(view.selected_page().as_ref()) {
            selected_input.deliver(WorkspaceInput::WorkspaceTabsChanged);
        }
    });
    // AdwTabView never notifies `pages`, so a drag reorder is heard here.
    // A tab dropped on the desktop, or sent back from another window,
    // comes back attached, at another place.
    let reordered = tab_view.connect_page_reordered(persist_moved(input, index));
    let attached = tab_view.connect_page_attached(persist_moved(input, index));
    TabViewWatch {
        view: tab_view.downgrade(),
        handlers: vec![close, selected, reordered, attached],
        leaving,
    }
}

/// Save the tab order once one of the session's pages moved.
fn persist_moved(
    input: &WorkspaceSender,
    index: &Rc<TabIndex>,
) -> impl Fn(&adw::TabView, &adw::TabPage, i32) + 'static {
    let (input, index) = (input.clone(), index.clone());
    move |_, page, _| {
        if index.id_of(page).is_some() {
            input.deliver(WorkspaceInput::WorkspaceTabsChanged);
        }
    }
}

/// What a session hooked on the shared tab view, which outlives it.
pub(super) struct TabViewWatch {
    view: glib::WeakRef<adw::TabView>,
    handlers: Vec<glib::SignalHandlerId>,
    leaving: Rc<RefCell<Vec<adw::TabPage>>>,
}

impl TabViewWatch {
    /// Stop hearing the view, closing `pages` first when the window
    /// keeps its other sessions. The session's prompts asked about them
    /// already, so they close without asking again and without going on
    /// the closed-tab list, which would discard the drafts its reopen
    /// restores.
    pub(super) fn release(self, pages: Vec<adw::TabPage>) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let mut handlers = self.handlers.into_iter();
        let close = handlers.next();
        // Its own selection handlers would persist a session going away.
        for handler in handlers {
            view.disconnect(handler);
        }
        // A page out on another window's bar closes there once it is
        // sent back and finds no session, and this view cannot close it.
        let pages: Vec<adw::TabPage> = pages
            .into_iter()
            .filter(|page| super::page_position(&view, page).is_some())
            .collect();
        self.leaving.replace(pages.clone());
        for page in &pages {
            view.close_page(page);
        }
        // A page whose own close prompt is still open was closing
        // already, and `close_page` passes it by. The view logs a
        // critical when asked where a page it let go of is.
        let still_open: Vec<adw::TabPage> = (0..view.n_pages())
            .map(|position| view.nth_page(position))
            .filter(|page| pages.contains(page))
            .collect();
        for page in &still_open {
            view.close_page_finish(page, true);
        }
        self.leaving.replace(Vec::new());
        if let Some(close) = close {
            view.disconnect(close);
        }
    }
}

fn describe_closed_tab(slot: &WorkspaceTab) -> Option<ClosedTabDescriptor> {
    match slot {
        WorkspaceTab::Editor(s) => Some(ClosedTabDescriptor::Editor {
            query: whole_text(&s.editor.buffer()),
            file: editor_file_record(&s.editor),
            database: s.editor.tab_database(),
            name: s.name.clone(),
            ordinal: s.ordinal,
            untitled: s.is_untitled(),
        }),
        WorkspaceTab::Table(s) => Some(ClosedTabDescriptor::Table {
            schema: s.schema.clone(),
            table: s.table.clone(),
            offset: s.browse.current_offset(),
            page_size: s.browse.page_size(),
            sort: s.browse.current_sort(),
            filter: s.browse.applied_filter(),
        }),
        WorkspaceTab::Structure(s) => match s.mode {
            // A draft names no table to reopen.
            StructureMode::New => None,
            StructureMode::Edit => Some(ClosedTabDescriptor::Structure {
                schema: s.schema.clone(),
                table: s.table.clone(),
            }),
        },
        WorkspaceTab::Diagram(s) => Some(ClosedTabDescriptor::Diagram {
            schema: s.schema.clone(),
            places: s.diagram.places(),
        }),
        WorkspaceTab::Key(s) => Some(ClosedTabDescriptor::Key {
            key: s.tab.key().to_owned(),
        }),
        WorkspaceTab::Processes(_) | WorkspaceTab::Terminal(_) => None,
    }
}

impl WorkspaceModel {
    /// Open again a tab this session closed, which the shell kept.
    pub(super) fn on_reopen_closed_tab(&mut self, descriptor: ClosedTabDescriptor) {
        match descriptor {
            // Text the user cleared, or an empty file, comes back empty rather than as the sample statement.
            ClosedTabDescriptor::Editor {
                query,
                file,
                database,
                name,
                ordinal,
                untitled,
            } => {
                self.open_editor(TabSpec::Editor {
                    initial_query: Some(query),
                    draft: None,
                    file,
                    database,
                    name,
                    ordinal: Some(ordinal),
                    untitled,
                });
            }
            ClosedTabDescriptor::Table {
                schema,
                table,
                offset,
                page_size,
                sort,
                filter,
            } => {
                self.open_tab(TabSpec::Table {
                    table: TableRef::new(schema, table),
                    page: TablePage {
                        offset,
                        page_size,
                        sort: InitialSort::Kept(sort),
                    },
                    filter: TableFilter::Kept(filter),
                });
            }
            ClosedTabDescriptor::Structure { schema, table } => {
                self.open_tab(TabSpec::Structure {
                    target: StructureTarget::Existing(TableRef::new(schema, table)),
                });
            }
            ClosedTabDescriptor::Diagram { schema, places } => self.show_diagram(schema, places),
            ClosedTabDescriptor::Key { key } => {
                self.open_tab(TabSpec::Key { key });
            }
        }
    }
}

/// The file an editor tab is saved to, as its record keeps it.
pub(super) fn editor_file_record(editor: &crate::ui::editor::SqlEditor) -> Option<EditorFileRecord> {
    editor.file().map(|file| EditorFileRecord {
        uri: file.uri().to_string(),
        modified: editor.has_unsaved_file_changes(),
    })
}

/// The whole script, for the few places that need all of it at once.
pub(super) fn whole_text(buffer: &gtk::TextBuffer) -> String {
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string()
}

#[derive(Debug)]
pub(crate) struct LoadedWorkspace {
    key: SessionKey,
    load: WorkspaceLoad,
    drafts: RestoredDrafts,
}

fn saved_drafts(record: &WorkspaceRecord) -> impl Iterator<Item = DraftId> + '_ {
    record.tabs.iter().filter_map(|tab| match tab {
        TabRecord::Editor { draft, .. } => Some(*draft),
        _ => None,
    })
}

enum RefreshTarget {
    Table(crate::ui::browse_tab::BrowseTab),
    Diagram(crate::ui::diagram::DiagramTab),
    Key(crate::ui::key_tab::KeyTab),
    Processes(crate::ui::processes_tab::ProcessesTab),
}

fn refresh_target(tab: &WorkspaceTab) -> Option<RefreshTarget> {
    match tab {
        WorkspaceTab::Table(slot) => Some(RefreshTarget::Table(slot.browse.clone())),
        WorkspaceTab::Diagram(slot) => Some(RefreshTarget::Diagram(slot.diagram.clone())),
        WorkspaceTab::Key(slot) => Some(RefreshTarget::Key(slot.tab.clone())),
        WorkspaceTab::Processes(slot) => Some(RefreshTarget::Processes(slot.tab.clone())),
        WorkspaceTab::Editor(_) | WorkspaceTab::Structure(_) | WorkspaceTab::Terminal(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use gtk4::subclass::prelude::*;

    use super::super::tests::{served_table, shell_of};
    use super::*;
    use crate::test_support::{descendants, drain_main_context, wait_until};
    use crate::ui::SessionWindowInput;
    use crate::ui::session_window::tests::{TestWindow, WAIT, editors};

    fn overview_new_tab_button(overview: &adw::TabOverview) -> gtk::Button {
        descendants(overview)
            .into_iter()
            .find_map(|widget| {
                let button = widget.downcast::<gtk::Button>().ok()?;
                let content = button.child()?.downcast::<adw::ButtonContent>().ok()?;
                (content.icon_name() == "adw-tab-new-symbolic").then_some(button)
            })
            .expect("the overview's new-tab button")
    }

    #[gtk4::test]
    fn a_closed_tab_from_the_overview_is_freed() {
        let test = TestWindow::connected("OverviewTabFreed");
        let workspace = test.workspace();
        let (view, overview) = (
            shell_of(&workspace).imp().tab_view.get(),
            shell_of(&workspace).imp().tab_overview.get(),
        );

        overview_new_tab_button(&overview).emit_clicked();
        let page = view.selected_page().expect("the new-tab button made a page");
        let known = workspace
            .read(|model| {
                model
                    .index
                    .id_of(&page)
                    .is_some_and(|id| model.workspace_tabs.borrow().contains_key(&id))
            })
            .unwrap_or_default();
        assert!(known, "the workspace does not know the new tab");
        let editor = page.child().downgrade();
        let freed_page = page.downgrade();

        view.close_page(&page);
        drop(page);
        wait_until(WAIT, || freed_page.upgrade().is_none()).expect("the closed page to be freed");

        assert!(editor.upgrade().is_none(), "the closed page's editor is still alive");
    }

    #[gtk4::test]
    fn unreadable_saved_tabs_are_announced_until_reset() {
        let test = TestWindow::picker("UnreadableSavedTabs");
        let dir = test.services.storage.paths().workspaces_dir();
        std::fs::create_dir_all(&dir).expect("the workspaces folder");
        std::fs::write(
            dir.join(crate::workspace::WorkspaceFileName::for_key(&test.key()).file_name()),
            b"{ not json",
        )
        .expect("an unreadable file");

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("workspace");
        let banner = test.workspace().imp().layout_banner.get();
        wait_until(WAIT, || banner.is_revealed()).expect("the banner says the tabs are not saved");
        assert_eq!(banner.action_name().as_deref(), Some("win.reset-workspace-layout"));

        WidgetExt::activate_action(&test.window, "win.reset-workspace-layout", None).expect("Reset");

        wait_until(WAIT, || !banner.is_revealed()).expect("the banner goes once the file is moved aside");
    }

    #[gtk4::test]
    fn a_new_editor_tab_takes_the_focus_from_outside_the_tabs() {
        let test = TestWindow::connected("NewEditorFocus");
        let button = shell_of(&test.workspace()).imp().new_tab_button.get();
        button.grab_focus();
        assert!(button.is_focus(), "the header button holds the focus");

        button.emit_clicked();

        wait_until(WAIT, || editors(&test.window).len() == 1).expect("an editor tab");
        let text = crate::test_support::first_descendant_of_type::<sourceview5::View>(&editors(&test.window)[0])
            .expect("the editor's text");
        wait_until(WAIT, || text.is_focus()).expect("the new editor's text takes the focus");
    }

    #[gtk4::test]
    fn a_reopened_editor_tab_takes_the_focus() {
        let test = TestWindow::connected("ReopenedEditorFocus");
        WidgetExt::activate_action(&test.window, "win.new-editor-tab", None).expect("win.new-editor-tab");
        wait_until(WAIT, || editors(&test.window).len() == 1).expect("an editor tab");
        WidgetExt::activate_action(&test.window, "win.close-current", None).expect("win.close-current");
        wait_until(WAIT, || editors(&test.window).is_empty()).expect("the tab closes");
        let button = shell_of(&test.workspace()).imp().new_tab_button.get();
        button.grab_focus();

        WidgetExt::activate_action(&test.window, "win.reopen-closed-tab", None).expect("win.reopen-closed-tab");

        wait_until(WAIT, || editors(&test.window).len() == 1).expect("the tab comes back");
        let text = crate::test_support::first_descendant_of_type::<sourceview5::View>(&editors(&test.window)[0])
            .expect("the editor's text");
        wait_until(WAIT, || text.is_focus()).expect("the reopened editor's text takes the focus");
    }

    #[gtk4::test]
    fn tab_view_freed_after_teardown() {
        let test = TestWindow::connected("TabViewFreed");
        for _ in 0..2 {
            WidgetExt::activate_action(&test.window, "win.new-editor-tab", None).expect("win.new-editor-tab");
        }
        wait_until(WAIT, || editors(&test.window).len() == 2).expect("two editor tabs");
        let workspace = test.workspace();
        let view = shell_of(&workspace).imp().tab_view.downgrade();
        let overview = shell_of(&workspace).imp().tab_overview.downgrade();
        let pages: Vec<_> = editors(&test.window).iter().map(|editor| editor.downgrade()).collect();
        drop(workspace);

        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        drain_main_context();

        assert!(view.upgrade().is_none(), "the tab view outlived its teardown");
        assert!(overview.upgrade().is_none(), "the overview outlived its teardown");
        assert!(
            pages.iter().all(|editor| editor.upgrade().is_none()),
            "an editor outlived its teardown"
        );
    }

    /// A restored session reads only the tab in front; each other tab
    /// reads its table the first time it is shown, so they do not all
    /// wait on the pool at once.
    #[gtk4::test]
    fn restored_tabs_read_their_tables_when_first_shown() {
        let test = TestWindow::with_script(
            "RestoreReadsWhenShown",
            crate::ui::session_window::tests::Script {
                connection: served_table(),
                ..Default::default()
            },
        );
        let store = test.services.storage.workspaces().clone();
        let table = |name: &str| TabRecord::Table {
            schema: None,
            table: name.to_owned(),
            offset: 0,
            page_size: 100,
            filter: None,
            sort: None,
        };
        store
            .schedule(
                &test.key(),
                WorkspaceRecord {
                    active_tab: Some(1),
                    tabs: vec![table("users"), table("orders"), table("items")],
                },
            )
            .expect("the record to queue");
        crate::test_support::finish_on_main(WAIT, store.flush(&test.key()))
            .expect("the flush to end")
            .expect("the record written");

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("workspace");
        let workspace = test.workspace();
        let view = shell_of(&workspace).imp().tab_view.get();
        wait_until(WAIT, || view.n_pages() == 3).expect("the saved tabs");
        let column_reads = || tablepro_test_support::CallCounters::get(&test.connection().counters().fetch_columns);
        let _ = wait_until(WAIT, || column_reads() > 0);
        // Long enough for a tab not shown to have read its table too.
        let _ = wait_until(std::time::Duration::from_millis(500), || false);
        assert_eq!(column_reads(), 1, "only the tab in front reads its table");

        view.set_selected_page(&view.nth_page(2));

        wait_until(WAIT, || column_reads() == 2).expect("the tab read its table once shown");
    }
}
