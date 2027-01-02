use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use secrecy::SecretString;
use tablepro_account::RefreshTokenVaults;
use tablepro_ai::{AiClient, ModelCatalog};
use tablepro_core::credentials::{
    CredentialInteraction, CredentialPrompter, SecretError, SecretItems, SecretKind, SecretLookup, SecretVault,
};
use tablepro_core::{
    ConnectEnvironment, ConnectionWarning, DatabaseDriver, DriverError, DriverRegistry, FileEndpoint, FileKey,
    LivenessPolicy, SafeModeLevel, UnsupportedFeature, WorkspaceSettings,
};
use tablepro_mcp::TokenVault;
use tablepro_session::runtime::Tasks;
use tablepro_session::{
    ConnectError, ConnectRequest, ConnectServices, ConnectionMetadata, Connector, CredentialSource, DefaultDeadlines,
    DriverConnector, NoStoredCredentials, PendingSession, RefreshedRequest, RequestTarget, Session, SessionDeps,
    resolve_saved,
};
use tablepro_ssh::{InProcessSsh, SshAuth};
use tablepro_storage::{
    ConnectionStore, CredentialDemand, DraftStore, KeyringCredentials, SavedConnection, StorageError, StoragePaths,
    StoreIdentity,
};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::ai::AiAssistant;
use crate::cancel_token::{CancelToken, token};
use crate::drivers::{self, DriverInfo};
use crate::editor_drafts::EditorDraftStore;
use crate::error::CoreError;
use crate::history::QueryHistoryStore;
use crate::host::{HostConfig, HostRefreshTokens, HostSecretStore, HostSecrets, SecretDeleter};
use crate::install_scope::{InstallScope, WindowsInstallTag};
use crate::library::{
    ConnectionLibrary, ConnectionRecord, ConnectionSecrets, LibraryWrites, Redacted, apply, blank, keep_proved_secrets,
    library_icon, parse_id, refuse_moved_file, tls_config,
};
use crate::library_contents::{LibraryConnectionRecord, stored_connection};
use crate::login_answers::{HeldSecrets, LoginPrompter};
use crate::mcp::open_sessions::OpenSessions;
use crate::mcp::{HistoryAccess, StoredTokens};
use crate::prompter::{HostPrompter, HostPrompterBridge};
use crate::runtime::{self, on_runtime};
use crate::saved_query_database::{SavedQueryDatabaseStore, StoreFilesInfo};
use crate::session::{ConnectionWarningTag, DatabaseSession};
use crate::sync::HostSyncedSecrets;

// An app makes one and keeps it.
#[derive(uniffi::Object)]
pub struct Core {
    registry: Arc<DriverRegistry>,
    connector: Arc<DriverConnector>,
    deadlines: Arc<DefaultDeadlines>,
    vault: Arc<dyn SecretVault>,
    deleter: Arc<dyn SecretDeleter>,
    items: Arc<dyn SecretItems>,
    // The TablePro account's, in the same store as every other secret.
    refresh_tokens: RefreshTokens,
    pub(crate) paths: Option<StoragePaths>,
    pub(crate) store: Option<ConnectionStore>,
    writes: LibraryWrites,
    // Opened on first use, so a core that never shows history never migrates or prunes it.
    history: Arc<OnceCell<Arc<QueryHistoryStore>>>,
    saved_queries: Arc<OnceCell<Arc<SavedQueryDatabaseStore>>>,
    drafts: Option<Arc<EditorDraftStore>>,
    pub(crate) tasks: Tasks,
    pub(crate) ssh: Arc<InProcessSsh>,
    client_version: String,
    // One AI client for the app, built on first use.
    ai_client: Arc<OnceCell<AiClient>>,
    // Refreshed into the storage folder's cache, or the bundled copy without one.
    pub(crate) ai_catalog: ModelCatalog,
    // The saved connections' sessions `connect_saved` opened, which the MCP server reaches.
    open_sessions: Arc<OpenSessions>,
    mcp_tokens: Arc<dyn TokenVault>,
    synced_secrets: Option<Arc<dyn HostSyncedSecrets>>,
    pub(crate) install: InstallScope,
}

#[derive(Clone, uniffi::Record)]
pub struct FileOpenRequest {
    // Absolute.
    pub path: String,
    // None lets the file's first bytes decide the engine, then its name.
    pub driver_id: Option<String>,
    pub read_only: bool,
    // `path` must not exist yet.
    pub create: bool,
    // A passphrase, or a raw key as x'…'. None at first: an encrypted file fails with `driver.file_key_required`, or
    // with `driver.file_key_refused` when the key is wrong, and the app asks for it and opens the file again.
    #[uniffi(default = None)]
    pub key: Option<SecretString>,
}

