// Links the SQLite sqlx calls (core ADR 0150).
#[cfg(not(target_vendor = "apple"))]
use sqlcipher_sys as _;

mod connection_color;
mod connection_group;
mod connection_group_name;
mod connection_icon;
mod connection_project;
mod connection_project_name;
mod connection_tag;
mod connection_tag_name;
mod connections;
mod credentials;
pub mod document;
mod document_problem;
pub mod drafts;
mod error;
pub mod favourites;
pub mod filter_presets;
pub mod fs;
mod group_name_error;
mod group_tree;
pub mod highlight_rules;
pub mod journal;
mod lenient;
mod library_icon;
mod name_rules;
mod paths;
mod project_name_error;
pub mod query_history;
pub mod saved_queries;
mod saved_query_database;
pub mod store_identity;
mod stored_id;
pub mod table_folders;
mod table_scopes;
mod tag_name_error;
pub mod team_library;
mod unix_time;
pub mod upgrade_copies;

pub use connection_color::ConnectionColor;
pub use connection_group::ConnectionGroup;
pub use connection_group_name::ConnectionGroupName;
pub use connection_icon::ConnectionIcon;
pub use connection_project::ConnectionProject;
pub use connection_project_name::ConnectionProjectName;
pub use connection_tag::ConnectionTag;
pub use connection_tag_name::ConnectionTagName;
pub use connections::field_trust;
pub use connections::{
    ALLOW_FILE_ACCESS_FIELD, AwsTargetKind, CONNECT_TIMEOUT_FIELD, CONNECT_TIMEOUT_SECS, CloudSqlAuth, CloudSqlProxy,
    CloudflareAuth, CloudflareTunnel, CommittedWrite, ConnectionDetails, ConnectionList, ConnectionListSnapshot,
    ConnectionListState, ConnectionOrigin, ConnectionStore, CredentialPassword, CredentialProfile, CredentialReference,
    DRIVER_TYPES, DeviceOnly, EngineNames, FILE_ACCESS_PATH_FIELD, FileEdit, HandedProfile, ImportChange, ImportEntry,
    ImportPreview, ImportReport, ImportedConnection, KnownOrigin, LibraryChange, LibraryRead, LibraryWrite,
    LocalPasswordSource, MAC_TLS, MacTls, NamedServer, ProfileHandoverPlan, ProjectMembership, PulledProfileDeletion,
    Rebuilt, RecordedServer, RemoteFileAccess, RemoveOutcome, SavedConnection, SavedSshAuth, SavedSshConfig,
    SecretOwner, SecretOwnerKind, SocksProxy, SshJumpAuth, SshJumpHost, SshProfile, SshRemoteFile, SshRoute,
    SshRouteHop, SshRouteTarget, SshTotp, SshTotpAlgorithm, SshTotpMode, SyncedLibrary, TunnelCommand,
    TunnelCommandMethod, VaultAuth, VaultDatabaseRole, connect_timeout_in, core_driver, login_mode_of,
    offers_file_access, set_connect_timeout_in, wire_type,
};
pub use credentials::{
    CredentialDemand, CredentialError, KeyringCredentials, KeyringError, ResolvedSecret, SecretItemLabeler,
    SecretLabeler, english_item_label, english_secret_label,
};
pub use document_problem::{DocumentProblem, DocumentProblemKind};
pub use drafts::{DraftId, DraftScope, DraftStore, DraftSummary};
pub use error::StorageError;
pub use favourites::{
    DatabaseEnvironment, FavouriteContents, FavouriteDatabase, FavouriteDigests, FavouriteTable, FavouriteWrite,
    Favourites,
};
pub use group_name_error::GroupNameError;
pub use group_tree::GroupTree;
pub use journal::{ChangeJournal, JournalEntry, RecordKind, RecordRef};
pub use library_icon::{LibraryIcon, SymbolName};
pub use name_rules::numbered_names;
pub use name_rules::shown as shown_name;
pub use paths::StoragePaths;
pub use project_name_error::ProjectNameError;
pub use query_history::QueryHistory;
pub use saved_queries::{
    SavedQueries, SavedQueriesSnapshot, SavedQueryContents, SavedQueryFolder, SavedQueryFolders, SavedQuerySettlement,
    SavedQueryWrite,
};
pub use saved_query_database::SavedQueryDatabase;
pub use store_identity::{StoreContinuity, StoreIdentity};
pub use table_folders::{
    TableFolder, TableFolderContents, TableFolderItem, TableFolderWrite, TableFolders, TableRef, TableScope,
};
pub use tag_name_error::TagNameError;
pub use team_library::{
    TeamLibraryAgreed, TeamLibraryCopy, TeamLibraryDeparted, TeamLibraryEnvelope, TeamLibraryImported, TeamLibraryItem,
    TeamLibraryKind, TeamLibraryLeavings, TeamLibraryLedger, TeamLibraryLeft, TeamLibraryLeftEnvelope,
    TeamLibraryLeftPassword, TeamLibraryLocal, TeamLibraryMove, TeamLibraryOwner, TeamLibraryQuestion, TeamLibraryRef,
    TeamLibraryRestored, TeamLibrarySave, TeamLibraryStore, TeamLibraryTeam, TeamLibraryWriter,
    delete_other_owners_blocking as delete_other_team_library_owners_blocking, departed_of_other_owners_blocking,
};
