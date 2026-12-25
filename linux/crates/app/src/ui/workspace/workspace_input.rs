use std::sync::Arc;

use tablepro_session::{ObjectListSnapshot, Session, SessionHealth};
use uuid::Uuid;

use super::super::export::ExportOffer;
use super::super::host_key_failure::HostKeyFailure;
use super::super::host_key_review::HostKeyReviewOutcome;
use super::catalog_ops::{self, DatabaseDrop};
use super::database_transfer::TransferInput;
use super::saves::SaveRequest;
use super::status_pages::SearchInput;
#[cfg(feature = "terminal")]
use super::terminal;
use super::workspace_tab::ClosedTabDescriptor;
use super::{definitions, sidebar, workspace_tabs};
use crate::services::share_subject::ShareSubject;

#[derive(Debug, Clone, Copy)]
pub enum OpenMode {
    /// Plain sidebar click: activate the table's tab, or append one.
    SwitchOrAppend,
    /// Ctrl+click / right-click "Open in new tab": always append a
    /// new tab even when the same table is already open.
    NewTab,
}

#[derive(Debug)]
pub(crate) enum EditorInput {
    RunStateChanged(Uuid, bool),
    RunFinished(Uuid, crate::workspace::WorkOutcome),
    ContentChanged(Uuid),
    FileChanged(Uuid),
    DatabaseChanged(Uuid),
    TransactionChanged,
    FollowCatalog {
        tab_id: Uuid,
        database: Option<String>,
        session: Option<Arc<Session>>,
    },
    DatabaseOpened(Arc<Session>),
}

