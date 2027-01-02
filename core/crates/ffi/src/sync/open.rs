// Opening sync: the host's services under the engine's traits, then the core's `SyncHost` over them.

use std::sync::Arc;

use tablepro_records::Kind;
use tablepro_session::runtime::Tasks;
use tablepro_storage::{ConnectionStore, QueryHistory, SavedQueryDatabase};
use tablepro_sync::SyncError;
use tablepro_sync::api::{self as sync, DeviceSecrets, StateFiles, TransportError};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_host::engines::{ServiceLink, service_link, session_of};
use tablepro_sync_host::team_library::TeamLibraryHost;
use tablepro_sync_host::{HostAccount, HostConfig, Platform, SyncHost};

use super::cloudkit::{CloudKitBridge, CloudKitTransport};
use super::deleted_secrets::DeletedSecrets;
use super::events::{Signals, forward};
use super::host::{HostDeviceStore, HostDeviceStoreBridge, HostSettings, HostSettingsBridge};
use super::legacy::{HostLegacyMirror, LegacyMirrorBridge};
use super::profile_handover::ProfileHandover;
use super::secrets::{HostSyncedSecrets, core_secrets};
use super::service::{SyncConfig, SyncListener, SyncPlatformTag, SyncService};
use super::service_records::categories_arg;
use crate::account::AccountService;
use crate::core_handle::Core;
use crate::error::CoreError;
use crate::install_scope::InstallScope;
use crate::runtime::on_runtime;

// What `SyncService::open` runs over, the host's services already under the engine's traits.
pub(crate) struct OpenParts {
    pub(crate) config: SyncConfig,
    pub(crate) account: Option<Arc<AccountService>>,
    // This Core's state files; None on a Core opened without storage.
    pub(crate) files: Option<Arc<dyn StateFiles>>,
    pub(crate) connections: Option<tablepro_storage::ConnectionStore>,
    pub(crate) cloudkit: Option<Arc<dyn sync::CloudKitTransport>>,
    pub(crate) settings: Option<Arc<dyn sync::HostSettings>>,
    pub(crate) device_store: Option<Arc<dyn sync::HostDeviceStore>>,
    pub(crate) legacy_mirror: Option<Arc<dyn sync::LegacyMirror>>,
    // This Core's connection library; None on a Core opened without storage.
    pub(crate) library: Option<ConnectionStore>,
    // This Core's query history and saved queries' store; each None on a Core opened without storage or when it could
    // not open, and either syncs without the other.
    pub(crate) history: Option<QueryHistory>,
    pub(crate) saved_queries: Option<SavedQueryDatabase>,
    // The sign-in's `/v2/sync` link, or why there is none.
    pub(crate) link: Result<ServiceLink, SyncError>,
    // The sign-in's session as sync opened, read before the link, which a later start must still be.
    pub(crate) session: Option<String>,
    pub(crate) listener: Arc<dyn SyncListener>,
    pub(crate) team_library: Option<TeamLibraryHost>,
    // The device's secrets as TablePro Sync seals them; None on a Core opened without storage.
    pub(crate) secrets: Option<Arc<dyn DeviceSecrets>>,
    // Where the Core keeps the profiles' secrets itself, which then hands a pulled profile deletion over (0111).
    pub(crate) handover: Option<ProfileHandover>,
    // None on a Core opened without storage.
    pub(crate) deleted_secrets: Option<DeletedSecrets>,
}

