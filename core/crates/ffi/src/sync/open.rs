// Opening sync: the host's services under the engine's traits, then each engine the app's choices let run.

use std::sync::Arc;

use tablepro_records::Kind;
use tablepro_session::runtime::Tasks;
use tablepro_storage::{ChangeJournal, ConnectionStore, QueryHistory, SavedQueryDatabase};
use tablepro_sync::SyncError;
use tablepro_sync::adapters::library::{DriverNames, StoreStanding};
use tablepro_sync::adapters::settings::ConnectionStanding;
use tablepro_sync::adapters::store_journal::{Listening, StoreJournal};
use tablepro_sync::api::control::SyncCategories;
use tablepro_sync::api::{self as sync, DeviceSecrets, StateFiles, TransportError};
use tablepro_sync::cloudkit::LegacyMarks;
use tablepro_sync::engine::{JournalObserver, SystemClock};
use tablepro_sync::service::ServiceMode;
use tablepro_sync::state::SqliteStateFiles;

use super::cloudkit::{CloudKitBridge, CloudKitTransport};
use super::engines::{
    Hosts, IcloudEngine, Restart, ServiceEngine, ServiceLink, ServiceSlot, WaitingStart, identity_of, service_link,
};
use super::events::{Signals, forward};
use super::host::{HostDeviceStore, HostDeviceStoreBridge, HostSettings, HostSettingsBridge};
use super::legacy::{HostLegacyMirror, LegacyMirrorBridge};
use super::moves::{PolicyFenced, allowed, hold_to_policy, settle_open_move};
use super::profile_handover::ProfileHandover;
use super::secrets::{CoreSecrets, HostSyncedSecrets};
use super::service::{SyncConfig, SyncListener, SyncPlatformTag, SyncService};
use super::service_records::categories_arg;
use super::team_library::TeamLibraryHost;
use crate::account::{AccountService, SyncProviderTag};
use crate::core_handle::Core;
use crate::error::CoreError;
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
            .or_else(|| own_device_store(&tasks));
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
            .map(|(paths, account)| TeamLibraryHost { paths, account });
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
        let synced_secrets = chosen_synced_secrets(synced_secrets, self.synced_secrets());
        let secrets = self.store.clone().map(|store| {
            Arc::new(CoreSecrets::new(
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
        };
        let opener = tasks.clone();
        on_runtime(&opener, async move {
            parts.session = parts.account.as_deref().and_then(Restart::session_of);
            parts.link = service_link(parts.account.as_deref()).await;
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
    async fn synced_saved_queries(&self) -> Option<SavedQueryDatabase> {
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

// The Apple apps keep a connection's engine as the Mac's `DatabaseType` names it, Linux and Windows as the core's
// driver id.
pub(crate) fn driver_names(platform: SyncPlatformTag) -> DriverNames {
    match platform {
        SyncPlatformTag::Macos | SyncPlatformTag::Ios => DriverNames::Mac,
        SyncPlatformTag::Linux | SyncPlatformTag::Windows => DriverNames::Core,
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
fn own_device_store(tasks: &Tasks) -> Option<Arc<dyn sync::HostDeviceStore>> {
    let manager = crate::credential_manager::CredentialManager::new(crate::credential_manager::PREFIX, tasks.clone());
    Some(Arc::new(crate::credential_manager::DeviceItems(Arc::new(manager))))
}

#[cfg(not(windows))]
fn own_device_store(_: &Tasks) -> Option<Arc<dyn sync::HostDeviceStore>> {
    None
}

impl OpenParts {
    fn fence_cloudkit(&mut self) {
        self.cloudkit = self.cloudkit.take().map(|inner| {
            Arc::new(PolicyFenced {
                inner,
                account: self.account.clone(),
                platform: self.config.platform,
            }) as Arc<dyn sync::CloudKitTransport>
        });
    }

    // The host's services and this Core's stores, which both engines share; the stores' writes reach the engines that
    // listen from now on.
    // A provider the values no longer allow carries no personal data from the start (0055, Leaving a provider).
    fn service_mode(&self) -> ServiceMode {
        let personal = self.config.provider == SyncProviderTag::TableproSync
            && allowed(
                self.account.as_deref(),
                self.config.platform,
                SyncProviderTag::TableproSync,
            );
        if personal {
            ServiceMode::Personal
        } else {
            ServiceMode::TeamsOnly
        }
    }

    fn hosts(&mut self, events: Arc<Signals>) -> Result<Hosts, SyncError> {
        let Some(files) = self.files.take() else {
            return Err(SyncError::NotAllowed {
                what: "sync on a Core opened without storage",
            });
        };
        let Some(device_store) = self.device_store.take() else {
            return Err(SyncError::NotAllowed {
                what: "sync without a device store",
            });
        };
        let store_journal = StoreJournal::new();
        if let Some(history) = &self.history {
            history.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
        }
        if let Some(saved) = &self.saved_queries {
            saved.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
        }
        if let Some(store) = &self.library {
            store.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
        }
        let standing = self
            .library
            .clone()
            .map(|store| Arc::new(StoreStanding(store)) as Arc<dyn ConnectionStanding>);
        Ok(Hosts {
            files,
            device_store,
            settings: self.settings.take(),
            events,
            library: self.library.take(),
            names: driver_names(self.config.platform),
            publisher: self
                .config
                .route_publisher
                .as_deref()
                .and_then(|text| uuid::Uuid::parse_str(text).ok()),
            history: self.history.take(),
            saved_queries: self.saved_queries.take(),
            standing,
            store_journal,
            team_library: self.team_library.take(),
            secrets: self.secrets.take(),
        })
    }
}

// The previous stable marks every write whatever its provider, so with no iCloud engine to carry the marks they go on
// their own (0054, Downgrade mirror). The core stores' writes mark it too, as the app's own stores' do, each deletion
// of an owned record with the connection the last iCloud file's base names.
fn marks_alone(
    tasks: &Tasks,
    mirror: Option<Arc<dyn sync::LegacyMirror>>,
    hosts: &Result<Hosts, SyncError>,
    files: Option<Arc<dyn StateFiles>>,
    icloud_account: Option<String>,
) -> (Option<Arc<LegacyMarks>>, Option<Listening>) {
    let Some(mirror) = mirror else {
        return (None, None);
    };
    let marks = Arc::new(LegacyMarks::new(mirror, Arc::new(SystemClock)));
    let hear = hosts
        .as_ref()
        .ok()
        .and_then(|hosts| hosts.listen(Arc::clone(&marks) as Arc<dyn JournalObserver>));
    match (files, icloud_account) {
        (Some(files), Some(account)) => {
            let marks = Arc::clone(&marks);
            drop(tasks.spawn_task(async move {
                let state = files
                    .open(tablepro_sync::api::state::StateIdentity::ICloud {
                        user_record_name: account,
                    })
                    .await
                    .ok();
                if let Err(error) = marks.owners_from(state.as_deref()).await {
                    tracing::warn!(code = error.code(), "the downgrade marks read no owners");
                }
            }));
        }
        _ => marks.no_owners(),
    }
    (Some(marks), hear)
}

// The service engine's first start, with what it ran over for the slot to start it again under the same sign-in.
async fn first_start(
    link: Result<ServiceLink, SyncError>,
    hosts: &Result<Hosts, SyncError>,
    categories: Result<SyncCategories, SyncError>,
    mode: ServiceMode,
    last: Option<tablepro_sync::api::state::StateIdentity>,
) -> (Result<ServiceEngine, SyncError>, Option<WaitingStart>) {
    match (link, hosts, categories) {
        (Ok(link), Ok(hosts), Ok(categories)) => {
            let waiting = WaitingStart {
                hosts: hosts.clone(),
                link: link.clone(),
                mode,
                last: last.clone(),
            };
            (
                ServiceEngine::start(hosts, link, categories, mode, last).await,
                Some(waiting),
            )
        }
        (Err(error), ..) | (_, _, Err(error)) => (Err(error), None),
        (_, Err(error), _) => (Err(error.clone()), None),
    }
}

impl SyncService {
    // On the runtime. An engine that cannot start keeps why, which its calls answer; the others run.
    pub(crate) async fn open(tasks: Tasks, mut parts: OpenParts) -> Arc<Self> {
        parts.fence_cloudkit();
        let (cloudkit, files) = (parts.cloudkit.clone(), parts.files.clone());
        let secrets = parts.secrets.clone();
        let signals = Arc::new(Signals::default());
        let forwarding = forward(Arc::clone(&signals), Arc::clone(&parts.listener), &tasks);
        let handing_over = parts.handover.take().map(ProfileHandover::start);
        let hosts = parts.hosts(signals);
        let mode = parts.service_mode();
        let categories = categories_arg(&parts.config.categories);
        let mirror = parts.legacy_mirror;
        let icloud_allowed = allowed(parts.account.as_deref(), parts.config.platform, SyncProviderTag::Icloud);
        let icloud = match (parts.config.provider, parts.cloudkit, &hosts, &categories) {
            (SyncProviderTag::Icloud, Some(_), Ok(_), Ok(_)) if !icloud_allowed => Err(SyncError::NotAllowed {
                what: "sync with iCloud while the organization's policy does not allow it",
            }),
            (SyncProviderTag::Icloud, Some(transport), Ok(hosts), Ok(categories)) => Ok(IcloudEngine::start(
                hosts,
                transport,
                categories,
                parts.config.icloud_account.clone(),
                mirror.clone(),
            )),
            (SyncProviderTag::Icloud, None, _, _) => Err(SyncError::NotAllowed {
                what: "sync with iCloud without a CloudKit transport",
            }),
            (SyncProviderTag::Icloud, _, Err(error), _) | (SyncProviderTag::Icloud, _, _, Err(error)) => {
                Err(error.clone())
            }
            (SyncProviderTag::Off | SyncProviderTag::TableproSync, ..) => Err(SyncError::NotAllowed {
                what: "sync with iCloud while it is not the chosen provider",
            }),
        };
        let (legacy_marks, marks_hear_stores) = match &icloud {
            Err(_) => marks_alone(
                &tasks,
                mirror,
                &hosts,
                files.clone(),
                parts.config.icloud_account.clone(),
            ),
            Ok(_) => (None, None),
        };
        let kept = categories.clone().unwrap_or_default();
        let last = parts.config.service_account.as_deref().and_then(identity_of);
        let restart = match (&parts.account, &hosts) {
            (Some(account), Ok(hosts)) => Some(Restart {
                hosts: hosts.clone(),
                account: Arc::clone(account),
                mode,
                session: parts.session.clone(),
                last: last.clone(),
            }),
            _ => None,
        };
        let (first, waiting) = first_start(parts.link, &hosts, categories, mode, last).await;
        let slot = ServiceSlot::new(first, restart, waiting, kept);
        let (settle_done, settled) = tokio::sync::watch::channel(false);
        if matches!(mode, ServiceMode::TeamsOnly) {
            slot.forbid_personal();
        }
        let service = Arc::new(Self {
            tasks,
            account: parts.account,
            config: parts.config,
            icloud,
            service: Arc::new(slot),
            connections: parts.connections,
            secrets,
            legacy_marks,
            _marks_hear_stores: marks_hear_stores,
            cloudkit,
            files,
            _forward: forwarding,
            _handover: handing_over,
            _policy: std::sync::Mutex::new(None),
            settled,
        });
        let watching = service.tasks.spawn_owned(hold_to_policy(&Arc::downgrade(&service)));
        *service
            ._policy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watching);
        if service.service.waits_for_file() {
            drop(
                service
                    .tasks
                    .spawn_task(settle_when_free(Arc::downgrade(&service), settle_done)),
            );
        } else {
            service.acknowledge_moves().await;
            settle_open_move(&service).await;
            settle_done.send_replace(true);
        }
        service
    }
}

// The service before this one still holds the state files the move rows are in: they are read once it lets go and
// this one starts.
async fn settle_when_free(service: std::sync::Weak<SyncService>, settle_done: tokio::sync::watch::Sender<bool>) {
    let Some(slot) = service.upgrade().map(|held| Arc::downgrade(&held.service)) else {
        return;
    };
    ServiceSlot::start_when_free(slot).await;
    if let Some(held) = service.upgrade() {
        held.acknowledge_moves().await;
        settle_open_move(&held).await;
    }
    settle_done.send_replace(true);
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