#[derive(Debug)]
pub(crate) enum WorkspaceInput {
    HealthChanged(SessionHealth),
    #[cfg(feature = "terminal")]
    Terminal(terminal::TerminalInput),
    /// Another session's tab came into the bar, or the last one left it.
    SharesBar,
    /// The banner's Review Key, for a session parked on a host key.
    ReviewHostKey,
    HostKeyReviewed {
        failure: HostKeyFailure,
        outcome: HostKeyReviewOutcome,
    },
    /// ssh-keygen removed the changed key, or says why it could not.
    OldHostKeyForgotten {
        failure: HostKeyFailure,
        forgotten: Result<(), String>,
    },
    /// Every schema's object list landed: a reconnect read it again, or
    /// a schema change refreshed it.
    CatalogChanged(ObjectListSnapshot),
    /// A refresh of that list failed, and the list stays as it was.
    CatalogReadFailed(String),
    /// Read the session's tables again: the sidebar's Refresh, or a run
    /// in the editor that changed them.
    RefreshCatalog,
    /// The default schema's list landed, as a reconnect commits it.
    DefaultListCommitted(ObjectListSnapshot),
    /// An object list indexed for the sidebar, with the schemas its
    /// sections were made from.
    SidebarRead {
        read: u64,
        listing: sidebar::SidebarListing,
    },
    /// Read the server's databases for the connection's row again.
    ListSidebarDatabases,
    /// The server's databases, for the connection's row.
    SidebarDatabasesRead {
        read: u64,
        databases: Arc<[tablepro_core::meta::SchemaInfo]>,
    },
    ShowSchema {
        name: String,
        shown: bool,
    },
    ShowAllSchemas,
    /// List a key-value engine's keys again, as the search now asks.
    ListKeys,
    /// The keys a listing found, indexed for the sidebar, or why they
    /// could not be listed.
    KeysListed(sidebar::KeysListed),
    /// A reconnect replaced the connection.
    LinkChanged,
    SelectTable {
        schema: Option<String>,
        name: String,
        open_mode: OpenMode,
    },
    NewEditorTab,
    CloseActiveWorkspaceTab,
    Editor(EditorInput),
    /// The session's saved tabs and their editor text, read off the GTK
    /// thread.
    WorkspaceLoaded(workspace_tabs::LoadedWorkspace),
    /// The banner's Reset: move the unreadable saved tabs aside.
    ResetWorkspaceLayout,
    /// The session moved to another Safe Mode level, which the title names.
    SafeModeChanged,
    /// The saved connections changed, the title's icon perhaps with them.
    SavedConnectionsChanged,
    WorkspaceLayoutReset(Result<Option<std::path::PathBuf>, crate::workspace::WorkspaceSaveError>),
    /// An editor draft failed to land after the last one did.
    DraftsNotSaved,
    Search(SearchInput),
    ActiveTab(workspace_tabs::ActiveTabCommand),
    ConfirmReplaceSavedQuery(tablepro_storage::saved_queries::NewSavedQuery),
    ReplaceSavedQuery(tablepro_storage::saved_queries::NewSavedQuery),
    SaveQueryNamed {
        name: String,
        query: String,
    },
    ImportCsvRequested {
        schema: Option<String>,
        table: String,
    },
    /// The file came back with the table's columns beside it, so the
    /// mapping dialog has everything it needs.
    ImportCsvReady {
        schema: Option<String>,
        table: String,
        columns: Vec<tablepro_core::import::ImportColumn>,
        bytes: Vec<u8>,
    },
    ImportCsvRun(Box<super::super::import_dialog::CsvImport>),
    /// The main menu's Export Database and Import SQL File.
    Transfer(TransferInput),
    OpenHistoryQuery(String),
    ReplaceActiveTabQuery(String),
    TabCloseDecided {
        id: Uuid,
        approved: bool,
    },
    RefreshPage(Option<Uuid>),
    ExportResults {
        tab: Uuid,
        offer: Box<ExportOffer>,
    },
    // The tab it came from names a share that has no name of its own.
    Share {
        tab: Option<Uuid>,
        subject: Box<ShareSubject>,
    },
    /// An export a tab offered ended.
    ExportEnded {
        tab: Uuid,
        outcome: crate::workspace::WorkOutcome,
    },
    WorkspaceTabClosed(Uuid),
    /// Close the tab as its close button does, prompts and all.
    CloseWorkspaceTab(Uuid),
    /// The tab order, the selection or a tab's state changed, so the
    /// workspace is saved.
    WorkspaceTabsChanged,
    Save(SaveRequest),
    ShowTableStructure(Uuid),
    /// A save started or settled, or tabs' changes were dropped.
    Workspace(crate::workspace::WorkspaceEvent),
    SavesInFlightChanged(usize),
    /// The transaction banner's Show.
    ShowTransactionTab,
    ShowAlert {
        title: String,
        body: String,
    },
    ShowToast(String),
    /// A table or structure tab gained or lost unsaved changes.
    TabDirtyChanged,
    NewTableTab {
        schema: Option<String>,
    },
    /// The schema's ER diagram: its tab, or a new one.
    ShowDiagram {
        schema: Option<String>,
    },
    ShowDefinition(tablepro_core::meta::ObjectInfo),
    DefinitionLoaded(definitions::DefinitionLoaded),
    EditStructureTab {
        schema: Option<String>,
        table: String,
    },
    ShowCreateTableForExisting {
        schema: Option<String>,
        table: String,
    },
    /// SQL to work on in a new editor tab, moved to `database` when the
    /// text only runs there.
    OpenInEditor {
        sql: String,
        database: Option<String>,
    },
    /// A SQL file handed to TablePro, in a new editor tab bound to it.
    OpenScript {
        file: gio::File,
        text: String,
    },
    DropTablePrompt {
        schema: Option<String>,
        table: String,
    },
    /// The foreign keys on other tables that point at the table, read
    /// before the prompt asks to drop it.
    DropTableChecked {
        table: tablepro_core::TableRef,
        referencing: Vec<tablepro_core::ddl::InboundForeignKey>,
    },
    DropTableConfirmed {
        schema: Option<String>,
        table: String,
    },
    /// Sidebar "Truncate Table…" or "Delete All Documents…".
    TruncateTablePrompt(tablepro_core::TableRef),
    /// Sidebar "New Schema…".
    NewSchemaPrompt,
    /// Sidebar "Drop Schema…".
    DropSchemaPrompt(String),
    /// "New Database…" or "New Keyspace…" on the connection's row.
    NewDatabasePrompt,
    /// "Drop Database…" or "Drop Keyspace…", from the sidebar or the
    /// window.
    DropDatabasePrompt(String),
    /// The window let go of the database Save drops, so the DROP can run
    /// (0034).
    DropDatabaseReleased {
        target: DatabaseDrop,
        container: crate::workspace::PendingContainerDrop,
        run: Box<crate::workspace::CatalogRun>,
    },
    /// A database of the connection was created or dropped, here or in
    /// another of its sessions.
    DatabasesChanged,
    /// A step of a catalog change after its prompt.
    Catalog(catalog_ops::CatalogInput),
    /// A table tab's grid asked to open the rows a foreign key leads to.
    FollowReference {
        tab: uuid::Uuid,
        reference: Box<tablepro_core::browse::RowReference>,
    },
    /// Whether the table a key names is in its schema, read before a
    /// tab opens on it. `None` when the list could not be read.
    ReferenceChecked {
        tab: uuid::Uuid,
        reference: Box<tablepro_core::browse::RowReference>,
        found: Option<bool>,
    },
    SchemaChanged {
        schema: Option<String>,
        table: Option<String>,
    },
    /// Ctrl+Shift+T reopens a tab this session closed last.
    ReopenClosedTab(ClosedTabDescriptor),
    RenameTab {
        id: Uuid,
        text: String,
    },
    /// A browse tab's F5.
    RefreshTab(Uuid),
    /// Bring the tab to the front, for a notification about it.
    FocusTab(Uuid),
    /// An editor tab asked the assistant about a statement.
    AskAssistant(Box<crate::ui::assistant::AssistantRequest>),
    /// A code block's Insert.
    InsertFromAssistant(String),
    /// The provider or a preference of the assistant changed.
    AssistantChanged,
}