#[uniffi::export]
impl Core {
    // The engine keeps its state files in this Core's folders and syncs this Core's stores, so it opens on the Core that
    // holds them. `account` may come from another Core; with none, as for iCloud alone, TablePro Sync is unavailable and
    // iCloud runs (core ADR 0054, Providers). TablePro Sync stays bound to the sign-in the account holds at open, so
    // after a sign-in, a sign-out or a switch the app opens it again. The Apple apps pass their CloudKit transport and device store, and the
    // Mac its legacy mirror while the previous stable runs the Swift engine. Windows passes none: the core reaches
    // Credential Manager itself. `synced_secrets` keeps the secrets of synced records that `HostSecrets` does not
    // reach, as the Mac's profiles' secrets; with none, the Core's own store keeps them where it has one (Windows,
    // ADR 0088), else only the connections' secrets this Core keeps sync. Async, since opening a state file reads its
    // anchor from the device store.
    #[expect(
        clippy::too_many_arguments,
        reason = "a UniFFI record cannot carry callback interfaces, so each host service is its own argument"
    )]
    pub async fn open_sync(
        &self,
        config: SyncConfig,
        account: Option<Arc<AccountService>>,
        cloudkit: Option<Arc<dyn CloudKitTransport>>,
        settings: Option<Arc<dyn HostSettings>>,
        device_store: Option<Box<dyn HostDeviceStore>>,
        legacy_mirror: Option<Box<dyn HostLegacyMirror>>,
        synced_secrets: Option<Box<dyn HostSyncedSecrets>>,
        listener: Box<dyn SyncListener>,
    ) -> Result<Arc<SyncService>, CoreError> {
        let tasks = self.tasks.clone();
        let kind = match config.platform {
            SyncPlatformTag::Macos => Kind::MacosSettings,
            SyncPlatformTag::Ios => Kind::IosSettings,
            SyncPlatformTag::Linux => Kind::LinuxSettings,
            SyncPlatformTag::Windows => Kind::WindowsSettings,
        };
        let device_store = device_store
            .map(|host| {
                Arc::new(HostDeviceStoreBridge::new(Arc::from(host), tasks.clone())) as Arc<dyn sync::HostDeviceStore>
            })
            .or_else(|| own_device_store(&self.install, &tasks));
        let files = match (&self.paths, &device_store) {
            (Some(paths), Some(store)) => {
                Some(Arc::new(SqliteStateFiles::new(paths, Arc::clone(store))) as Arc<dyn StateFiles>)
            }
            _ => None,
        };
        let team_library = self
            .paths
            .clone()
            .zip(account.clone())
            .map(|(paths, account)| TeamLibraryHost {
                paths,
                account: host_account(&account),
            });
        let handover = match (&synced_secrets, self.synced_secrets(), self.store.clone()) {
            (None, Some(own), Some(store)) => Some(ProfileHandover::new(
                self.vault(),
                store,
                self.writes(),
                own,
                tasks.clone(),
            )),
            _ => None,
        };
        let deleted_secrets = self.store.clone().map(|store| DeletedSecrets {
            store,
            writes: self.writes(),
            deleter: self.deleter(),
            tasks: tasks.clone(),
        });
        let synced_secrets = chosen_synced_secrets(synced_secrets, self.synced_secrets());
        let secrets = self.store.clone().map(|store| {
            Arc::new(core_secrets(
                self.vault(),
                store,
                self.writes(),
                synced_secrets,
                tasks.clone(),
            )) as Arc<dyn DeviceSecrets>
        });
        let mut parts = OpenParts {
            config,
            account,
            files,
            connections: self.store.clone(),
            cloudkit: cloudkit.map(|host| Arc::new(CloudKitBridge(host)) as Arc<dyn sync::CloudKitTransport>),
            settings: settings.map(|host| Arc::new(HostSettingsBridge { host, kind }) as Arc<dyn sync::HostSettings>),
            device_store,
            legacy_mirror: legacy_mirror.map(|host| {
                Arc::new(LegacyMirrorBridge {
                    host: Arc::from(host),
                    tasks: tasks.clone(),
                }) as Arc<dyn sync::LegacyMirror>
            }),
            library: self.connection_store().ok(),
            history: self.synced_history().await,
            saved_queries: self.synced_saved_queries().await,
            link: Err(TransportError::SignedOut.into()),
            session: None,
            listener: Arc::from(listener),
            team_library,
            secrets,
            handover,
            deleted_secrets,
        };
        let opener = tasks.clone();
        on_runtime(&opener, async move {
            parts.session = parts
                .account
                .as_deref()
                .and_then(|service| session_of(&service.account));
            parts.link = service_link(parts.account.as_deref().map(|service| &service.account)).await;
            Ok(SyncService::open(tasks, parts).await)
        })
        .await
    }
}

impl Core {
    // The store every caller of `history` shares, so its writes reach the engines' journals.
    async fn synced_history(&self) -> Option<QueryHistory> {
        self.paths.as_ref()?;
        match self.history().await {
            Ok(store) => Some(store.history.clone()),
            Err(error) => {
                tracing::warn!(code = error.code(), "the history does not sync: it did not open");
                None
            }
        }
    }

    // As `synced_history`. An iOS app opens sync in the background, when the history's file may still be locked.
    pub(super) async fn synced_saved_queries(&self) -> Option<SavedQueryDatabase> {
        self.paths.as_ref()?;
        match self.saved_query_database().await {
            Ok(store) => Some(store.database.clone()),
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    "saved queries do not sync: their store did not open"
                );
                None
            }
        }
    }
}

// The app's store when it passes one, else the Core's.
fn chosen_synced_secrets(
    app: Option<Box<dyn HostSyncedSecrets>>,
    own: Option<Arc<dyn HostSyncedSecrets>>,
) -> Option<Arc<dyn HostSyncedSecrets>> {
    app.map(Arc::from).or(own)
}