impl std::fmt::Debug for FileOpenRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileOpenRequest")
            .field("path", &self.path)
            .field("driver_id", &self.driver_id)
            .field("read_only", &self.read_only)
            .field("create", &self.create)
            .field("key", &self.key.as_ref().map(|_| Redacted))
            .finish()
    }
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    pub fn new(config: HostConfig, secrets: Box<dyn HostSecrets>) -> Result<Arc<Self>, CoreError> {
        let tasks = runtime::tasks()?;
        let host = Arc::new(HostSecretStore::new(secrets, tasks.clone()));
        Ok(Self::build(
            config,
            SystemSecrets {
                vault: host.clone(),
                deleter: host.clone(),
                items: host.clone(),
                refresh_tokens: Arc::new(HostRefreshTokens(host.clone())),
                folder_token: None,
                synced: None,
            },
            InstallScope::default(),
            tasks,
        ))
    }

    // Secrets go to the platform's own store: Credential Manager on Windows.
    #[uniffi::constructor]
    pub fn with_system_secrets(config: HostConfig, install: WindowsInstallTag) -> Result<Arc<Self>, CoreError> {
        let tasks = runtime::tasks()?;
        let install = InstallScope::of(&install)?;
        let secrets = system_secrets(&install, &tasks)?;
        Ok(Self::build(config, secrets, install, tasks))
    }

    pub fn drivers(&self) -> Vec<DriverInfo> {
        let mut drivers: Vec<DriverInfo> = self
            .registry
            .iter()
            .map(|driver| DriverInfo::of(driver.as_ref()))
            .collect();
        drivers.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        drivers
    }

    // Every assistant shares the core's one AI client, and agent mode reaches the same open sessions and
    // history store as the MCP server.
    pub fn ai_assistant(&self) -> Arc<AiAssistant> {
        Arc::new(AiAssistant::new(
            self.items.clone(),
            self.store.clone(),
            self.tasks.clone(),
            self.client_version.clone(),
            self.ai_client.clone(),
            self.ai_catalog.clone(),
            self.open_sessions(),
            self.history_access(),
        ))
    }

    pub fn library(&self) -> Result<Arc<ConnectionLibrary>, CoreError> {
        let store = self.store.clone().ok_or_else(no_storage)?;
        Ok(Arc::new(ConnectionLibrary::new(
            store,
            self.vault.clone(),
            self.deleter.clone(),
            self.tasks.clone(),
            self.writes.clone(),
        )))
    }

    // Every caller shares one store. A failed open is tried again on the next call.
    pub async fn history(&self) -> Result<Arc<QueryHistoryStore>, CoreError> {
        let paths = self.paths.clone().ok_or_else(no_storage)?;
        let history = self.history.clone();
        let tasks = self.tasks.clone();
        let connections = self.store.clone();
        on_runtime(&self.tasks, async move {
            history
                .get_or_try_init(|| QueryHistoryStore::open(paths, tasks, connections))
                .await
                .cloned()
        })
        .await
    }

    // Every caller shares one store. A failed open is tried again on the next call.
    pub async fn saved_query_database(&self) -> Result<Arc<SavedQueryDatabaseStore>, CoreError> {
        let paths = self.paths.clone().ok_or_else(no_storage)?;
        let database = self.saved_queries.clone();
        let tasks = self.tasks.clone();
        on_runtime(&self.tasks, async move {
            database
                .get_or_try_init(|| SavedQueryDatabaseStore::open(paths, tasks))
                .await
                .cloned()
        })
        .await
    }

    // Every caller shares one store.
    pub fn editor_drafts(&self) -> Result<Arc<EditorDraftStore>, CoreError> {
        self.drafts.clone().ok_or_else(no_storage)
    }

    // Where the stores are, whether or not they are open yet.
    pub fn store_files(&self) -> Result<StoreFilesInfo, CoreError> {
        let paths = self.paths.as_ref().ok_or_else(no_storage)?;
        let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
        Ok(StoreFilesInfo {
            history_folder: text(paths.history_folder()),
            history_database: text(paths.history_database()),
            saved_query_database: text(paths.saved_query_database()),
        })
    }

    pub async fn open_file(
        &self,
        request: FileOpenRequest,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<DatabaseSession>, CoreError> {
        let registry = self.registry.clone();
        let connector = self.connector.clone();
        let deadlines = self.deadlines.clone();
        let tasks = self.tasks.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let path = PathBuf::from(&request.path);
            let endpoint = match request.create {
                true => FileEndpoint::create_new(path.clone()),
                false => FileEndpoint::open_existing(path.clone()),
            }
            .map_err(DriverError::from)?;
            let endpoint = match request.key {
                Some(key) => endpoint.with_key(FileKey::given(key)),
                None => endpoint,
            };
            let driver = match request.driver_id {
                Some(id) => registry.get(&id).ok_or(ConnectError::UnknownDriver(id))?,
                None => file_engine(&registry, &tasks, path.clone()).await?,
            };
            let mut connect = ConnectRequest {
                connect_timeout: None,
                metadata: ConnectionMetadata {
                    id: Uuid::new_v4(),
                    name: file_name(&path),
                    driver_id: driver.id().to_owned(),
                },
                driver,
                target: RequestTarget::File(endpoint),
                workspace_settings: WorkspaceSettings::workspace(false),
                safe_mode: SafeModeLevel::default(),
                tls_not_used: false,
            };
            if request.read_only {
                connect.open_read_only();
            }
            let pending = connector
                .establish(connect, CredentialInteraction::Unattended, cancel)
                .await?;
            let session = Session::start(
                pending,
                SessionDeps {
                    connector,
                    credentials: Arc::new(NoStoredCredentials),
                    deadlines,
                    tasks: tasks.clone(),
                    prompter: None,
                },
            );
            Ok(Arc::new(DatabaseSession::new(session, tasks)))
        })
        .await
    }

    // Typed secrets come first, then Credential Manager; `keep` is stored once it logs in; no prompter, no SSH asks.
    // `database`, in place of the saved one, opens the connection in another of the server's databases.
    pub async fn connect_saved(
        &self,
        id: String,
        database: Option<String>,
        secrets: ConnectionSecrets,
        keep: ConnectionSecrets,
        prompter: Option<Box<dyn HostPrompter>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<DatabaseSession>, CoreError> {
        let id = parse_id(&id)?;
        let store = self.store.clone().ok_or_else(no_storage)?;
        let registry = self.registry.clone();
        let connector = self.connector.clone();
        let deadlines = self.deadlines.clone();
        let vault = self.vault.clone();
        let writes = self.writes.clone();
        let tasks = self.tasks.clone();
        let prompter = self.prompter(prompter);
        let cancel = token(cancel);
        let open_sessions = self.open_sessions.clone();
        on_runtime(&self.tasks, async move {
            let reader = store.clone();
            let saved = tasks
                .spawn_blocking_task(move || reader.list_blocking())
                .await
                .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))??
                .connections
                .iter()
                .find(|saved| saved.id == id)
                .cloned()
                .ok_or_else(|| CoreError::failed("storage.connection_not_found", format!("no connection {id}")))?;
            let dialed = Arc::new(DialedVault {
                inner: vault.clone(),
                store: store.clone(),
                tasks: tasks.clone(),
                read: saved.clone(),
            });
            let credentials = Arc::new(Prefilled::new(&saved, dialed, secrets));
            let asking = prompter.map(|app| LoginPrompter::new(app, saved.clone(), credentials.typed.clone()));
            let prompter = asking
                .clone()
                .map(|asking| Arc::new(asking) as Arc<dyn CredentialPrompter>);
            let logged_in = log_in(
                &saved,
                database.as_deref(),
                &registry,
                &connector,
                credentials.as_ref(),
                prompter.as_ref(),
                cancel,
            )
            .await;
            let answers = asking.map(|asking| asking.end()).unwrap_or_default();
            let mut keep = keep.into_typed();
            keep.retain(|(kind, _)| answers.iter().all(|answer| answer.kind != *kind));
            // A login the database refused went through the SSH server first.
            if logged_in.as_ref().map_or_else(
                |error| matches!(error.code(), "driver.auth" | "driver.access_token_refused"),
                |_| true,
            ) {
                let accepted = answers.into_iter().filter(|answer| answer.remember);
                let accepted = accepted.map(|answer| (answer.kind, answer.secret)).collect();
                keep_proved_secrets(&store, &vault, &writes, &tasks, &saved, accepted, true).await;
            }
            let pending = logged_in?;
            let opened_file = opened_with_key(&registry, &saved, &pending);
            keep_proved_secrets(&store, &vault, &writes, &tasks, &saved, keep, opened_file).await;
            let session = Session::start(
                pending,
                SessionDeps {
                    connector,
                    credentials,
                    deadlines,
                    tasks: tasks.clone(),
                    prompter,
                },
            );
            open_sessions.add(saved, database.filter(|name| !name.is_empty()), &session);
            let stamped = tasks
                .spawn_blocking_task(move || store.touch_last_opened_blocking(id))
                .await;
            if let Ok(Err(error)) = stamped {
                tracing::warn!(%error, "could not record when the connection was opened");
            }
            Ok(Arc::new(DatabaseSession::new(session, tasks)))
        })
        .await
    }

    // A row this device never saves, such as a Team Library copy (core ADR 0079, At use): it signs in with `secrets` and
    // what the prompter is given, never with a secret this device stores, and nothing of it is kept or listed for MCP.
    // The app asks before it uses this device's own credentials (`shared_row_local_uses`).
    pub async fn connect_shared_row(
        &self,
        record: LibraryConnectionRecord,
        database: Option<String>,
        secrets: ConnectionSecrets,
        prompter: Option<Box<dyn HostPrompter>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<DatabaseSession>, CoreError> {
        let id = parse_id(&record.connection.id)?;
        let saved = stored_connection(id, record, None)?;
        let registry = self.registry.clone();
        let connector = self.connector.clone();
        let deadlines = self.deadlines.clone();
        let tasks = self.tasks.clone();
        let prompter = self.prompter(prompter);
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let credentials = Arc::new(Prefilled::new(&saved, Arc::new(NothingStored), secrets));
            let pending = log_in(
                &saved,
                database.as_deref(),
                &registry,
                &connector,
                credentials.as_ref(),
                prompter.as_ref(),
                cancel,
            )
            .await?;
            let session = Session::start(
                pending,
                SessionDeps {
                    connector,
                    credentials,
                    deadlines,
                    tasks: tasks.clone(),
                    prompter,
                },
            );
            Ok(Arc::new(DatabaseSession::new(session, tasks)))
        })
        .await
    }

    // Tests a row this device never saves as `connect_shared_row` opens it, its tunnel command included:
    // `test_connection` takes the rest of a connection from this device's store, which never holds a team copy.
    pub async fn test_shared_row(
        &self,
        record: LibraryConnectionRecord,
        secrets: ConnectionSecrets,
        prompter: Option<Box<dyn HostPrompter>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<(), CoreError> {
        let id = parse_id(&record.connection.id)?;
        let saved = stored_connection(id, record, None)?;
        let registry = self.registry.clone();
        let connector = self.connector.clone();
        let prompter = self.prompter(prompter);
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let credentials = Prefilled::new(&saved, Arc::new(NothingStored), secrets);
            let pending = log_in(
                &saved,
                None,
                &registry,
                &connector,
                &credentials,
                prompter.as_ref(),
                cancel,
            )
            .await?;
            let report = pending.discard().await;
            tracing::debug!(?report, "closed the test connection");
            Ok(())
        })
        .await
    }

    // What to tell the user about how the connection opened, as `DatabaseSession::warnings` says it.
    pub async fn test_connection(
        &self,
        record: ConnectionRecord,
        secrets: ConnectionSecrets,
        prompter: Option<Box<dyn HostPrompter>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ConnectionWarningTag>, CoreError> {
        let id = match record.id.trim() {
            "" => None,
            id => Some(parse_id(id)?),
        };
        let tls = tls_config(&record.tls)?;
        let icon = record.icon.as_ref().map(library_icon).transpose()?;
        let name = record.name.trim().to_owned();
        let store = self.store.clone();
        let registry = self.registry.clone();
        let connector = self.connector.clone();
        let vault = self.vault.clone();
        let tasks = self.tasks.clone();
        let prompter = self.prompter(prompter);
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            // Over the saved entry, as a save is, so settings the form does not show are tested as Connect uses them.
            let stored = match (id, store) {
                (Some(id), Some(store)) => tasks
                    .spawn_blocking_task(move || store.load_blocking())
                    .await
                    .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))??
                    .iter()
                    .find(|saved| saved.id == id)
                    .cloned(),
                _ => None,
            };
            if let Some(stored) = &stored {
                refuse_moved_file(&record, stored)?;
            }
            let mut saved = stored.unwrap_or_else(|| blank(id.unwrap_or_else(Uuid::new_v4)));
            apply(&record, &tls, icon, name, saved.group_id, &mut saved)?;
            refuse_tunnel_command(&saved)?;
            let credentials = Prefilled::new(&saved, vault, secrets);
            let refreshed = resolve_saved(
                &saved,
                &registry,
                &credentials,
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await?;
            let pending = connector
                .establish(refreshed.request, interaction(prompter.as_ref()), cancel)
                .await?;
            let warnings = pending.warnings();
            let report = pending.discard().await;
            tracing::debug!(?report, "closed the test connection");
            Ok(warnings.into_iter().map(ConnectionWarningTag::from).collect())
        })
        .await
    }
}

