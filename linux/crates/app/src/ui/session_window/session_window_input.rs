use gio::prelude::FileExt;
use gtk4::glib;
use libadwaita as adw;
use tablepro_core::SafeModeLevel;
use tablepro_core::connection_url::ConnectionUrl;
use tablepro_core::credentials::SecretKind;
use tablepro_session::SessionKey;
use tablepro_storage::{
    ConnectionColor, ConnectionGroupName, ConnectionProjectName, ConnectionTag, ConnectionTagName, SavedConnection,
};
use uuid::Uuid;

use crate::services::library_outline::{LibraryItem, LibraryMove};
use crate::services::saved_connection_editor::GroupChoice;

use super::connect_failure_details::Remedy;
use super::file_location_dialog::LocationChoice;
use super::resolve_file_identity::ResolvedFile;
use super::session_window_command::SessionWindowCommand;
use crate::services::connection_deletion::DeletionOptions;
use crate::ui::connect_dialog::ConnectSubmission;
use crate::ui::workspace::DatabaseDrop;
use crate::workspace::{CatalogRun, CloseReason, CompletedWork, PendingContainerDrop};

#[derive(Debug)]
pub(crate) enum SessionWindowInput {
    StateFileStatus(super::state_file_status::StateFileKind),
    RetryStateFile(super::state_file_status::StateFileKind),
    /// Open a saved connection, beside the sessions the window holds.
    OpenSaved(Box<SavedConnection>),
    /// Open a database file, as the file manager or the command line
    /// hands it over.
    OpenFile(gio::File),
    /// The file resolved, off the GTK thread, to the session it opens.
    FileResolved(Box<ResolvedFile>),
    /// A SQL script from Files or the command line, on its way to an editor tab.
    Script(ScriptInput),
    /// Open one of the sessions the window was opened to restore.
    Restore(SessionKey),
    /// The saved connections could not be read for this restored key,
    /// which stays recorded for a launch that can read them.
    RestoreUnread(SessionKey),
    /// The restored saved connection as the list holds it now, or `None`
    /// once it is deleted.
    RestoreSaved {
        id: Uuid,
        saved: Option<Box<SavedConnection>>,
    },
    OpenConnectDialog,
    /// A connection link no saved connection matches, for the connect dialog to show.
    ConnectFromLink(Box<ConnectionUrl>),
    /// The connect dialog's Connect: connect, then save the entry.
    ConnectFromDialog(Box<ConnectSubmission>),
    DialogClosed,
    /// The connecting page's Stop, which stops every connect, or the
    /// failed page's Choose Connection.
    CancelConnect,
    /// Stop the connect running for the key.
    StopConnecting(SessionKey),
    /// The failed page's Try Again: connect again from where the failed
    /// connect came from, reading the keyring again.
    RetryConnect,
    /// The failed page's Enter Password: connect again, asking for this
    /// secret instead of reading the keyring's copy.
    RetryWithNewSecret(SecretKind),
    /// The failed page's Edit Connection, with the focus on the setting
    /// that fixes the failure.
    EditConnection,
    /// The way on a failed connect's Details offered for the key.
    Remedy {
        key: SessionKey,
        remedy: Remedy,
    },
    /// Say why the last connect for the key failed, and offer its way on.
    ShowConnectFailure(SessionKey),
    /// Let go of a failed connect the tree keeps a row for.
    ForgetConnectFailure(SessionKey),
    /// Open the connect dialog on a saved connection to change it.
    EditSavedConnection(Uuid),
    /// The assistant is off for the session's connection: open the
    /// connect dialog at the setting that says so.
    EditAssistantSetting(SessionKey),
    /// The connect dialog saved its changes to a saved connection.
    ConnectionSaved(Uuid),
    /// Close the session in front through its prompts.
    Disconnect,
    /// Close the session open under the key through its prompts.
    DisconnectSession(SessionKey),
    /// Open Database… on a connection's row: pick another of its server's
    /// databases to open beside it.
    ChooseDatabaseIn(SessionKey),
    NewTableIn(SessionKey),
    /// New Database… on a connection's row.
    NewDatabaseIn(SessionKey),
    /// New Schema… on a connection's row.
    NewSchemaIn(SessionKey),
    /// Drop Database… on a connection's row, which asks which one first,
    /// or on the row of a database open beside its connection.
    DropDatabaseIn(SessionKey),
    /// A session is about to drop a database. The window first closes
    /// the session it holds on that database, through that session's own
    /// prompts, then hands the drop back to the session that asked, and
    /// to no other (0034).
    ReleaseDatabase {
        target: DatabaseDrop,
        container: PendingContainerDrop,
        /// The save that runs the drop, which ends when it is let go of.
        run: Box<CatalogRun>,
    },
    /// The drop the window let go of a database for ran or failed, so the
    /// database may open again.
    DatabaseDropFinished(DatabaseDrop),
    /// A database of the connection under the key was created or
    /// dropped, so each of the connection's sessions lists them again.
    DatabasesChanged(SessionKey),
    /// Open `database` beside the connection under `key`, as a new one
    /// shows nowhere else where the connection's catalog holds its own
    /// database only.
    OpenDatabaseIn {
        key: SessionKey,
        database: String,
    },
    /// The closed database's row the key is of, under its connection.
    OpenDatabase(SessionKey),
    /// A session of the connection under the key reads its catalog again,
    /// so the connection's row lists the server's databases again.
    ListDatabases(SessionKey),
    MovedTab(MovedTab),
    /// The prompts approved closing the session under the key.
    SessionTeardownApproved(SessionKey),
    /// Bring the session under the key to the front.
    ShowSession(SessionKey),
    /// Open a SQL editor tab in the session under the key.
    NewQueryIn(SessionKey),
    /// Read the catalog of the session under the key again.
    RefreshIn(SessionKey),
    // A terminal tab in the session in front: its shell, or its own client.
    NewTerminal(SessionKey),
    OpenCli(SessionKey),
    // The connection tree's row: that session's client, by the name the item showed.
    OpenCliIn(SessionKey, String),
    // The editor menu's Run File in Client, for the query tab in front of the session under the key.
    RunFile(SessionKey),
    OpenSshShell(SessionKey),
    // The terminal module turned on or off in Preferences.
    TerminalEnabled(bool),
    /// Another session came to the front of the shell.
    FrontChanged,
    /// A tab landed in this window's view where it does not belong: on
    /// its bar from another window, or back from a drop outside every
    /// window. Weak and sendable, since the window's input also crosses
    /// to the runtime.
    ReturnTab(glib::SendWeakRef<adw::TabPage>),
    /// The main menu's Safe Mode level for the session that was in front
    /// when the user picked it.
    SetSafeMode {
        key: SessionKey,
        level: SafeModeLevel,
    },
    /// The prompts approved connecting the saved connection again at the
    /// level it was just given.
    ReopenApproved(Uuid),
    /// Close the current tab, or the window when it shows no tab.
    CloseCurrent,
    /// The health banner's Try Again: ask the session to reconnect now.
    Reconnect,
    /// A statement failed because the connection in front keeps SQL from files outside its database: ask to allow
    /// it, save that and connect again.
    AllowFileAccess,
    /// The toast's Reset: move the workspace's unreadable saved tabs
    /// aside.
    ResetWorkspaceLayout,
    /// The application asks the window to close.
    CloseRequested(CloseReason),
    /// A session gained or lost something a logout would lose.
    DirtyChanged,
    /// The number of saves running in a session changed.
    SavesInFlightChanged,
    /// A run, save or export ended in one of the workspace's tabs.
    WorkCompleted(CompletedWork),
    // A program in a terminal tab asked for a notification.
    #[cfg(feature = "terminal")]
    TerminalNotice(crate::workspace::TerminalNotice),
    /// The tab in front, the open tabs or the window's focus changed.
    TabsChanged,
    /// A notification about the tab was clicked.
    FocusTab(Uuid),
    Command(Box<SessionWindowCommand>),
    /// The answer for the file of connect `id` on a filesystem whose
    /// locking the engines cannot trust, or ReadWrite when there was
    /// nothing to ask.
    LocationChosen {
        id: u64,
        choice: LocationChoice,
    },
    /// The user found the file the saved connection `id` lost.
    FileLocated {
        id: Uuid,
        path: std::path::PathBuf,
    },
    /// Read the connection list, which every picker follows from then on.
    LoadConnections,
    ResetConnectionList,
    /// The keyring kept a deleted connection's secrets, so the entry
    /// was kept too. The toast's Try Again runs the same delete again.
    SecretDeleteFailed(Uuid, DeletionOptions),
    /// Ask whether to delete a saved connection.
    DeleteConnection(Uuid),
    /// The user confirmed the delete.
    ConfirmDelete(Uuid, DeletionOptions),
    DuplicateConnection(Uuid),
    /// A colour picked from a connection row's menu, or `None` when the
    /// user cleared it.
    SetConnectionColor(Uuid, Option<ConnectionColor>),
    /// A group picked from a connection row's menu, or `None` when the
    /// user took it out of one.
    SetConnectionGroup(Uuid, GroupChoice),
    /// A tag ticked on or off in a connection row's menu.
    SetConnectionTag(Uuid, Uuid, bool),
    Library(LibraryEdit),
    /// A new tag, put on the connection `on` when there is one.
    CreateTag {
        name: ConnectionTagName,
        color: ConnectionColor,
        on: Option<Uuid>,
    },
    /// A tag renamed or recoloured in Manage Tags.
    UpdateTag(ConnectionTag),
    DeleteTag(Uuid),
    ManageTags,
    NewProject,
    ManageProjects,
    ExportConnections,
    ImportConnections,
    /// The file the user picked to import, read off the GTK thread.
    ConnectionsFileRead {
        path: std::path::PathBuf,
        bytes: Vec<u8>,
    },
    /// What importing that file would do, for the user to agree to.
    ImportPreviewed(Box<tablepro_storage::ImportPreview>),
    ImportFromApp,
    ShowToast(String),
    SecretSave(crate::services::secret_save_report::SecretSaveOutcome),
}

