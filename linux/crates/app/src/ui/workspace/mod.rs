//! One connection session's workspace: the sidebar of its tables, the
//! tabs open on them in the tab view of the window's shell, which every
//! session of the window shares, its banners and its assistant. What the
//! shell shows of it while it is in front are its properties. A
//! workspace never changes session; a disconnect drops it, and the
//! window shows the connection picker once it holds no session.

mod assistant;
mod catalog_dialogs;
mod catalog_ops;
mod close_flow;
mod database_transfer;
mod definitions;
mod diagram;
mod editor_label;
mod favorite_folders;
mod finished_work;
mod health_banner;
mod imp;
mod import;
mod import_ledger;
mod recent_tabs;
mod references;
mod saves;
mod schema_chooser;
mod schema_filter;
mod session_watches;
mod sidebar;
mod sidebar_width;
mod status_pages;
mod structure;
mod structure_target;
mod tab_factory;
mod tab_identity;
mod tab_index;
mod tab_rename;
mod tab_spec;
mod tab_title;
mod table_naming;
#[cfg(feature = "terminal")]
mod terminal;
#[cfg(feature = "terminal")]
mod terminal_ssh;
#[cfg(test)]
pub(crate) mod tests;
mod transaction_banner;
mod unsaved_icon;
mod window_tabs;
mod window_title;
mod workspace_actions;
mod workspace_input;
mod workspace_model;
mod workspace_persistence;
mod workspace_shell;
mod workspace_shell_imp;
mod workspace_tab;
mod workspace_tab_view;
mod workspace_tabs;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use tablepro_core::meta::SchemaInfo;
use tablepro_core::{DataModel, EditorSession};
use tablepro_session::{Session, SessionKey};
use uuid::Uuid;

pub(crate) use self::catalog_ops::DatabaseDrop;
pub(crate) use self::database_transfer::TransferInput;
pub(crate) use self::saves::SaveRequest;
use self::session_watches::SessionWatches;
pub(crate) use self::status_pages::SearchInput;
#[cfg(feature = "terminal")]
pub(crate) use self::tab_spec::TerminalOpen;
use self::tab_title::ConnectionLabel;
#[cfg(feature = "terminal")]
pub(crate) use self::terminal::TerminalInput;
pub(crate) use self::workspace_actions::show_transfer_actions;
pub use self::workspace_input::OpenMode;
pub(crate) use self::workspace_input::{EditorInput, WorkspaceInput};
pub(crate) use self::workspace_shell::WorkspaceShell;
use self::workspace_tab::CLOSED_TABS_CAPACITY;
#[cfg(feature = "terminal")]
pub use self::workspace_tab::TerminalTabSlot;
pub use self::workspace_tab::{
    ClosedTabDescriptor, DiagramTabSlot, EditorTabSlot, KeyTabSlot, StructureTabSlot, TableTabSlot, WorkspaceTab,
};
pub(crate) use self::workspace_tab_view::page_position;
use super::export::{ExportLedger, ExportLedgerInit, ExportReporter};
use super::history_dialog::HistoryDialog;
use crate::application::AppServices;
use crate::runtime::{DeliverInput, InputSender};
use crate::services::change_tracker_registry::ChangeTrackerRegistry;
use crate::services::session_context::SessionContext;
use crate::services::structure_tracker_registry::StructureTrackerRegistry;
use crate::workspace::{ApplicationInhibit, CloseBlocker, CloseGuards, WindowInhibitor, WorkspaceHandle};