impl Core {
    fn build(config: HostConfig, secrets: SystemSecrets, install: InstallScope, tasks: Tasks) -> Arc<Self> {
        let liveness = LivenessPolicy::DESKTOP;
        let deadlines = Arc::new(DefaultDeadlines::new(liveness));
        let storage_dir = config.storage_dir.filter(|dir| !dir.trim().is_empty());
        let ssh = Arc::new(if cfg!(target_os = "android") {
            InProcessSsh::of_app(storage_dir.as_deref().map(Path::new))
        } else {
            InProcessSsh::system()
        });
        let client_version = config.client_version.clone();
        let services = ConnectServices {
            environment: ConnectEnvironment::new(config.client_version),
            ssh: ssh.clone(),
            liveness,
        };
        let mcp_tokens = match (&secrets.folder_token, &storage_dir) {
            (Some(folder_token), Some(dir)) => folder_token(dir),
            _ => Arc::new(StoredTokens(secrets.items.clone())) as Arc<dyn TokenVault>,
        };
        let paths = storage_dir.map(|dir| storage_paths(Path::new(&dir)));
        let store = paths
            .as_ref()
            .map(|paths| ConnectionStore::naming(paths, crate::library_contents::ENGINE_NAMES));
        let drafts = paths
            .as_ref()
            .map(|paths| EditorDraftStore::new(DraftStore::new(paths.drafts_dir()), tasks.clone()));
        let ai_catalog = paths.as_ref().map_or_else(ModelCatalog::bundled, |paths| {
            ModelCatalog::new(paths.cache.join("ai-models"))
        });
        Arc::new(Self {
            registry: Arc::new(drivers::registry()),
            connector: Arc::new(DriverConnector::new(services, deadlines.clone())),
            deadlines,
            vault: secrets.vault,
            deleter: secrets.deleter,
            items: secrets.items,
            refresh_tokens: secrets.refresh_tokens,
            paths,
            store,
            writes: LibraryWrites::default(),
            history: Arc::default(),
            saved_queries: Arc::default(),
            drafts,
            tasks,
            ssh,
            client_version,
            ai_client: Arc::default(),
            ai_catalog,
            open_sessions: Arc::default(),
            mcp_tokens,
            synced_secrets: secrets.synced,
            install,
        })
    }

    fn prompter(&self, host: Option<Box<dyn HostPrompter>>) -> Option<Arc<dyn CredentialPrompter>> {
        host.map(|host| Arc::new(HostPrompterBridge::new(host, self.tasks.clone())) as Arc<dyn CredentialPrompter>)
    }

    pub fn secret_vault(&self) -> Arc<dyn SecretVault> {
        self.vault.clone()
    }

    pub(crate) fn vault(&self) -> Arc<dyn SecretVault> {
        self.vault.clone()
    }

    pub(crate) fn connection_store(&self) -> Result<ConnectionStore, CoreError> {
        self.store.clone().ok_or_else(no_storage)
    }

    pub(crate) fn registry(&self) -> Arc<DriverRegistry> {
        self.registry.clone()
    }

    pub(crate) fn deleter(&self) -> Arc<dyn SecretDeleter> {
        self.deleter.clone()
    }

    pub(crate) fn writes(&self) -> LibraryWrites {
        self.writes.clone()
    }

    pub(crate) fn synced_secrets(&self) -> Option<Arc<dyn HostSyncedSecrets>> {
        self.synced_secrets.clone()
    }

    pub fn secret_items(&self) -> Arc<dyn SecretItems> {
        self.items.clone()
    }

    pub(crate) fn refresh_tokens(&self) -> RefreshTokens {
        self.refresh_tokens.clone()
    }

    pub(crate) fn open_sessions(&self) -> Arc<OpenSessions> {
        self.open_sessions.clone()
    }

    pub(crate) fn history_access(&self) -> HistoryAccess {
        HistoryAccess {
            paths: self.paths.clone(),
            store: self.history.clone(),
            connections: self.store.clone(),
        }
    }

    pub(crate) fn client_version(&self) -> String {
        self.client_version.clone()
    }

    pub(crate) fn mcp_tokens(&self) -> Arc<dyn TokenVault> {
        self.mcp_tokens.clone()
    }
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("drivers", &self.registry.len())
            .finish_non_exhaustive()
    }
}

// One folder holds every kind of file, as a packaged app's LocalState does.
fn storage_paths(root: &Path) -> StoragePaths {
    StoragePaths {
        config: root.to_path_buf(),
        state: root.join("state"),
        data: root.join("data"),
        cache: root.join("cache"),
        runtime: root.join("runtime"),
    }
}

fn no_storage() -> CoreError {
    CoreError::failed("ffi.no_storage", "the core was started without a storage folder")
}

