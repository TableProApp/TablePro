use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_session::{SessionHealth, SessionKey};
use tablepro_storage::LibraryIcon;
use uuid::Uuid;

use super::super::export::ExportOffer;
use super::workspace_input::WorkspaceInput;
use super::{Workspace, WorkspaceModel, close_if_presented, replace_text, tab_title, table_naming, window_title};
use crate::services::share_subject::ShareSubject;

impl WorkspaceModel {
    /// The window this workspace is in, for dialogs to sit over.
    pub(super) fn window(&self) -> Option<adw::ApplicationWindow> {
        self.window.upgrade()
    }

    /// What a dialog sits over: the window, or the workspace itself
    /// while it is not in one.
    pub(super) fn dialog_parent(&self) -> Option<gtk::Widget> {
        self.window()
            .map(Cast::upcast)
            .or_else(|| self.this.upgrade().map(Cast::upcast))
    }

    /// Whether the shell has this session in front.
    pub(super) fn is_front(&self) -> bool {
        let front = self.front();
        front.is_some_and(|front| Some(front) == self.this.upgrade())
    }

    /// The session the shell has in front, this one or another.
    pub(super) fn front(&self) -> Option<Workspace> {
        self.shell.upgrade().and_then(|shell| shell.front())
    }

    /// Show the session it was built for: the sidebar, the empty tab
    /// area, and the tabs saved for it.
    pub(super) fn open(&mut self) {
        self.reconnect_banner.set_revealed(false);
        tracing::info!(driver = %self.driver_id, "workspace ready");
        self.load_schema_filter();
        self.open_sidebar();
        self.refresh_title();
        self.restore_workspace_tabs(self.key.clone());
        self.refresh_pending_bar();
        self.refresh_unsaved();
    }