glib::wrapper! {
    pub struct Workspace(ObjectSubclass<imp::Workspace>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// What a window hands the workspace it builds for an adopted session.
pub(crate) struct WorkspaceInit {
    pub key: SessionKey,
    pub session: Arc<Session>,
    pub services: Rc<AppServices>,
    /// The window's own, whose session slot the workspace does not use.
    pub context: Rc<SessionContext>,
    pub window: adw::ApplicationWindow,
    /// The window's prompts, so a tab's close and the window's never ask
    /// at once.
    pub close_guards: Rc<CloseGuards>,
    /// The window's shell, whose tab view, header bars and sidebar the
    /// workspace shares with the window's other sessions.
    pub shell: WorkspaceShell,
}

pub(crate) type WorkspaceSender = InputSender<WorkspaceInput>;

pub(crate) struct WorkspaceModel {
    context: Rc<SessionContext>,
    /// What the session's tabs are saved under.
    key: SessionKey,
    input: WorkspaceSender,
    this: glib::WeakRef<Workspace>,
    window: glib::WeakRef<adw::ApplicationWindow>,
    shell: glib::WeakRef<WorkspaceShell>,
    settings: Rc<tablepro_linux_platform::AppSettings>,
    storage: crate::storage::SharedStorage,
    tasks: tablepro_session::runtime::Tasks,
    history: crate::services::history_service::HistoryService,
    drafts: Rc<crate::workspace::DraftWriter>,
    saved_connections: Rc<crate::services::saved_connection_list::SavedConnectionList>,
    /// The connection the tabs and the titles name.
    label: Rc<ConnectionLabel>,
    /// The session's assistant pane and what it may send.
    assistant: assistant::AssistantColumn,
    sidebar: sidebar::SidebarView,
    /// The schemas the sidebar's sections are made from, which also
    /// decide whether tab titles name their schema.
    catalog_schemas: Arc<[SchemaInfo]>,
    /// The last schema read the sidebar asked for; an older one landing
    /// late is not shown.
    sidebar_read: u64,
    schema_filter: schema_chooser::SidebarFilter,
    definition_reads: u64,
    /// The Show Definition read in flight, which a newer one supersedes.
    definition_read: Option<definitions::DefinitionRead>,
    /// Whether every schema's list has landed once. Until then the
    /// sidebar shows the default schema's.
    all_schemas_listed: bool,
    reconnect_banner: adw::Banner,
    transaction_banner: adw::Banner,
    /// Says the sidebar's list could not be read again, until a read
    /// lands.
    catalog_banner: adw::Banner,
    /// Set when the session's engine holds keys, not tables: its sidebar
    /// lists keys, and a key opens in a key tab.
    keys: Option<sidebar::KeySidebar>,
    /// Says the saved tabs could not be read, until Reset moves them
    /// aside.
    layout_banner: adw::Banner,
    catalog_pending_bar: gtk::Revealer,
    catalog_pending_label: gtk::Label,
    catalog_pending_spinner: adw::Spinner,
    catalog_preview_button: gtk::Button,
    catalog_discard_button: gtk::Button,
    catalog_save_button: gtk::Button,
    /// Tables reached by Cascade when a staged truncate runs on Save.
    pending_cascades: HashMap<tablepro_core::meta::TableRef, Vec<tablepro_core::meta::TableRef>>,
    /// Removes a changed host key from known_hosts. `None` without ssh.
    ssh: Option<tablepro_ssh::SshServices>,
    file_revealer: Rc<dyn crate::ui::file_reveal::FileRevealer>,
    /// Held until a Replace's ssh-keygen finishes too, so a second
    /// Replace cannot remove the key the first one's retry wrote.
    reviewing_host_key: bool,
    tab_view: adw::TabView,
    /// Which tab each page shows.
    index: Rc<tab_index::TabIndex>,
    /// The session's hold on the shared tab view, let go of at shutdown.
    tab_view_watch: Option<workspace_tabs::TabViewWatch>,
    /// Builds every tab the workspace opens.
    factory: Rc<tab_factory::TabFactory>,
    /// Whether tab titles name the schema, from the session's schemas.
    naming: Rc<Cell<table_naming::TableNaming>>,
    /// Per-tab state, by tab id. Display order is read from the tab
    /// view's pages.
    workspace_tabs: Rc<RefCell<HashMap<Uuid, WorkspaceTab>>>,
    /// Pending row edits, one tracker per Table tab.
    change_trackers: Rc<ChangeTrackerRegistry>,
    /// Pending DDL, one tracker per Structure tab.
    structure_trackers: Rc<StructureTrackerRegistry>,
    /// Starts, stops and settles the saves, and says what closing any
    /// part of the workspace would lose.
    workspace_handle: WorkspaceHandle,
    close_guards: Rc<CloseGuards>,
    /// The exports running from this workspace's grids.
    exports: Rc<ExportLedger>,
    /// The CSV imports running into this workspace's tables.
    imports: Rc<import_ledger::ImportLedger>,
    history_dialog: Option<HistoryDialog>,
    quick_open_dialog: Option<super::quick_open::QuickOpen>,
    saved_queries_dialog: Option<super::saved_queries_dialog::SavedQueriesDialog>,
    import_dialog: Option<super::import_dialog::ImportCsvDialog>,
    driver_id: String,
    account: crate::services::account_service::AccountHandle,
    telemetry: crate::services::telemetry::Telemetry,
    /// The driver as the user knows it, for the header's subtitle.
    driver_name: String,
    /// Writes the tab list a moment after the last change.
    workspace: Rc<workspace_persistence::WorkspacePersistence>,
    // Until the saved tabs are back, a script waits, so a restored tab bound to its file can take it.
    loading_scripts: Option<Vec<(gio::File, String)>>,
    _watches: SessionWatches,
    /// Tells the user once when editor drafts start failing to land.
    _draft_failures: tablepro_session::runtime::WatchForwarder,
}

/// The workspace's own slot: a tab reads it for the session, and it
/// empties when the workspace goes.
fn session_slot(window_context: &SessionContext, session: &Arc<Session>) -> Rc<SessionContext> {
    let context = Rc::new(SessionContext {
        active: crate::services::active_session::ActiveSession::new(),
        ..window_context.clone()
    });
    context.active.replace(session.clone());
    context
}

fn window_inhibitor(window: &adw::ApplicationWindow) -> WindowInhibitor {
    WindowInhibitor::new(ApplicationInhibit::new(window))
}

/// Where the session's editor tabs write their text.
fn draft_writer(
    storage: &crate::storage::SharedStorage,
    tasks: &tablepro_session::runtime::Tasks,
) -> Rc<crate::workspace::DraftWriter> {
    crate::workspace::DraftWriter::new(
        tablepro_storage::DraftStore::new(storage.paths().drafts_dir()),
        tasks.clone(),
    )
}

/// What the session's engine holds: tables, keys or collections.
fn data_model(context: &SessionContext, session: &Session) -> DataModel {
    context
        .drivers
        .get(&session.metadata().driver_id)
        .map_or(DataModel::Relational, |driver| driver.capabilities().data_model)
}

/// The driver's name, or its id when this build has no such driver.
fn driver_display_name(context: &SessionContext, driver_id: &str) -> String {
    context
        .drivers
        .get(driver_id)
        .map_or_else(|| driver_id.to_owned(), |driver| driver.display_name().to_owned())
}

/// Tells the user once each time editor drafts start failing to land.
fn draft_failure_watch(
    drafts: &crate::workspace::DraftWriter,
    input: &WorkspaceSender,
) -> tablepro_session::runtime::WatchForwarder {
    let failing = input.clone();
    tablepro_session::runtime::WatchForwarder::new(
        drafts.failing(),
        move |failed: bool| {
            if failed {
                failing.deliver(WorkspaceInput::DraftsNotSaved);
            }
        },
        sidebar::spawn_local,
    )
}

/// The connection as the session's tabs and titles name it.
fn connection_label(key: &SessionKey, services: &AppServices, context: &SessionContext) -> Rc<ConnectionLabel> {
    Rc::new(ConnectionLabel::new(
        key.clone(),
        services.saved_connections.clone(),
        context.active.clone(),
    ))
}

/// What the tab view's parts are built from.
struct TabsInit<'a> {
    key: &'a SessionKey,
    session: &'a Arc<Session>,
    services: &'a AppServices,
    context: &'a Rc<SessionContext>,
    drafts: &'a Rc<crate::workspace::DraftWriter>,
    exports: &'a Rc<ExportLedger>,
    label: &'a Rc<ConnectionLabel>,
}

struct WorkspaceTabParts {
    tab_view: adw::TabView,
    index: Rc<tab_index::TabIndex>,
    workspace_tabs: workspace_persistence::WorkspaceTabs,
    change_trackers: Rc<ChangeTrackerRegistry>,
    structure_trackers: Rc<StructureTrackerRegistry>,
    naming: Rc<Cell<table_naming::TableNaming>>,
    factory: Rc<tab_factory::TabFactory>,
    workspace_handle: WorkspaceHandle,
    /// What the session's assistant may send, which editor tabs ask.
    assistant: Rc<crate::ui::assistant::AssistantAccess>,
    tab_view_watch: workspace_tabs::TabViewWatch,
}

/// A dialog the user already closed has left its window, and closing it
/// again logs a critical.
fn close_if_presented(dialog: &adw::Dialog) {
    if dialog.parent().is_some() {
        dialog.close();
    }
}

/// The exports this workspace's grids start, listed in the shell's
/// operations button once the shell holds the workspace, and reported in
/// its toasts.
fn export_ledger(
    shell: &WorkspaceShell,
    window: &adw::ApplicationWindow,
    services: &AppServices,
    context: &SessionContext,
    input: &WorkspaceSender,
) -> Rc<ExportLedger> {
    let exports = ExportLedger::new(ExportLedgerInit {
        tasks: services.tasks.clone(),
        hold: context.hold.clone(),
        reporter: ExportReporter::new(window, &shell.toast_overlay(), services.file_revealer.clone()),
        inhibitor: window_inhibitor(window),
    });
    let ended = input.clone();
    exports.on_ended(move |tab, outcome| ended.deliver(WorkspaceInput::ExportEnded { tab, outcome }));
    exports
}

/// The tab view's registries, the factory that builds every tab into
/// them, and the handle that saves and settles their changes.
fn build_tabs(shell: &WorkspaceShell, init: TabsInit<'_>, input: &WorkspaceSender) -> WorkspaceTabParts {
    let TabsInit {
        key,
        session,
        services,
        context,
        drafts,
        exports,
        label,
    } = init;
    let engine = driver_display_name(context, &session.metadata().driver_id);
    let assistant = assistant::access(services, key, context.active.clone(), engine);
    let change_trackers = Rc::new(ChangeTrackerRegistry::default());
    let structure_trackers = Rc::new(StructureTrackerRegistry::default());
    let workspace_tabs: workspace_persistence::WorkspaceTabs = Rc::new(RefCell::new(HashMap::new()));
    let index = Rc::new(tab_index::TabIndex::default());
    let tab_view = shell.tab_view();
    let window_tabs = Rc::new(window_tabs::WindowTabs::new(
        workspace_tabs.clone(),
        index.clone(),
        &tab_view,
    ));
    let events = input.clone();
    let workspace_handle = WorkspaceHandle::new(crate::workspace::WorkspaceDeps {
        session: context.active.clone(),
        tasks: context.tasks.clone(),
        hold: context.hold.clone(),
        history: Some(services.history()),
        rows: change_trackers.clone(),
        structures: structure_trackers.clone(),
        directory: window_tabs,
        events: Rc::new(move |event| events.deliver(WorkspaceInput::Workspace(event))),
        engine: crate::workspace::EngineProfile::of(&context.drivers, &session.metadata().driver_id),
    });
    let saves = input.clone();
    workspace_handle
        .ledger()
        .on_change(move |count| saves.deliver(WorkspaceInput::SavesInFlightChanged(count)));
    let catalog_changed = input.clone();
    workspace_handle
        .catalog()
        .on_change(move || catalog_changed.deliver(WorkspaceInput::Catalog(catalog_ops::CatalogInput::PendingChanged)));

    let naming = Rc::new(Cell::new(table_naming::TableNaming::default()));
    let factory = tab_factory::TabFactory::new(tab_factory::TabFactoryParts {
        view: tab_view.clone(),
        tabs: workspace_tabs.clone(),
        index: index.clone(),
        input: input.clone(),
        shell: shell.downgrade(),
        toasts: shell.toast_overlay().downgrade(),
        context: context.clone(),
        settings: services.settings.clone(),
        storage: services.storage.clone(),
        history: Some(services.history()),
        drafts: drafts.clone(),
        draft_scope: crate::workspace::WorkspaceFileName::for_key(key).draft_scope(),
        change_trackers: change_trackers.clone(),
        structure_trackers: structure_trackers.clone(),
        exports: exports.clone(),
        read_only: session.read_only(),
        naming: naming.clone(),
        label: label.clone(),
        assistant: assistant.clone(),
        snippets: services.snippets.clone(),
    });
    let tab_view_watch = workspace_tabs::connect_tab_view(&tab_view, &index, input);
    WorkspaceTabParts {
        tab_view,
        index,
        workspace_tabs,
        change_trackers,
        structure_trackers,
        naming,
        factory,
        workspace_handle,
        assistant,
        tab_view_watch,
    }
}

fn connect_workspace_parts(
    imp: &imp::Workspace,
    sidebar: &sidebar::SidebarView,
    tabs: &WorkspaceTabParts,
    input: &WorkspaceSender,
) -> assistant::AssistantColumn {
    sidebar.set_catalog(tabs.workspace_handle.catalog().clone());
    imp.factory.replace(Some(tabs.factory.clone()));
    let assistant = assistant::install(tabs, input);
    let _ = imp.assistant_pane.set(assistant.pane());
    transaction_banner::connect_show(&imp.transaction_banner, input);
    catalog_ops::connect_pending_bar(
        &imp.catalog_preview_button,
        &imp.catalog_discard_button,
        &imp.catalog_save_button,
        input,
    );
    assistant
}

fn watch_session_and_drafts(
    session: &Session,
    services: &AppServices,
    drafts: &crate::workspace::DraftWriter,
    input: &WorkspaceSender,
) -> (SessionWatches, tablepro_session::runtime::WatchForwarder) {
    (
        SessionWatches::new(session, &services.saved_connections, input),
        draft_failure_watch(drafts, input),
    )
}

impl Workspace {
    pub(crate) fn new(init: WorkspaceInit) -> Self {
        let workspace: Self = glib::Object::new();
        let imp = workspace.imp();
        let input = workspace.bind(&init.shell, &init.key, &init.session);
        let context = session_slot(&init.context, &init.session);
        let storage = init.services.storage.clone();
        let tasks = init.services.tasks.clone();
        let drafts = draft_writer(&storage, &tasks);
        let persistence = workspace_persistence::WorkspacePersistence::new(storage.workspaces().clone());
        let exports = export_ledger(&init.shell, &init.window, &init.services, &context, &input);
        let imports = import_ledger::ImportLedger::new(context.hold.clone(), window_inhibitor(&init.window));
        let data = data_model(&context, &init.session);
        let _ = imp.data_model.set(data);
        let sidebar = sidebar::build(&input, &init.session, &tasks, data);
        let label = connection_label(&init.key, &init.services, &context);
        let tabs = build_tabs(
            &init.shell,
            TabsInit {
                key: &init.key,
                session: &init.session,
                services: &init.services,
                context: &context,
                drafts: &drafts,
                exports: &exports,
                label: &label,
            },
            &input,
        );
        let _ = imp.index.set(tabs.index.clone());
        let assistant = connect_workspace_parts(imp, &sidebar, &tabs, &input);
        let (watches, draft_failures) = watch_session_and_drafts(&init.session, &init.services, &drafts, &input);
        let model = WorkspaceModel {
            assistant,
            driver_name: driver_display_name(&context, &init.session.metadata().driver_id),
            driver_id: init.session.metadata().driver_id.clone(),
            account: init.services.account(),
            telemetry: init.services.telemetry(),
            context,
            key: init.key,
            input,
            this: workspace.downgrade(),
            window: init.window.downgrade(),
            shell: init.shell.downgrade(),
            settings: init.services.settings.clone(),
            storage,
            tasks,
            history: init.services.history(),
            drafts,
            saved_connections: init.services.saved_connections.clone(),
            label,
            sidebar,
            catalog_schemas: Arc::from([]),
            sidebar_read: 0,
            schema_filter: schema_chooser::SidebarFilter::new(&workspace),
            definition_reads: 0,
            definition_read: None,
            all_schemas_listed: false,
            reconnect_banner: imp.reconnect_banner.get(),
            transaction_banner: imp.transaction_banner.get(),
            catalog_banner: imp.catalog_banner.get(),
            keys: (data == DataModel::KeyValue).then(|| sidebar::KeySidebar::new(imp.key_limit_banner.get())),
            layout_banner: imp.layout_banner.get(),
            catalog_pending_bar: imp.catalog_pending_bar.get(),
            catalog_pending_label: imp.catalog_pending_label.get(),
            catalog_pending_spinner: imp.catalog_pending_spinner.get(),
            catalog_preview_button: imp.catalog_preview_button.get(),
            catalog_discard_button: imp.catalog_discard_button.get(),
            catalog_save_button: imp.catalog_save_button.get(),
            pending_cascades: HashMap::new(),
            ssh: init.services.ssh(),
            file_revealer: init.services.file_revealer.clone(),
            reviewing_host_key: false,
            tab_view: tabs.tab_view,
            index: tabs.index,
            tab_view_watch: Some(tabs.tab_view_watch),
            factory: tabs.factory,
            naming: tabs.naming,
            workspace_tabs: tabs.workspace_tabs,
            change_trackers: tabs.change_trackers,
            structure_trackers: tabs.structure_trackers,
            workspace_handle: tabs.workspace_handle,
            close_guards: init.close_guards,
            exports: exports.clone(),
            imports: imports.clone(),
            history_dialog: None,
            quick_open_dialog: None,
            saved_queries_dialog: None,
            import_dialog: None,
            workspace: persistence,
            loading_scripts: Some(Vec::new()),
            _watches: watches,
            _draft_failures: draft_failures,
        };
        workspace.hold(model, [exports, imports]);
        workspace
    }

    fn bind(&self, shell: &WorkspaceShell, key: &SessionKey, session: &Session) -> WorkspaceSender {
        let imp = self.imp();
        imp.shell.set(Some(shell));
        let input = self.pump_inputs();
        let _ = imp.sender.set(input.clone());
        let _ = imp.key.set(key.clone());
        let _ = imp.connection_id.set(session.metadata().id);
        input
    }

    /// Hold the model, and have every close of the window ask the
    /// `blockers` first. The session is named before the shell holds it,
    /// which titles its row and the header bars from these.
    fn hold(&self, model: WorkspaceModel, blockers: [Rc<dyn CloseBlocker>; 2]) {
        model.refresh_title();
        model.show_affordances();
        model.refresh_assistant();
        self.imp().model.replace(Some(model));
        for blocker in blockers {
            self.register_close_blocker(blocker);
        }
    }

    fn pump_inputs(&self) -> WorkspaceSender {
        let (input, receiver) = crate::runtime::input_queue::<WorkspaceInput>();
        self.imp().pump.replace(Some(crate::runtime::pump_inputs(
            self,
            receiver,
            |workspace, message| workspace.handle_input(message),
        )));
        input
    }

    /// Show the session: its tables, the empty tab area, and the tabs
    /// saved for it. Called once the window listens for the
    /// workspace's signals.
    pub(crate) fn start(&self) {
        self.with_model(WorkspaceModel::open);
    }

    fn show_creation_menu(&self, menu: gio::MenuModel) {
        self.imp().creation_menu.replace(Some(menu));
        self.notify_creation_menu();
    }

    fn show_schema_filter_label(&self, label: String) {
        if *self.imp().schema_filter_label.borrow() != label {
            self.imp().schema_filter_label.replace(label);
            self.notify_schema_filter_label();
        }
    }

    // None while the workspace is handling input.
    pub(super) fn schema_choices(&self) -> Option<schema_chooser::SchemaChoices> {
        self.read(WorkspaceModel::schema_choices)
    }

    /// The key the session is open under.
    pub(crate) fn key(&self) -> Option<SessionKey> {
        self.imp().key.get().cloned()
    }

    pub(crate) fn connection_id(&self) -> Option<Uuid> {
        self.imp().connection_id.get().copied()
    }

    /// What the session's engine holds, which names the page with no
    /// tab open.
    pub(crate) fn data_model(&self) -> Option<DataModel> {
        self.imp().data_model.get().copied()
    }

    /// The editor tab bound to `file`. `None` while the workspace is
    /// handling input.
    // Until then a script waits in the workspace, and its saved tabs may hold the file.
    pub(crate) fn tabs_loading(&self) -> bool {
        self.read(|model| model.loading_scripts.is_some()).unwrap_or(false)
    }

    pub(crate) fn editor_tab_for(&self, file: &gio::File) -> Option<Uuid> {
        self.read(|model| model.editor_tab_for(file)).flatten()
    }

    /// The tab `page` shows, when it is one of this session's. Read from
    /// the index, so it answers while the workspace handles its input.
    pub(crate) fn tab_id(&self, page: &adw::TabPage) -> Option<Uuid> {
        self.imp().index.get()?.id_of(page)
    }

    pub(crate) fn tab_database(&self, id: Uuid) -> Option<String> {
        self.read(|model| model.editor_tab(id).and_then(|editor| editor.tab_database()))
            .flatten()
    }

    /// Whether the session has a tab open.
    pub(super) fn has_tabs(&self) -> bool {
        self.imp().index.get().is_some_and(|index| !index.is_empty())
    }

    /// A page of one of the session's tabs: the one in front if it is,
    /// else the one the user left the session on, else its first.
    pub(super) fn some_page(&self) -> Option<adw::TabPage> {
        let index = self.imp().index.get()?;
        let view = self.imp().shell.upgrade()?.tab_view();
        view.selected_page()
            .filter(|page| index.id_of(page).is_some())
            .or_else(|| index.last_selected().and_then(|id| index.page_of(id)))
            .or_else(|| index.first_in(&view))
    }

    /// What builds the session's tabs, while the session is open.
    fn tab_factory(&self) -> Option<Rc<tab_factory::TabFactory>> {
        self.imp().factory.borrow().clone()
    }

    // The client the tree's Open in item names, while the terminal module is on and the session may open one: it
    // is online, as a client's launch requires.
    #[cfg(feature = "terminal")]
    pub(super) fn client_to_open(&self) -> Option<&'static str> {
        self.read(|model| {
            let session = model.context.active.get()?;
            let online = session.health().borrow().is_online();
            (model.settings.terminal_enabled() && online)
                .then(|| crate::services::terminal::openable_client(&session))
                .flatten()
        })
        .flatten()
    }

    #[cfg(not(feature = "terminal"))]
    pub(super) fn client_to_open(&self) -> Option<&'static str> {
        None
    }

    /// The session's list of tables, which the connection tree shows
    /// under the session's connection.
    pub(super) fn sidebar_view(&self) -> Option<sidebar::SidebarView> {
        self.read(|model| model.sidebar.clone())
    }

    /// The session's assistant, which the shell shows while the session
    /// is in front.
    pub(super) fn assistant_pane(&self) -> Option<crate::ui::assistant::AssistantPane> {
        self.imp().assistant_pane.get().cloned()
    }

    /// Whether the workspace last said it has something to lose.
    pub(crate) fn is_dirty(&self) -> bool {
        self.imp().dirty.get()
    }

    /// The handle a close prompt asks, once a value still typed in a
    /// cell counts as the unsaved change it is.
    pub(crate) fn prompt_handle(&self) -> Option<WorkspaceHandle> {
        self.commit_cell_edits();
        self.handle()
    }

    /// Whether a save of the workspace's is still being written.
    pub(crate) fn is_saving(&self) -> bool {
        self.imp().saving.get()
    }

    /// Whether staged catalog changes can run through `win.save-changes`.
    pub(crate) fn can_save_catalog(&self) -> bool {
        self.imp().catalog_saveable.get()
    }

    /// What the window's actions, the shell, the tabs and background
    /// work send the workspace, whatever it is busy with.
    pub(crate) fn sender(&self) -> Option<WorkspaceSender> {
        self.imp().sender.get().cloned()
    }

    /// The saves and the close prompts' view of the tabs.
    pub(crate) fn handle(&self) -> Option<WorkspaceHandle> {
        self.read(|model| model.workspace_handle.clone())
    }

    /// Make a value typed into a cell an unsaved change, as the focus
    /// leaving the cell does, so the close prompts ask about it.
    pub(crate) fn commit_cell_edits(&self) {
        for browse in self.read(|model| model.browse_tabs(None)).unwrap_or_default() {
            browse.commit_cell_edit();
        }
        for editor in self.read(|model| model.editor_tabs()).unwrap_or_default() {
            editor.commit_result_edit();
        }
    }

    /// The exports running from this workspace.
    pub(crate) fn exports(&self) -> Option<Rc<ExportLedger>> {
        self.read(|model| model.exports.clone())
    }

    /// Have every close of the window ask about `blocker`'s work first.
    pub(crate) fn register_close_blocker(&self, blocker: Rc<dyn CloseBlocker>) {
        self.with_model(|model| model.workspace_handle.register_close_blocker(blocker));
    }

    /// Write what the workspace shows: the tab list, the editor text,
    /// and the last column drag and filter change. The process is held
    /// until every write lands.
    pub(crate) fn flush(&self) {
        self.with_model(|model| model.flush());
    }

    /// Stop every editor run and take each editor tab's session, so the
    /// teardown closes them all under one hold.
    pub(crate) fn take_editor_sessions(&self) -> Vec<Arc<dyn EditorSession>> {
        self.with_model(|model| model.take_editor_sessions())
            .unwrap_or_default()
    }

    /// Stop the tabs, their reads and the watchers, take the
    /// workspace's actions off the window and drop what it holds. Any
    /// reply still on its way is dropped with the input queue. With
    /// `close_pages` its pages leave the shared tab view too, for a
    /// window that keeps its other sessions; a window that closes whole
    /// lets the view go with its shell, so no session sees another's page
    /// come forward as it goes.
    pub(crate) fn shutdown(&self, close_pages: bool) {
        let imp = self.imp();
        imp.factory.take();
        if let Some(pump) = imp.pump.take() {
            pump.abort();
        }
        let model = match imp.model.try_borrow_mut() {
            Ok(mut model) => model.take(),
            Err(_) => {
                tracing::warn!("the workspace was shut down while it was handling input");
                return;
            }
        };
        if let Some(model) = model {
            model.shutdown(close_pages);
        }
    }

    pub(crate) fn connect_dirty_changed<F: Fn(&Self, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "dirty-changed",
            false,
            glib::closure_local!(move |workspace: &Self, dirty: bool| f(workspace, dirty)),
        )
    }

    pub(crate) fn connect_saves_in_flight_changed<F: Fn(&Self, usize) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "saves-in-flight-changed",
            false,
            glib::closure_local!(move |workspace: &Self, count: u32| {
                f(workspace, usize::try_from(count).unwrap_or(usize::MAX));
            }),
        )
    }

    fn handle_input(&self, message: WorkspaceInput) {
        self.with_model(|model| {
            model.update(message);
            model.refresh_header_actions();
        });
    }

    fn with_model<R>(&self, f: impl FnOnce(&mut WorkspaceModel) -> R) -> Option<R> {
        let mut model = self.imp().model.try_borrow_mut().ok()?;
        model.as_mut().map(f)
    }

    fn read<R>(&self, f: impl FnOnce(&WorkspaceModel) -> R) -> Option<R> {
        let model = self.imp().model.try_borrow().ok()?;
        model.as_ref().map(f)
    }
}

/// Replace `cell`'s text, saying whether it changed.
fn replace_text(cell: &RefCell<String>, text: &str) -> bool {
    if *cell.borrow() == text {
        return false;
    }
    cell.replace(text.to_owned());
    true
}