// Where each sign-in keeps its refresh token, chosen by its server and account file.
pub(crate) type RefreshTokens = Arc<dyn RefreshTokenVaults>;

struct SystemSecrets {
    vault: Arc<dyn SecretVault>,
    deleter: Arc<dyn SecretDeleter>,
    items: Arc<dyn SecretItems>,
    refresh_tokens: RefreshTokens,
    // The platform store's MCP token for a data folder; None keeps it as the host's `SecretItem::McpToken`.
    folder_token: Option<FolderTokens>,
    // The secrets of synced records the vault does not reach, kept here when the app passes none to `open_sync`.
    synced: Option<Arc<dyn HostSyncedSecrets>>,
}

type FolderTokens = Arc<dyn Fn(&str) -> Arc<dyn TokenVault> + Send + Sync>;

#[cfg(windows)]
fn system_secrets(install: &InstallScope, tasks: &Tasks) -> Result<SystemSecrets, CoreError> {
    let manager = Arc::new(crate::credential_manager::CredentialManager::new(
        crate::credential_manager::PREFIX,
        install,
        tasks.clone(),
    ));
    Ok(SystemSecrets {
        vault: manager.clone(),
        deleter: manager.clone(),
        items: manager.clone(),
        refresh_tokens: Arc::new(crate::credential_manager::SignInTokens(manager.clone())),
        synced: Some(Arc::new(crate::credential_manager::ProfileSecrets(manager.clone()))),
        folder_token: Some(Arc::new(move |dir: &str| {
            Arc::new(crate::credential_manager::FolderToken::new(manager.clone(), dir)) as Arc<dyn TokenVault>
        })),
    })
}

#[cfg(not(windows))]
fn system_secrets(_install: &InstallScope, _tasks: &Tasks) -> Result<SystemSecrets, CoreError> {
    Err(CoreError::failed(
        "ffi.no_system_secret_store",
        "this platform's secret store is not built into the core",
    ))
}

// A stored secret goes only where this connect dials: one found once the connection points elsewhere than when the
// connect read it, as after a pull moved it and its new envelope landed, is no secret, and the person is asked (core
// ADR 0114, A pulled destination does not take a stored secret).
struct DialedVault {
    inner: Arc<dyn SecretVault>,
    store: ConnectionStore,
    tasks: Tasks,
    read: SavedConnection,
}

impl DialedVault {
    async fn identity(&self) -> Option<Option<StoreIdentity>> {
        let store = self.store.clone();
        match self.tasks.spawn_blocking_task(move || store.identity_blocking()).await {
            Ok(Ok(identity)) => Some(identity),
            _ => None,
        }
    }

    // The connection points where the connect read it, and no write came between `before` and now, so the secret read
    // in between is the one for this destination and not one a move away and back left there.
    async fn still_dialed(&self, before: Option<Option<StoreIdentity>>) -> bool {
        let Some(before) = before else {
            return false;
        };
        let store = self.store.clone();
        let read = self.read.clone();
        let listed = self
            .tasks
            .spawn_blocking_task(move || {
                let list = store.list_blocking()?;
                Ok::<_, StorageError>((list, store.identity_blocking()?))
            })
            .await;
        match listed {
            Ok(Ok((list, after))) => {
                after == before
                    && list
                        .connections
                        .iter()
                        .find(|now| now.id == read.id)
                        .is_some_and(|now| same_destination(&read, now))
            }
            _ => false,
        }
    }
}

// What 0056 seals a connection's secret for: where the connection dials and as whom.
fn same_destination(read: &SavedConnection, now: &SavedConnection) -> bool {
    read.driver_id == now.driver_id
        && read.host == now.host
        && read.port == now.port
        && read.database == now.database
        && read.username == now.username
        && read.tls == now.tls
        && read.auth_mode == now.auth_mode
        && read.ssh == now.ssh
        && read.options == now.options
        && read.details.ssh_profile_id == now.details.ssh_profile_id
        && read.details.ssh_route == now.details.ssh_route
        && read.details.credential_profile_id == now.details.credential_profile_id
        && read.details.credential_reference == now.details.credential_reference
        && read.details.redis_database == now.details.redis_database
        && read.details.additional_fields == now.details.additional_fields
}

#[async_trait::async_trait]
impl SecretVault for DialedVault {
    async fn store(&self, id: Uuid, kind: SecretKind, secret: &SecretString, label: &str) -> Result<(), SecretError> {
        self.inner.store(id, kind, secret, label).await
    }

    async fn load(&self, id: Uuid, kind: SecretKind) -> Result<SecretLookup, SecretError> {
        let before = self.identity().await;
        let found = self.inner.load(id, kind).await?;
        if matches!(found, SecretLookup::Found(_)) && !self.still_dialed(before).await {
            tracing::debug!("a stored secret is not given to a connect that read another destination");
            return Ok(SecretLookup::NotStored);
        }
        Ok(found)
    }

    async fn relabel(&self, id: Uuid, kind: SecretKind, label: &str) -> Result<(), SecretError> {
        self.inner.relabel(id, kind, label).await
    }

    async fn delete_kind(&self, id: Uuid, kind: SecretKind) -> Result<(), SecretError> {
        self.inner.delete_kind(id, kind).await
    }

    async fn delete_connection(&self, id: Uuid) -> Result<(), SecretError> {
        self.inner.delete_connection(id).await
    }
}

// Secrets the form or a prompt holds go into the request first; the rest come from the vault.
struct Prefilled {
    typed: HeldSecrets,
    keyring: KeyringCredentials,
}

impl Prefilled {
    fn new(saved: &SavedConnection, vault: Arc<dyn SecretVault>, secrets: ConnectionSecrets) -> Self {
        let typed = secrets.into_typed();
        Self {
            typed: Arc::new(Mutex::new(typed)),
            keyring: KeyringCredentials::for_saved(vault, saved),
        }
    }
}

impl CredentialSource for Prefilled {
    fn refresh(
        &self,
        request: ConnectRequest,
        interaction: CredentialInteraction,
        demand: CredentialDemand,
    ) -> BoxFuture<'static, Result<RefreshedRequest, ConnectError>> {
        let typed = self.typed.clone();
        let keyring = self.keyring.clone();
        Box::pin(async move {
            let mut request = request;
            let kinds = {
                let held = typed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                fill(&mut request, &held);
                held.iter().map(|(kind, _)| *kind).collect::<Vec<_>>()
            };
            let refreshed = keyring
                .keeping_session_secrets(&kinds)
                .refresh(request, interaction, demand)
                .await?;
            // The session's reconnect and editor requests are snapshots, so keep later prompt answers here.
            let mut held = typed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for kind in &refreshed.typed {
                if let Some(secret) = request_secret(&refreshed.request, *kind) {
                    held.retain(|(existing, _)| existing != kind);
                    held.push((*kind, secret.clone()));
                }
            }
            Ok(refreshed)
        })
    }

    fn remember(
        &self,
        saves: Vec<tablepro_core::credentials::SecretSave>,
    ) -> BoxFuture<'static, Vec<(SecretKind, tablepro_core::credentials::SecretError)>> {
        self.keyring.remember(saves)
    }
}

fn request_secret(request: &ConnectRequest, kind: SecretKind) -> Option<&SecretString> {
    let (credentials, ssh) = match &request.target {
        RequestTarget::Network { credentials, ssh, .. } => (credentials, ssh),
        RequestTarget::File(file) => {
            return file
                .key()
                .and_then(FileKey::as_given)
                .filter(|_| kind == SecretKind::DatabasePassword);
        }
    };
    match (kind, credentials, ssh.as_ref().map(|ssh| &ssh.auth)) {
        (SecretKind::DatabasePassword, login, _) => login.secret(),
        (SecretKind::SshPassword, _, Some(SshAuth::Password { password })) => Some(password),
        (SecretKind::SshPassphrase, _, Some(SshAuth::PrivateKey { passphrase, .. })) => passphrase.as_ref(),
        _ => None,
    }
}