// Windows keeps its device items in Credential Manager; another platform's app passes its own store or has none.
#[cfg(windows)]
fn own_device_store(install: &InstallScope, tasks: &Tasks) -> Option<Arc<dyn sync::HostDeviceStore>> {
    let manager =
        crate::credential_manager::CredentialManager::new(crate::credential_manager::PREFIX, install, tasks.clone());
    Some(Arc::new(crate::credential_manager::DeviceItems(Arc::new(manager))))
}

#[cfg(not(windows))]
fn own_device_store(_: &InstallScope, _: &Tasks) -> Option<Arc<dyn sync::HostDeviceStore>> {
    None
}

// The account with the service that keeps its status current while the engines check their sign-in against it.
fn host_account(service: &Arc<AccountService>) -> HostAccount {
    HostAccount {
        account: service.account.clone(),
        handle: Some(Arc::clone(service) as Arc<dyn Send + Sync>),
    }
}

impl SyncConfig {
    fn host(&self) -> HostConfig {
        HostConfig {
            platform: match self.platform {
                SyncPlatformTag::Macos => Platform::Macos,
                SyncPlatformTag::Ios => Platform::Ios,
                SyncPlatformTag::Linux => Platform::Linux,
                SyncPlatformTag::Windows => Platform::Windows,
            },
            provider: self.provider.into(),
            icloud_account: self.icloud_account.clone(),
            service_account: self.service_account.clone(),
            route_publisher: self.route_publisher.clone(),
        }
    }
}

impl SyncService {
    // On the runtime. An engine that cannot start keeps why, which its calls answer; the others run.
    pub(crate) async fn open(tasks: Tasks, parts: OpenParts) -> Arc<Self> {
        let signals = Arc::new(Signals::default());
        let forwarding = forward(Arc::clone(&signals), parts.listener, &tasks);
        // The store keeps the profile deletions from before the engines start.
        let handing_over = parts.handover.map(ProfileHandover::start);
        let deleting = parts.deleted_secrets.map(DeletedSecrets::start);
        let host = SyncHost::open(
            tasks.clone(),
            tablepro_sync_host::OpenParts {
                config: parts.config.host(),
                categories: categories_arg(&parts.config.categories),
                account: parts.account.as_ref().map(host_account),
                files: parts.files,
                connections: parts.connections,
                cloudkit: parts.cloudkit,
                settings: parts.settings,
                device_store: parts.device_store,
                legacy_mirror: parts.legacy_mirror,
                library: parts.library,
                history: parts.history,
                saved_queries: parts.saved_queries,
                link: parts.link,
                session: parts.session,
                events: signals,
                team_library: parts.team_library,
                secrets: parts.secrets,
                kept: Some(Box::new((forwarding, handing_over, deleting))),
            },
        )
        .await;
        Arc::new(Self {
            tasks,
            config: parts.config,
            host,
        })
    }
}

#[cfg(test)]
mod synced_secrets_tests {
    use std::sync::Arc;

    use secrecy::SecretString;

    use super::chosen_synced_secrets;
    use crate::host::HostSecretError;
    use crate::sync::{HostSyncedSecrets, SyncedSecretParentTag, SyncedSecretRef};

    struct Named(&'static str);

    impl HostSyncedSecrets for Named {
        fn kinds(&self, _: SyncedSecretParentTag) -> Vec<String> {
            vec![self.0.to_owned()]
        }

        fn load(&self, _: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError> {
            Ok(None)
        }

        fn store(&self, _: SyncedSecretRef, _: SecretString) -> Result<(), HostSecretError> {
            Ok(())
        }

        fn delete(&self, _: SyncedSecretRef) -> Result<(), HostSecretError> {
            Ok(())
        }

        fn writes(&self, _: SyncedSecretRef) -> Result<Option<u64>, HostSecretError> {
            Ok(None)
        }
    }

    fn named(chosen: Option<Arc<dyn HostSyncedSecrets>>) -> Option<Vec<String>> {
        chosen.map(|store| store.kinds(SyncedSecretParentTag::SshProfile))
    }

    #[test]
    fn the_app_s_store_wins_and_the_core_s_keeps_the_secrets_when_the_app_passes_none() {
        let own = || Some(Arc::new(Named("core")) as Arc<dyn HostSyncedSecrets>);

        assert_eq!(
            named(chosen_synced_secrets(Some(Box::new(Named("app"))), own())),
            Some(vec!["app".to_owned()])
        );
        assert_eq!(named(chosen_synced_secrets(None, own())), Some(vec!["core".to_owned()]));
        assert_eq!(named(chosen_synced_secrets(None, None)), None);
    }
}