    /// Name the session after the tab it was left on and the connection,
    /// for the header bars and the window's title while it is in front.
    pub(super) fn refresh_title(&self) {
        let Some(workspace) = self.this.upgrade() else {
            return;
        };
        let imp = workspace.imp();
        let name = self.label.name();
        let active = self.index.last_selected().and_then(|id| self.tab_title(id));
        let safe_mode = self
            .context
            .active
            .get()
            .map_or_else(Default::default, |session| session.safe_mode());
        let title = window_title::resolve_window_title(active.as_ref(), &name, &self.driver_name, safe_mode);
        if replace_text(&imp.title, &title.heading) {
            workspace.notify_title();
        }
        if replace_text(&imp.subtitle, &title.subtitle) {
            workspace.notify_subtitle();
        }
        if replace_text(&imp.window_title, &title.window) {
            workspace.notify_window_title();
        }
        if replace_text(&imp.connection_name, &name) {
            workspace.notify_connection_name();
            self.refresh_pending_bar();
        }
        let icon = match &self.key {
            SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } => self
                .saved_connections
                .get(*id)
                .and_then(|saved| saved.icon.as_ref().and_then(LibraryIcon::named)),
            SessionKey::File(_) => None,
        }
        .map(|icon| crate::ui::icons::connection_icon(icon).to_owned());
        if *imp.icon_name.borrow() != icon {
            imp.icon_name.replace(icon);
            workspace.notify_icon_name();
        }
    }

    /// The title tab `id` shows.
    pub(super) fn tab_title(&self, id: Uuid) -> Option<tab_title::TabTitle> {
        let identity = self.workspace_tabs.borrow().get(&id)?.identity();
        Some(tab_title::resolve_tab_title(&identity, self.naming.get()))
    }

    /// Title tab `id` again, after what it shows changed.
    pub(super) fn retitle_tab(&self, id: Uuid) {
        let Some(title) = self.tab_title(id) else {
            return;
        };
        if let Some(tab) = self.workspace_tabs.borrow().get(&id) {
            tab_title::apply_tab_title(tab.page(), &title, &self.label, tab.moved_to().as_deref());
        }
        if self.index.last_selected() == Some(id) {
            self.refresh_title();
        }
        self.refresh_transaction_banner();
    }

    /// Title every tab again when the schemas change whether table tabs
    /// name their schema.
    pub(super) fn on_table_naming(&self, naming: table_naming::TableNaming) {
        if self.naming.replace(naming) == naming {
            return;
        }
        self.retitle_tabs();
    }

    /// Title every tab again when another session's tab comes into the
    /// bar beside this one's, or the last one leaves.
    fn on_shares_bar(&self) {
        let (Some(shell), Some(this)) = (self.shell.upgrade(), self.this.upgrade()) else {
            return;
        };
        if self.label.set_shares_bar(shell.others_have_tabs(&this)) {
            self.retitle_tabs();
        }
    }

    /// A rename, an icon or a policy changed, perhaps this connection's.
    fn on_saved_connections_changed(&self) {
        self.retitle_tabs();
        self.refresh_assistant();
    }

    fn retitle_tabs(&self) {
        let ids: Vec<Uuid> = self.workspace_tabs.borrow().keys().copied().collect();
        for id in ids {
            self.retitle_tab(id);
        }
        self.refresh_title();
    }

    pub(super) fn shutdown(mut self, close_pages: bool) {
        self.assistant.shutdown();
        if let Some(keys) = self.keys.as_mut() {
            keys.stop_listing();
        }
        self.sidebar.shutdown();
        self.close_quick_open();
        // Their entries name this session's tables and queries.
        if let Some(dialog) = self.history_dialog.take() {
            close_if_presented(dialog.upcast_ref());
        }
        if let Some(dialog) = self.saved_queries_dialog.take() {
            close_if_presented(dialog.upcast_ref());
        }
        if let Some(dialog) = self.import_dialog.take() {
            close_if_presented(dialog.upcast_ref());
        }
        let pages = if close_pages { self.index.pages() } else { Vec::new() };
        self.close_tabs();
        if let Some(watch) = self.tab_view_watch.take() {
            watch.release(pages);
        }
        // The close asked about them already; one started since has no
        // window left to finish in.
        self.exports.shut_down();
        self.imports.shut_down();
        self.context.active.take();
    }

    pub(super) fn on_editor_transaction_changed(&self) {
        self.refresh_unsaved();
        self.refresh_transaction_banner();
    }

    pub(super) fn on_editor_tab_run_finished(&mut self, id: Uuid, outcome: crate::workspace::WorkOutcome) {
        self.report_work(id, crate::workspace::WorkKind::Query, outcome);
        self.on_editor_run_finished(id);
    }

    fn on_export_ended(&self, tab: Uuid, outcome: crate::workspace::WorkOutcome) {
        self.report_work(tab, crate::workspace::WorkKind::Export, outcome);
    }

    fn on_drafts_not_saved(&self) {
        self.show_toast(&crate::i18n::gettext(
            "Editor text could not be saved to disk, so it may not come back after TablePro restarts.",
        ));
    }

    fn on_export_results(&self, tab: Uuid, offer: ExportOffer) {
        if let Some(window) = self.window() {
            let dialect = self.context.active.get().and_then(|session| session.current_dialect());
            super::super::export::dialog::present(super::super::export::dialog::ExportDialogInit {
                parent: &window,
                exports: &self.exports,
                offer,
                dialect,
                settings: &self.settings,
                tab,
            });
        }
    }

    fn on_share(&self, tab: Option<Uuid>, mut subject: ShareSubject) {
        let Some(window) = self.window() else {
            return;
        };
        // The tab's own title, without the connection a shared tab bar adds to it.
        if subject.title.trim().is_empty()
            && let Some(title) = tab.and_then(|tab| self.tab_title(tab))
        {
            subject.title = title.label;
        }
        if subject.dialect.is_none() {
            subject.dialect = Some(self.driver_id.clone());
        }
        super::super::share_dialog::ShareDialog::new(super::super::share_dialog::ShareDialogInit {
            subject,
            account: self.account.clone(),
            tasks: self.tasks.clone(),
            telemetry: self.telemetry.clone(),
        })
        .present(Some(&window));
    }

    fn on_health_changed(&self, health: &SessionHealth) {
        #[cfg(feature = "terminal")]
        self.terminals_follow_health(health);
        self.refresh_health_banner(health);
    }

    pub(super) fn update(&mut self, msg: WorkspaceInput) {
        match msg {
            WorkspaceInput::HealthChanged(health) => self.on_health_changed(&health),
            #[cfg(feature = "terminal")]
            WorkspaceInput::Terminal(input) => self.on_terminal_input(input),
            WorkspaceInput::ReviewHostKey => self.on_review_host_key(),
            WorkspaceInput::HostKeyReviewed { failure, outcome } => self.on_host_key_reviewed(failure, outcome),
            WorkspaceInput::OldHostKeyForgotten { failure, forgotten } => {
                self.on_old_host_key_forgotten(failure, forgotten);
            }
            WorkspaceInput::CatalogChanged(snapshot) => self.on_catalog_changed(snapshot),
            WorkspaceInput::CatalogReadFailed(message) => self.on_catalog_read_failed(&message),
            WorkspaceInput::RefreshCatalog => self.refresh_catalog(),
            WorkspaceInput::DefaultListCommitted(snapshot) => self.on_default_list_committed(snapshot),
            WorkspaceInput::SidebarRead { read, listing } => self.on_sidebar_read(read, listing),
            WorkspaceInput::SidebarDatabasesRead { read, databases } => {
                self.on_sidebar_databases_read(read, databases);
            }
            WorkspaceInput::ShowSchema { name, shown } => self.on_schema_shown(&name, shown),
            WorkspaceInput::ShowAllSchemas => self.on_all_schemas_shown(),
            WorkspaceInput::ShowSystemDatabases(shown) => self.on_show_system_databases(shown),
            WorkspaceInput::ListKeys => self.list_keys(),
            WorkspaceInput::KeysListed(listed) => self.on_keys_listed(listed),
            WorkspaceInput::LinkChanged => self.on_link_changed(),
            WorkspaceInput::TabCloseDecided { id, approved } => self.on_tab_close_decided(id, approved),
            WorkspaceInput::SelectTable {
                schema,
                name,
                open_mode,
            } => self.dispatch_select_table(schema, name, open_mode),
            WorkspaceInput::WorkspaceTabsChanged => self.on_workspace_tabs_changed(),
            WorkspaceInput::Save(request) => self.on_save_request(request),
            WorkspaceInput::ShowTableStructure(id) => self.on_show_table_structure(id),
            WorkspaceInput::Workspace(event) => self.on_workspace_event(event),
            WorkspaceInput::SavesInFlightChanged(count) => self.on_saves_in_flight_changed(count),
            WorkspaceInput::ShowTransactionTab => self.show_transaction_tab(),
            WorkspaceInput::WorkspaceTabClosed(id) => self.close_workspace_tab_by_id(id),
            WorkspaceInput::CloseWorkspaceTab(id) => self.close_workspace_tab(id),
            WorkspaceInput::CloseActiveWorkspaceTab => self.close_active_workspace_tab(),
            WorkspaceInput::ShowAlert { title, body } => self.show_error_alert(&title, &body),
            WorkspaceInput::ShowToast(msg) => self.show_toast(&msg),
            WorkspaceInput::TabDirtyChanged => self.refresh_unsaved(),
            WorkspaceInput::NewTableTab { schema } => self.on_new_table_tab(schema),
            WorkspaceInput::ShowDiagram { schema } => self.show_diagram(schema, Vec::new()),
            WorkspaceInput::ShowDefinition(object) => self.on_show_definition(object),
            WorkspaceInput::DefinitionLoaded(loaded) => self.on_definition_loaded(loaded),
            WorkspaceInput::EditStructureTab { schema, table } => self.on_edit_structure_tab(schema, table),
            WorkspaceInput::ShowCreateTableForExisting { schema, table } => self.on_show_create_table(schema, table),
            WorkspaceInput::OpenInEditor { sql, database } => self.open_sql_in_editor(sql, database),
            WorkspaceInput::OpenScript { file, text } => self.open_script(&file, text),
            WorkspaceInput::DropTablePrompt { schema, table } => self.on_drop_table_prompt(schema, table),
            WorkspaceInput::DropTableChecked { table, referencing } => self.on_drop_table_checked(table, &referencing),
            WorkspaceInput::DropTableConfirmed { schema, table } => self.on_drop_table_confirmed(schema, table),
            WorkspaceInput::TruncateTablePrompt(table) => self.on_truncate_table_prompt(table),
            WorkspaceInput::NewSchemaPrompt => self.on_new_schema_prompt(),
            WorkspaceInput::DropSchemaPrompt(schema) => self.on_drop_schema_prompt(schema),
            WorkspaceInput::NewDatabasePrompt => self.on_new_database_prompt(),
            WorkspaceInput::DropDatabasePrompt(database) => self.on_drop_database_prompt(database),
            WorkspaceInput::DropDatabaseReleased { target, container, run } => {
                self.on_database_released(target, container, run);
            }
            WorkspaceInput::DatabasesChanged => self.on_databases_changed(),
            WorkspaceInput::Catalog(input) => self.on_catalog_input(input),
            WorkspaceInput::FollowReference { tab, reference } => self.on_follow_reference(tab, *reference),
            WorkspaceInput::ReferenceChecked { tab, reference, found } => {
                self.on_reference_checked(tab, *reference, found);
            }
            WorkspaceInput::SchemaChanged { schema, table } => self.on_schema_changed(schema, table),
            WorkspaceInput::NewEditorTab => self.open_editor_tab(None),
            WorkspaceInput::Editor(input) => self.on_editor_input(input),
            WorkspaceInput::WorkspaceLoaded(loaded) => self.on_workspace_loaded(loaded),
            WorkspaceInput::ResetWorkspaceLayout => self.on_reset_workspace_layout(),
            WorkspaceInput::SafeModeChanged => self.refresh_title(),
            WorkspaceInput::SharesBar => self.on_shares_bar(),
            WorkspaceInput::SavedConnectionsChanged => self.on_saved_connections_changed(),
            WorkspaceInput::WorkspaceLayoutReset(outcome) => self.on_workspace_layout_reset(outcome),
            WorkspaceInput::DraftsNotSaved => self.on_drafts_not_saved(),
            WorkspaceInput::Search(input) => self.on_search(input),
            WorkspaceInput::ImportCsvRequested { schema, table } => self.on_import_csv_requested(schema, table),
            WorkspaceInput::Transfer(input) => self.on_transfer(input),
            WorkspaceInput::ImportCsvReady {
                schema,
                table,
                columns,
                bytes,
            } => self.on_import_csv_ready(schema, table, columns, bytes),
            WorkspaceInput::ImportCsvRun(import) => self.on_import_csv_run(*import),
            WorkspaceInput::ActiveTab(command) => self.on_active_tab_command(command),
            WorkspaceInput::SaveQueryNamed { name, query } => self.on_save_query_named(name, query),
            WorkspaceInput::ConfirmReplaceSavedQuery(query) => self.confirm_replace_saved_query(query),
            WorkspaceInput::ReplaceSavedQuery(query) => self.save_named_query(query, true),
            WorkspaceInput::OpenHistoryQuery(text) => self.open_editor_tab(Some(text)),
            WorkspaceInput::ReplaceActiveTabQuery(text) => self.on_replace_active_tab_query(text),
            WorkspaceInput::RefreshPage(tab) => self.on_refresh_page(tab),
            WorkspaceInput::ExportResults { tab, offer } => self.on_export_results(tab, *offer),
            WorkspaceInput::Share { tab, subject } => self.on_share(tab, *subject),
            WorkspaceInput::ExportEnded { tab, outcome } => self.on_export_ended(tab, outcome),
            WorkspaceInput::ReopenClosedTab(tab) => self.on_reopen_closed_tab(tab),
            WorkspaceInput::RenameTab { id, text } => self.on_rename_tab(id, &text),
            WorkspaceInput::RefreshTab(id) => self.on_refresh_tab(id),
            WorkspaceInput::FocusTab(id) => self.focus_tab(id),
            WorkspaceInput::AskAssistant(request) => self.on_ask_assistant(*request),
            WorkspaceInput::InsertFromAssistant(code) => self.on_insert_from_assistant(code),
            WorkspaceInput::AssistantChanged => self.refresh_assistant(),
        }
    }
}