fn fill(request: &mut ConnectRequest, typed: &[(SecretKind, SecretString)]) {
    let (credentials, ssh) = match &mut request.target {
        RequestTarget::Network { credentials, ssh, .. } => (credentials, ssh),
        RequestTarget::File(file) => {
            if let Some((_, key)) = typed.iter().find(|(kind, _)| *kind == SecretKind::DatabasePassword) {
                *file = file.clone().with_key(FileKey::given(key.clone()));
            }
            return;
        }
    };
    for (kind, secret) in typed {
        let secret = secret.clone();
        match (kind, &mut *credentials, ssh.as_mut().map(|ssh| &mut ssh.auth)) {
            (SecretKind::DatabasePassword, login, _) => {
                if let Some(slot) = login.secret_mut() {
                    *slot = secret;
                }
            }
            (SecretKind::SshPassword, _, Some(SshAuth::Password { password })) => *password = secret,
            (SecretKind::SshPassphrase, _, Some(SshAuth::PrivateKey { passphrase, .. })) => {
                *passphrase = Some(secret);
            }
            _ => {}
        }
    }
}

// A missing file is no error here: it fails only once it is opened.
async fn file_engine(
    registry: &DriverRegistry,
    tasks: &Tasks,
    path: PathBuf,
) -> Result<Arc<dyn DatabaseDriver>, CoreError> {
    let length = registry.file_header_len();
    let read_path = path.clone();
    let header = tasks
        .spawn_blocking_task(move || read_header(&read_path, length))
        .await
        .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))?
        .map_err(|kind| file_error(&path, kind))?;
    registry
        .file_driver_for(&header, &path)
        .ok_or_else(|| CoreError::failed("ffi.no_file_engine", format!("no engine opens {}", path.display())))
}

fn read_header(path: &Path, length: usize) -> Result<Vec<u8>, std::io::ErrorKind> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.kind()),
    };
    let mut header = Vec::with_capacity(length);
    file.take(u64::try_from(length).unwrap_or(u64::MAX))
        .read_to_end(&mut header)
        .map_err(|error| error.kind())?;
    Ok(header)
}

fn file_error(path: &Path, kind: std::io::ErrorKind) -> CoreError {
    let path = path.to_path_buf();
    CoreError::from(match kind {
        std::io::ErrorKind::PermissionDenied => DriverError::FileAccessDenied { path },
        kind => DriverError::FileIo { path, kind },
    })
}

// Resolves `saved` through `credentials`, in `database` in place of its own when one is named, and logs in. A session
// that arrives after a cancel is closed again.
async fn log_in(
    saved: &SavedConnection,
    database: Option<&str>,
    registry: &DriverRegistry,
    connector: &DriverConnector,
    credentials: &dyn CredentialSource,
    prompter: Option<&Arc<dyn CredentialPrompter>>,
    cancel: CancellationToken,
) -> Result<PendingSession, CoreError> {
    refuse_tunnel_command(saved)?;
    let refreshed = resolve_saved(
        saved,
        registry,
        credentials,
        CredentialInteraction::Unattended,
        CredentialDemand::default(),
    )
    .await?;
    let request = match database.filter(|name| !name.is_empty()) {
        Some(database) => refreshed
            .request
            .in_database(database)
            .ok_or(DriverError::Unsupported {
                feature: UnsupportedFeature::NetworkConnection,
            })?,
        None => refreshed.request,
    };
    let pending = connector
        .establish(request, interaction(prompter), cancel.clone())
        .await?;
    if cancel.is_cancelled() {
        let report = pending.discard().await;
        tracing::debug!(
            ?report,
            "closed a connection that arrived after its connect was cancelled"
        );
        return Err(CoreError::Cancelled);
    }
    Ok(pending)
}

// Whether the login read an encrypted file, so its key is known to be the file's.
fn opened_with_key(registry: &DriverRegistry, saved: &SavedConnection, pending: &PendingSession) -> bool {
    registry
        .get(&saved.driver_id)
        .is_some_and(|driver| driver.capabilities().opens_encrypted_files())
        && !pending
            .established()
            .connection
            .warnings()
            .contains(&ConnectionWarning::EncryptionKeyNotUsed)
}

// Before any secret is read: the dial would reach the host the tunnel stands in front of, or this device's localhost.
fn refuse_tunnel_command(saved: &SavedConnection) -> Result<(), CoreError> {
    match saved.device.tunnel_command {
        Some(_) => Err(CoreError::tunnel_command_unsupported()),
        None => Ok(()),
    }
}

// The store of a row this device never saves: it holds nothing and keeps nothing, so a missing secret is asked for and
// an answer lasts only as long as the session.
struct NothingStored;

#[async_trait::async_trait]
impl SecretVault for NothingStored {
    async fn store(&self, _: Uuid, _: SecretKind, _: &SecretString, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Backend {
            detail: "a shared row keeps no secret on this device".to_owned(),
            service_message: None,
        })
    }

    async fn load(&self, _: Uuid, _: SecretKind) -> Result<SecretLookup, SecretError> {
        Ok(SecretLookup::NotStored)
    }

    async fn relabel(&self, _: Uuid, _: SecretKind, _: &str) -> Result<(), SecretError> {
        Ok(())
    }

    async fn delete_kind(&self, _: Uuid, _: SecretKind) -> Result<(), SecretError> {
        Ok(())
    }

    async fn delete_connection(&self, _: Uuid) -> Result<(), SecretError> {
        Ok(())
    }
}