/// What an editor tab that moved to another database asks of the window
/// (0030).
#[derive(Debug)]
pub(crate) enum MovedTab {
    /// Tab `tab_id` of the session under `key` moved to `database`,
    /// `None` for its connection's own: its completion reads that
    /// database's session.
    Follow {
        key: SessionKey,
        tab_id: uuid::Uuid,
        database: Option<String>,
    },
    /// A tab of the session under `key` changed the catalog of
    /// `database`, which another session of its connection may hold.
    Refresh { key: SessionKey, database: String },
}

// A change to the library's groups, order or favourites.
#[derive(Debug)]
pub(crate) enum LibraryEdit {
    // `with` is a connection filed in the new group in the same write.
    CreateGroup {
        parent: Option<Uuid>,
        name: ConnectionGroupName,
        with: Option<Uuid>,
    },
    RenameGroup(Uuid, ConnectionGroupName),
    // The picker action asked before sending it.
    DeleteGroup(Uuid),
    Change(LibraryMove),
    SetFavourite(Uuid, bool),
    // `switch` makes the new project the active one, as the switcher's New Project… does.
    CreateProject {
        name: ConnectionProjectName,
        switch: bool,
    },
    RenameProject(Uuid, ConnectionProjectName),
    // The dialog asked before sending it.
    DeleteProject(Uuid),
    MoveProject {
        id: Uuid,
        before: Option<Uuid>,
    },
    // `None` is no project.
    MoveToProject {
        item: LibraryItem,
        project: Option<Uuid>,
    },
}

#[derive(Debug)]
pub(crate) enum ScriptInput {
    /// Open it in an editor tab.
    Open(gio::File),
    Loaded {
        file: gio::File,
        text: Result<String, String>,
        /// The session in front when the read began, which takes the script if it is still open.
        target: Option<SessionKey>,
    },
    // A shared link's SQL, which opens as a script does with no file behind it.
    Shared {
        title: String,
        sql: String,
    },
    /// The waiting scripts banner's Cancel.
    DropWaiting,
    /// Scripts another window's user chose this window's session for.
    For {
        key: SessionKey,
        scripts: Vec<WaitingScript>,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum WaitingScript {
    File { file: gio::File, text: String },
    Shared { title: String, sql: String },
}

impl WaitingScript {
    pub(crate) fn file(&self) -> Option<&gio::File> {
        match self {
            Self::File { file, .. } => Some(file),
            Self::Shared { .. } => None,
        }
    }

    // A second ask for the same file or the same shared SQL replaces the first.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File { file, .. }, Self::File { file: other, .. }) => file.equal(other),
            (Self::Shared { sql, .. }, Self::Shared { sql: other, .. }) => sql == other,
            _ => false,
        }
    }
}