// The saved secrets resolve before the login unattended, as the app asks for a missing one itself.
fn interaction(prompter: Option<&Arc<dyn CredentialPrompter>>) -> CredentialInteraction {
    prompter.map_or(CredentialInteraction::Unattended, |prompter| {
        CredentialInteraction::Attended(prompter.clone())
    })
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// Most of them save a connection to PostgreSQL or SQLite.
#[cfg(test)]
#[cfg(feature = "engines")]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use secrecy::ExposeSecret;
    use tablepro_core::credentials::{CredentialPrompt, PromptPurpose, PromptReason, PromptReply, SecretItem};
    use tablepro_storage::{AwsTargetKind, SavedSshAuth, SavedSshConfig, TunnelCommand, TunnelCommandMethod};

    use super::*;

    #[derive(Default)]
    struct Vault(Mutex<HashMap<(Uuid, SecretKind), SecretString>>);

    #[async_trait]
    impl SecretVault for Vault {
        async fn store(&self, id: Uuid, kind: SecretKind, secret: &SecretString, _: &str) -> Result<(), SecretError> {
            self.0.lock().unwrap().insert((id, kind), secret.clone());
            Ok(())
        }

        async fn load(&self, id: Uuid, kind: SecretKind) -> Result<SecretLookup, SecretError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(&(id, kind))
                .cloned()
                .map_or(SecretLookup::NotStored, SecretLookup::Found))
        }

        async fn relabel(&self, _: Uuid, _: SecretKind, _: &str) -> Result<(), SecretError> {
            Ok(())
        }

        async fn delete_kind(&self, id: Uuid, kind: SecretKind) -> Result<(), SecretError> {
            self.0.lock().unwrap().remove(&(id, kind));
            Ok(())
        }

        async fn delete_connection(&self, id: Uuid) -> Result<(), SecretError> {
            self.0.lock().unwrap().retain(|(connection, _), _| *connection != id);
            Ok(())
        }
    }

    struct NoItems;

    #[async_trait]
    impl tablepro_account::RefreshTokenVault for NoItems {
        async fn load_refresh_token(&self) -> Result<Option<SecretString>, SecretError> {
            Ok(None)
        }

        async fn store_refresh_token(&self, _: &SecretString) -> Result<(), SecretError> {
            Ok(())
        }

        async fn delete_refresh_token(&self) -> Result<(), SecretError> {
            Ok(())
        }
    }

    impl SecretDeleter for NoItems {
        fn delete_secrets(
            &self,
            _: tablepro_storage::SecretOwner,
        ) -> Result<crate::host::SecretDeletionTag, SecretError> {
            Ok(crate::host::SecretDeletionTag::Deleted)
        }
    }

    #[async_trait]
    impl SecretItems for NoItems {
        async fn load_item(&self, _: SecretItem) -> Result<Option<SecretString>, SecretError> {
            Ok(None)
        }

        async fn store_item(&self, _: SecretItem, _: &SecretString) -> Result<(), SecretError> {
            Ok(())
        }

        async fn delete_item(&self, _: SecretItem) -> Result<(), SecretError> {
            Ok(())
        }
    }

    // A pull moves the connection and its new password lands between the connect's read of the connection and its read
    // of the password: the connect gets no password and asks (core ADR 0114).
    #[tokio::test]
    async fn a_connect_that_read_a_destination_a_pull_then_moved_gets_no_stored_secret() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&storage_paths(dir.path()));
        let mut read = blank(Uuid::new_v4());
        read.host = "db.internal".to_owned();
        store.upsert_blocking(read.clone()).unwrap();
        let inner = Arc::new(Vault::default());
        inner
            .store(
                read.id,
                SecretKind::DatabasePassword,
                &SecretString::from("for db.internal"),
                "",
            )
            .await
            .unwrap();
        let dialed = DialedVault {
            inner: inner.clone(),
            store: store.clone(),
            tasks: runtime::tasks().unwrap(),
            read: read.clone(),
        };

        let before = dialed.load(read.id, SecretKind::DatabasePassword).await.unwrap();
        let mut moved = read.clone();
        moved.host = "db.elsewhere".to_owned();
        store.upsert_blocking(moved).unwrap();
        inner
            .store(
                read.id,
                SecretKind::DatabasePassword,
                &SecretString::from("for db.elsewhere"),
                "",
            )
            .await
            .unwrap();
        let after = dialed.load(read.id, SecretKind::DatabasePassword).await.unwrap();

        assert_eq!(
            before.found().map(|secret| secret.expose_secret().to_owned()),
            Some("for db.internal".to_owned())
        );
        assert!(matches!(after, SecretLookup::NotStored));
    }

    // A pull moves the connection away and back while the connect reads the password: what it read may be the other
    // destination's, so the connect gets none and asks.
    struct MovesAwayAndBack {
        store: ConnectionStore,
        read: SavedConnection,
    }

    #[async_trait]
    impl SecretVault for MovesAwayAndBack {
        async fn store(&self, _: Uuid, _: SecretKind, _: &SecretString, _: &str) -> Result<(), SecretError> {
            Ok(())
        }

        async fn load(&self, _: Uuid, _: SecretKind) -> Result<SecretLookup, SecretError> {
            let mut moved = self.read.clone();
            moved.host = "db.elsewhere".to_owned();
            self.store.upsert_blocking(moved).unwrap();
            self.store.upsert_blocking(self.read.clone()).unwrap();
            Ok(SecretLookup::Found(SecretString::from("for db.elsewhere")))
        }

        async fn relabel(&self, _: Uuid, _: SecretKind, _: &str) -> Result<(), SecretError> {
            Ok(())
        }

        async fn delete_kind(&self, _: Uuid, _: SecretKind) -> Result<(), SecretError> {
            Ok(())
        }

        async fn delete_connection(&self, _: Uuid) -> Result<(), SecretError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_connect_whose_connection_moved_away_and_back_during_the_read_gets_no_stored_secret() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&storage_paths(dir.path()));
        let mut read = blank(Uuid::new_v4());
        read.host = "db.internal".to_owned();
        store.upsert_blocking(read.clone()).unwrap();
        let dialed = DialedVault {
            inner: Arc::new(MovesAwayAndBack {
                store: store.clone(),
                read: read.clone(),
            }),
            store,
            tasks: runtime::tasks().unwrap(),
            read: read.clone(),
        };

        let found = dialed.load(read.id, SecretKind::DatabasePassword).await.unwrap();

        assert!(matches!(found, SecretLookup::NotStored));
    }

    #[tokio::test]
    async fn a_test_of_a_saved_connection_uses_the_settings_the_form_does_not_show() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::build(
            HostConfig {
                client_version: "test".to_owned(),
                storage_dir: Some(dir.path().display().to_string()),
            },
            SystemSecrets {
                vault: Arc::new(Vault::default()),
                deleter: Arc::new(NoItems),
                items: Arc::new(NoItems),
                refresh_tokens: Arc::new(tablepro_account::SingleVault(Arc::new(NoItems))),
                folder_token: None,
                synced: None,
            },
            InstallScope::default(),
            runtime::tasks().unwrap(),
        );
        let mut stored = blank(Uuid::new_v4());
        stored.name = "shop".to_owned();
        stored.driver_id = "postgres".to_owned();
        stored.host = "127.0.0.1".to_owned();
        stored.port = 1;
        stored.database = "shop".to_owned();
        stored.username = "app".to_owned();
        stored.tls = tablepro_core::TlsConfig::disabled();
        // An imported file can carry an option the form has no field for; this one PostgreSQL refuses before dialling.
        stored.options.dns_seed_list = true;
        core.store.as_ref().unwrap().upsert_blocking(stored.clone()).unwrap();
        let typed = || ConnectionSecrets {
            database_password: Some(SecretString::from("typed")),
            ..ConnectionSecrets::default()
        };

        let connect = core
            .connect_saved(
                stored.id.to_string(),
                None,
                typed(),
                ConnectionSecrets::default(),
                None,
                None,
            )
            .await
            .unwrap_err();
        let test = core
            .test_connection(ConnectionRecord::from(&stored), typed(), None, None)
            .await
            .unwrap_err();

        assert_eq!(connect.code(), "config.network_option_unsupported");
        assert_eq!(test.code(), connect.code());
    }

    // A Team Library copy can carry the id of a connection this device saved, as when this device published it: its
    // connect still never reads that connection's password, and nothing of it is saved.
    #[tokio::test]
    async fn a_shared_row_signs_in_only_with_the_secrets_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::default());
        let core = Core::build(
            HostConfig {
                client_version: "test".to_owned(),
                storage_dir: Some(dir.path().display().to_string()),
            },
            SystemSecrets {
                vault: vault.clone(),
                deleter: Arc::new(NoItems),
                items: Arc::new(NoItems),
                refresh_tokens: Arc::new(tablepro_account::SingleVault(Arc::new(NoItems))),
                folder_token: None,
                synced: None,
            },
            InstallScope::default(),
            runtime::tasks().unwrap(),
        );
        let mut row = blank(Uuid::new_v4());
        row.name = "shop".to_owned();
        row.driver_id = "postgres".to_owned();
        row.host = "127.0.0.1".to_owned();
        row.port = 1;
        row.database = "shop".to_owned();
        row.username = "app".to_owned();
        row.tls = tablepro_core::TlsConfig::disabled();
        vault
            .store(
                row.id,
                SecretKind::DatabasePassword,
                &SecretString::from("saved here"),
                "label",
            )
            .await
            .unwrap();
        let connect = |secrets| core.connect_shared_row(LibraryConnectionRecord::from(&row), None, secrets, None, None);

        let untyped = connect(ConnectionSecrets::default()).await.unwrap_err();
        let typed = connect(ConnectionSecrets {
            database_password: Some(SecretString::from("the team's")),
            ..ConnectionSecrets::default()
        })
        .await
        .unwrap_err();

        assert_eq!(untyped.code(), "keyring.secret_not_stored");
        // Nothing listens on port 1, so the typed connect ends at the dial, past its secrets.
        assert_eq!(typed.code(), "transport.refused");
        assert!(
            core.store
                .as_ref()
                .unwrap()
                .list_blocking()
                .unwrap()
                .connections
                .is_empty()
        );
    }

    fn tunnel_command(method: TunnelCommandMethod) -> TunnelCommand {
        TunnelCommand {
            method,
            command: String::new(),
            executable_path: String::new(),
            kubernetes_namespace: "db".to_owned(),
            kubernetes_resource: "svc/postgres".to_owned(),
            kubernetes_context: String::new(),
            aws_target_kind: AwsTargetKind::Tag,
            aws_target: String::new(),
            aws_tag_key: "Name".to_owned(),
            aws_tag_value: "bastion".to_owned(),
            aws_profile: String::new(),
            aws_region: String::new(),
            unknown: Default::default(),
        }
    }

    // 0126: the core has no tunnel command transport, so every connect of such a row fails before a secret is read.
    #[tokio::test]
    async fn a_connection_through_a_tunnel_command_is_refused_before_it_reads_a_secret_or_dials() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::build(
            HostConfig {
                client_version: "test".to_owned(),
                storage_dir: Some(dir.path().display().to_string()),
            },
            SystemSecrets {
                vault: Arc::new(Vault::default()),
                deleter: Arc::new(NoItems),
                items: Arc::new(NoItems),
                refresh_tokens: Arc::new(tablepro_account::SingleVault(Arc::new(NoItems))),
                folder_token: None,
                synced: None,
            },
            InstallScope::default(),
            runtime::tasks().unwrap(),
        );
        let mut kubectl = blank(Uuid::new_v4());
        kubectl.name = "cluster".to_owned();
        kubectl.driver_id = "postgres".to_owned();
        kubectl.host = "localhost".to_owned();
        kubectl.port = 1;
        kubectl.username = "app".to_owned();
        kubectl.tls = tablepro_core::TlsConfig::disabled();
        let mut ssm = kubectl.clone();
        ssm.id = Uuid::new_v4();
        ssm.host = "127.0.0.1".to_owned();
        kubectl.device.tunnel_command = Some(tunnel_command(TunnelCommandMethod::Kubectl));
        ssm.device.tunnel_command = Some(tunnel_command(TunnelCommandMethod::AwsSsm));
        core.store.as_ref().unwrap().upsert_blocking(ssm.clone()).unwrap();
        let mut direct = ssm.clone();
        direct.device.tunnel_command = None;

        let shared = core
            .connect_shared_row(
                LibraryConnectionRecord::from(&kubectl),
                None,
                ConnectionSecrets::default(),
                None,
                None,
            )
            .await
            .unwrap_err();
        let saved = core
            .connect_saved(
                ssm.id.to_string(),
                None,
                ConnectionSecrets::default(),
                ConnectionSecrets::default(),
                None,
                None,
            )
            .await
            .unwrap_err();
        let tested = core
            .test_connection(ConnectionRecord::from(&ssm), ConnectionSecrets::default(), None, None)
            .await
            .unwrap_err();
        let shared_test = core
            .test_shared_row(
                LibraryConnectionRecord::from(&kubectl),
                ConnectionSecrets::default(),
                None,
                None,
            )
            .await
            .unwrap_err();
        let without = core
            .connect_shared_row(
                LibraryConnectionRecord::from(&direct),
                None,
                ConnectionSecrets::default(),
                None,
                None,
            )
            .await
            .unwrap_err();

        for refused in [shared, saved, tested, shared_test] {
            assert_eq!(refused.code(), "transport.tunnel_command_unsupported");
        }
        assert_eq!(without.code(), "keyring.secret_not_stored");
    }

    #[tokio::test]
    async fn a_secret_a_connect_proved_is_kept_only_while_nothing_was_saved_since() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&storage_paths(dir.path()));
        let vault: Arc<dyn SecretVault> = Arc::new(Vault::default());
        let writes = LibraryWrites::default();
        let tasks = runtime::tasks().unwrap();
        let mut proved = blank(Uuid::new_v4());
        proved.driver_id = "postgres".to_owned();
        proved.host = "localhost".to_owned();
        proved.port = 5432;
        proved.username = "app".to_owned();
        proved.ssh = Some(SavedSshConfig {
            host: "staging-bastion".to_owned(),
            port: None,
            username: None,
            jump_hosts: Vec::new(),
            auth: SavedSshAuth::Agent,
            enabled: true,
            kept_key_path: None,
            agent_socket: None,
            totp: Default::default(),
            remote_file: Default::default(),
            unknown: Default::default(),
        });
        let typed = || vec![(SecretKind::DatabasePassword, SecretString::from("typed"))];
        let held = |vault: Arc<dyn SecretVault>, id| async move {
            vault
                .load(id, SecretKind::DatabasePassword)
                .await
                .unwrap()
                .found()
                .map(|secret| secret.expose_secret().to_owned())
        };

        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), false).await;
        let deleted = held(vault.clone(), proved.id).await;
        let mut renamed = proved.clone();
        renamed.name = "renamed".to_owned();
        store.upsert_blocking(renamed.clone()).unwrap();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), false).await;
        let kept = held(vault.clone(), proved.id).await;
        vault.delete_connection(proved.id).await.unwrap();
        let mut moved = renamed.clone();
        moved.ssh.as_mut().unwrap().host = "prod-bastion".to_owned();
        store.upsert_blocking(moved).unwrap();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), false).await;
        let after_move = held(vault.clone(), proved.id).await;
        store.upsert_blocking(renamed).unwrap();
        vault
            .store(
                proved.id,
                SecretKind::DatabasePassword,
                &SecretString::from("saved since"),
                "label",
            )
            .await
            .unwrap();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), false).await;
        let after_save = held(vault.clone(), proved.id).await;

        assert_eq!(deleted, None);
        assert_eq!(kept.as_deref(), Some("typed"));
        assert_eq!(after_move, None);
        assert_eq!(after_save.as_deref(), Some("saved since"));
    }

    // The app asks for a token again once the server refused the stored one, so the one that logged in replaces it.
    #[tokio::test]
    async fn a_token_a_connect_proved_replaces_the_stored_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&storage_paths(dir.path()));
        let vault: Arc<dyn SecretVault> = Arc::new(Vault::default());
        let tasks = runtime::tasks().unwrap();
        let writes = LibraryWrites::default();
        for (mode, expected) in [
            (tablepro_core::AuthMode::EntraToken, "typed"),
            (tablepro_core::AuthMode::Password, "stored"),
        ] {
            let mut saved = blank(Uuid::new_v4());
            saved.driver_id = "mssql".to_owned();
            saved.host = "db.internal".to_owned();
            saved.set_login_mode(mode);
            store.upsert_blocking(saved.clone()).unwrap();
            for kind in [SecretKind::DatabasePassword, SecretKind::SshPassword] {
                vault
                    .store(saved.id, kind, &SecretString::from("stored"), "label")
                    .await
                    .unwrap();
            }
            let typed = [SecretKind::DatabasePassword, SecretKind::SshPassword]
                .map(|kind| (kind, SecretString::from("typed")))
                .to_vec();

            keep_proved_secrets(&store, &vault, &writes, &tasks, &saved, typed, false).await;

            let held = |kind| {
                let vault = vault.clone();
                async move { vault.load(saved.id, kind).await.unwrap().found().unwrap() }
            };
            assert_eq!(
                held(SecretKind::DatabasePassword).await.expose_secret(),
                expected,
                "{mode:?}"
            );
            assert_eq!(
                held(SecretKind::SshPassword).await.expose_secret(),
                "stored",
                "{mode:?}"
            );
        }
    }

    // A key replaces a stored one, so a connect that ends after its file became a server must not reach that rule.
    #[tokio::test]
    async fn a_file_s_key_is_not_kept_for_the_server_its_connection_became() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&storage_paths(dir.path()));
        let vault: Arc<dyn SecretVault> = Arc::new(Vault::default());
        let writes = LibraryWrites::default();
        let tasks = runtime::tasks().unwrap();
        let library = ConnectionLibrary::new(
            store.clone(),
            vault.clone(),
            Arc::new(NoItems),
            tasks.clone(),
            writes.clone(),
        );
        let mut file = blank(Uuid::new_v4());
        file.name = "notes".to_owned();
        file.driver_id = "sqlite".to_owned();
        file.database = "/data/notes.db".to_owned();
        store.upsert_blocking(file.clone()).unwrap();
        let mut server = ConnectionRecord::from(&file);
        server.driver_id = "postgres".to_owned();
        server.host = "db.internal".to_owned();
        server.port = 5432;
        server.database = "shop".to_owned();
        let key = || vec![(SecretKind::DatabasePassword, SecretString::from("key"))];
        let held = || async {
            let found = vault.load(file.id, SecretKind::DatabasePassword).await.unwrap().found();
            found.map(|secret| secret.expose_secret().to_owned())
        };

        keep_proved_secrets(&store, &vault, &writes, &tasks, &file, key(), true).await;
        let as_file = held().await;
        library
            .save(server.clone(), ConnectionSecrets::default())
            .await
            .unwrap();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &file, key(), true).await;
        let as_server = held().await;
        let password = ConnectionSecrets {
            database_password: Some(SecretString::from("password")),
            ..ConnectionSecrets::default()
        };
        library.save(server, password).await.unwrap();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &file, key(), true).await;

        assert_eq!(as_file.as_deref(), Some("key"));
        assert_eq!(as_server, None);
        assert_eq!(held().await.as_deref(), Some("password"));
    }

    struct Answer {
        value: &'static str,
        asked: Mutex<Vec<CredentialPrompt>>,
    }

    impl CredentialPrompter for Answer {
        fn prompt(&self, prompt: CredentialPrompt) -> BoxFuture<'static, PromptReply> {
            self.asked.lock().unwrap().push(prompt);
            let value = self.value;
            Box::pin(async move {
                PromptReply::Submitted {
                    values: vec![SecretString::from(value)],
                    remember: false,
                }
            })
        }
    }

    fn saved(kind: SecretKind) -> SavedConnection {
        let mut saved = blank(Uuid::new_v4());
        saved.driver_id = "postgres".to_owned();
        saved.host = "db.internal".to_owned();
        saved.port = 5432;
        saved.database = "shop".to_owned();
        saved.username = "app".to_owned();
        saved.ssh = Some(SavedSshConfig {
            host: "bastion.internal".to_owned(),
            port: Some(22),
            username: Some("deploy".to_owned()),
            jump_hosts: Vec::new(),
            auth: match kind {
                SecretKind::SshPassphrase => SavedSshAuth::PrivateKey {
                    path: Some(PathBuf::from("/keys/id_ed25519")),
                    has_passphrase: true,
                },
                _ => SavedSshAuth::Password,
            },
            enabled: true,
            kept_key_path: None,
            agent_socket: None,
            totp: Default::default(),
            remote_file: Default::default(),
            unknown: Default::default(),
        });
        saved
    }

    fn secrets(value: &str) -> ConnectionSecrets {
        ConnectionSecrets {
            database_password: Some(SecretString::from(value)),
            ssh_password: Some(SecretString::from(value)),
            ssh_passphrase: Some(SecretString::from(value)),
        }
    }

    fn value(request: &ConnectRequest, kind: SecretKind) -> &str {
        let RequestTarget::Network {
            credentials: tablepro_core::Credentials::Password { password, .. },
            ssh: Some(ssh),
            ..
        } = &request.target
        else {
            panic!("expected a password connection through SSH");
        };
        match (kind, &ssh.auth) {
            (SecretKind::DatabasePassword, _) => password.expose_secret(),
            (SecretKind::SshPassword, SshAuth::Password { password }) => password.expose_secret(),
            (
                SecretKind::SshPassphrase,
                SshAuth::PrivateKey {
                    passphrase: Some(passphrase),
                    ..
                },
            ) => passphrase.expose_secret(),
            _ => panic!("secret kind does not match the SSH method"),
        }
    }

    #[tokio::test]
    async fn explicitly_empty_form_secrets_survive_initial_resolution_and_reconnect() {
        for kind in SecretKind::ALL {
            let saved = saved(kind);
            let vault = Arc::new(Vault::default());
            vault
                .store(saved.id, kind, &SecretString::from("stored before"), "saved")
                .await
                .unwrap();
            let credentials = Prefilled::new(&saved, vault, secrets(""));
            let first = resolve_saved(
                &saved,
                &drivers::registry(),
                &credentials,
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await
            .unwrap();
            assert_eq!(value(&first.request, kind), "");

            let reconnect = credentials
                .refresh(
                    first.request.for_reconnect(),
                    CredentialInteraction::Unattended,
                    CredentialDemand::default(),
                )
                .await
                .unwrap();
            assert_eq!(value(&reconnect.request, kind), "");
        }
    }

    #[tokio::test]
    async fn a_reentered_secret_replaces_the_form_value_in_later_refreshes() {
        for kind in SecretKind::ALL {
            for replacement in ["corrected", ""] {
                let saved = saved(kind);
                let credentials = Prefilled::new(&saved, Arc::new(Vault::default()), secrets("original"));
                let first = resolve_saved(
                    &saved,
                    &drivers::registry(),
                    &credentials,
                    CredentialInteraction::Unattended,
                    CredentialDemand::default(),
                )
                .await
                .unwrap();
                assert_eq!(value(&first.request, kind), "original");
                let answer = Arc::new(Answer {
                    value: replacement,
                    asked: Mutex::new(Vec::new()),
                });

                let corrected = credentials
                    .refresh(
                        first.request.for_reconnect(),
                        CredentialInteraction::Attended(answer.clone()),
                        CredentialDemand::reenter(kind),
                    )
                    .await
                    .unwrap();
                assert_eq!(value(&corrected.request, kind), replacement);
                assert_eq!(corrected.typed, [kind]);
                assert!(corrected.remember.is_empty());
                {
                    let asked = answer.asked.lock().unwrap();
                    assert_eq!(asked.len(), 1);
                    assert!(matches!(
                        asked[0].purpose,
                        PromptPurpose::DatabasePassword {
                            reason: PromptReason::Rejected
                        } | PromptPurpose::SshPassword {
                            reason: PromptReason::Rejected
                        } | PromptPurpose::SshPassphrase {
                            reason: PromptReason::Rejected,
                            ..
                        }
                    ));
                }

                let reconnect = credentials
                    .refresh(
                        first.request.for_reconnect(),
                        CredentialInteraction::Unattended,
                        CredentialDemand::default(),
                    )
                    .await
                    .unwrap();
                assert_eq!(value(&reconnect.request, kind), replacement);
                assert_eq!(answer.asked.lock().unwrap().len(), 1);
            }
        }
    }
}
