// Opening sync: the host's services under the engine's traits, then each engine the app's choices let run.

use std::sync::Arc;

use tablepro_account::{Account, SyncProvider};
use tablepro_session::runtime::{TaskResult, Tasks};
use tablepro_storage::{ChangeJournal, ConnectionStore, QueryHistory, SavedQueryDatabase};
use tablepro_sync::SyncError;
use tablepro_sync::adapters::library::{DriverNames, StoreStanding};
use tablepro_sync::adapters::settings::ConnectionStanding;
use tablepro_sync::adapters::store_journal::{Listening, StoreJournal};
use tablepro_sync::api::control::SyncCategories;
use tablepro_sync::api::{self as sync, DeviceSecrets, StateFiles};
use tablepro_sync::cloudkit::LegacyMarks;
use tablepro_sync::cloudkit::modify::tell_last_file;
use tablepro_sync::engine::{EngineEvents, JournalObserver, QueryCarrier, SystemClock};
use tablepro_sync::service::ServiceMode;

use crate::engines::{
    Hosts, IcloudEngine, Restart, ServiceEngine, ServiceLink, ServiceSlot, WaitingStart, identity_of, open_when_free,
};
use crate::moves::{PolicyFenced, allowed, hold_to_policy, settle_open_move};
use crate::service::SyncHost;
use crate::team_library::TeamLibraryHost;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Macos,
    Ios,
    Linux,
    Windows,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfig {
    pub platform: Platform,
    // The provider for personal data that the app keeps (core ADR 0054, The provider key). Team scopes and the key
    // objects always use TablePro Sync.
    pub provider: SyncProvider,
    // The iCloud account whose state file this device used last, which `SyncHost::icloud_account` gives the app to
    // keep; None on first use. A switch made while the app was closed deletes that account's file.
    pub icloud_account: Option<String>,
    // The TablePro Sync sign-in whose state file this device used last, as `SyncHost::service_account` gave it; None on
    // first use. Another account or server then waits for Move my data or Start empty (core ADR 0054).
    pub service_account: Option<String>,
    // This device's id as the host keeps it, which names the SSH routes it publishes, so it clears only its own.
    pub route_publisher: Option<String>,
}

// The account as the app passes it, with the app's own handle on it, as the task that keeps its status current. Every
// part that holds the account keeps the handle alive.
#[derive(Clone)]
pub struct HostAccount {
    pub account: Account,
    pub handle: Option<Arc<dyn Send + Sync>>,
}

// What `SyncHost::open` runs over, the host's services already under the engine's traits.
pub struct OpenParts {
    pub config: HostConfig,
    // The kinds turned off on this device and the password switch, or why the app's names for them did not read.
    pub categories: Result<SyncCategories, SyncError>,
    pub account: Option<HostAccount>,
    // The host's state files; None on a host opened without storage.
    pub files: Option<Arc<dyn StateFiles>>,
    pub connections: Option<ConnectionStore>,
    pub cloudkit: Option<Arc<dyn sync::CloudKitTransport>>,
    pub settings: Option<Arc<dyn sync::HostSettings>>,
    pub device_store: Option<Arc<dyn sync::HostDeviceStore>>,
    pub legacy_mirror: Option<Arc<dyn sync::LegacyMirror>>,
    // The host's connection library; None on a host opened without storage.
    pub library: Option<ConnectionStore>,
    // The host's query history and saved queries' store; each None on a host opened without storage or when it could
    // not open, and either syncs without the other.
    pub history: Option<QueryHistory>,
    pub saved_queries: Option<SavedQueryDatabase>,
    // The sign-in's `/v2/sync` link, or why there is none.
    pub link: Result<ServiceLink, SyncError>,
    // The sign-in's session as sync opened, read before the link, which a later start must still be.
    pub session: Option<String>,
    // Signalled from inside the engines' passes and flows, some under their own locks, so it only takes note.
    pub events: Arc<dyn EngineEvents>,
    pub team_library: Option<TeamLibraryHost>,
    // The device's secrets as TablePro Sync seals them; None on a host opened without storage.
    pub secrets: Option<Arc<dyn DeviceSecrets>>,
    // What the app keeps alive as long as the host runs, as the task that forwards `events`.
    pub kept: Option<Box<dyn Send + Sync>>,
}

// The Apple apps keep a connection's engine as the Mac's `DatabaseType` names it, Linux and Windows as the core's
// driver id.
pub fn driver_names(platform: Platform) -> DriverNames {
    match platform {
        Platform::Macos | Platform::Ios => DriverNames::Mac,
        Platform::Linux | Platform::Windows => DriverNames::Core,
    }
}

// A phone's app keeps no event stream in the background, and only the app knows where it is (core ADR 0159). `Platform`
// names no Android, so the build says it.
fn tells_when_in_front(platform: Platform) -> bool {
    platform == Platform::Ios || cfg!(any(target_os = "ios", target_os = "android"))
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

    // The host's services and stores, which both engines share; the stores' writes reach the engines that listen from
    // now on.
    // A provider the values no longer allow carries no personal data from the start (0055, Leaving a provider).
    fn service_mode(&self) -> ServiceMode {
        let personal = self.config.provider == SyncProvider::TableProSync
            && allowed(
                self.account.as_ref().map(|held| &held.account),
                self.config.platform,
                SyncProvider::TableProSync,
            );
        if personal {
            ServiceMode::Personal
        } else {
            ServiceMode::TeamsOnly
        }
    }

    // Off, My Queries are on this computer alone, but for what the last iCloud file still says of them.
    fn carrier(&self) -> QueryCarrier {
        match self.config.provider {
            SyncProvider::ICloud => QueryCarrier::icloud(),
            SyncProvider::Off => QueryCarrier::this_computer(self.config.icloud_account.is_some()),
            SyncProvider::TableProSync => QueryCarrier::nobody(),
        }
    }

    fn hosts(&mut self) -> Result<Hosts, SyncError> {
        let carrier = self.carrier();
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
            events: Arc::clone(&self.events),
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
            carrier,
        })
    }
}

// The previous stable marks every write whatever its provider, so with no iCloud engine to carry the marks they go on
// their own (0054, Downgrade mirror). The core stores' writes mark it too, as the app's own stores' do, each deletion
// of an owned record with the connection the last iCloud file's base names.
#[derive(Default)]
struct WithoutIcloud {
    marks: Option<Arc<LegacyMarks>>,
    hear: Option<Listening>,
    // The read of the last iCloud file, which holds it while it runs: those owners, and what it still says of My
    // Queries while sync is off (0157).
    file_read: Option<TaskResult<()>>,
}

fn without_icloud(
    tasks: &Tasks,
    mirror: Option<Arc<dyn sync::LegacyMirror>>,
    hosts: &Result<Hosts, SyncError>,
    files: Option<Arc<dyn StateFiles>>,
    config: &HostConfig,
) -> WithoutIcloud {
    let marks = mirror.map(|mirror| Arc::new(LegacyMarks::new(mirror, Arc::new(SystemClock))));
    let carrier = hosts
        .as_ref()
        .ok()
        .filter(|_| config.provider == SyncProvider::Off)
        .map(|hosts| hosts.carrier.clone());
    let hear = marks
        .as_ref()
        .zip(hosts.as_ref().ok())
        .and_then(|(marks, hosts)| hosts.listen(Arc::clone(marks) as Arc<dyn JournalObserver>));
    let account = config
        .icloud_account
        .clone()
        .filter(|_| marks.is_some() || carrier.is_some());
    let file_read = match (files, account) {
        (Some(files), Some(account)) => Some(tasks.spawn_task(read_last_icloud(
            files,
            account,
            marks.as_ref().map(Arc::clone),
            carrier,
        ))),
        _ => {
            if let Some(marks) = &marks {
                marks.no_owners();
            }
            None
        }
    };
    WithoutIcloud { marks, hear, file_read }
}

async fn read_last_icloud(
    files: Arc<dyn StateFiles>,
    account: String,
    marks: Option<Arc<LegacyMarks>>,
    carrier: Option<QueryCarrier>,
) {
    let identity = tablepro_sync::api::state::StateIdentity::ICloud {
        user_record_name: account,
    };
    let state = match open_when_free(files.as_ref(), &identity).await {
        Ok(state) => Some(state),
        Err(error) => {
            tracing::warn!(
                code = SyncError::from(error).code(),
                "the last iCloud file was not read"
            );
            None
        }
    };
    if let (Some(carrier), Some(state)) = (carrier, &state)
        && let Err(error) = tell_last_file(state.as_ref(), &carrier).await
    {
        tracing::warn!(code = error.code(), "the last iCloud file named no saved queries");
    }
    if let Some(marks) = marks
        && let Err(error) = marks.owners_from(state.as_deref()).await
    {
        tracing::warn!(code = error.code(), "the downgrade marks read no owners");
    }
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

impl SyncHost {
    // On the runtime. An engine that cannot start keeps why, which its calls answer; the others run.
    pub async fn open(tasks: Tasks, mut parts: OpenParts) -> Arc<Self> {
        parts.fence_cloudkit();
        let (cloudkit, files) = (parts.cloudkit.clone(), parts.files.clone());
        let secrets = parts.secrets.clone();
        let hosts = parts.hosts();
        let mode = parts.service_mode();
        let categories = parts.categories;
        let mirror = parts.legacy_mirror;
        let icloud_allowed = allowed(
            parts.account.as_ref().map(|held| &held.account),
            parts.config.platform,
            SyncProvider::ICloud,
        );
        let icloud = match (parts.config.provider, parts.cloudkit, &hosts, &categories) {
            (SyncProvider::ICloud, Some(_), Ok(_), Ok(_)) if !icloud_allowed => Err(SyncError::NotAllowed {
                what: "sync with iCloud while the organization's policy does not allow it",
            }),
            (SyncProvider::ICloud, Some(transport), Ok(hosts), Ok(categories)) => Ok(IcloudEngine::start(
                hosts,
                transport,
                categories,
                parts.config.icloud_account.clone(),
                mirror.clone(),
            )),
            (SyncProvider::ICloud, None, _, _) => Err(SyncError::NotAllowed {
                what: "sync with iCloud without a CloudKit transport",
            }),
            (SyncProvider::ICloud, _, Err(error), _) | (SyncProvider::ICloud, _, _, Err(error)) => Err(error.clone()),
            (SyncProvider::Off | SyncProvider::TableProSync, ..) => Err(SyncError::NotAllowed {
                what: "sync with iCloud while it is not the chosen provider",
            }),
        };
        let alone = match &icloud {
            Err(_) => without_icloud(&tasks, mirror, &hosts, files.clone(), &parts.config),
            Ok(_) => WithoutIcloud::default(),
        };
        let kept = categories.clone().unwrap_or_default();
        let last = parts.config.service_account.as_deref().and_then(identity_of);
        let restart = match (&parts.account, &hosts) {
            (Some(account), Ok(hosts)) => Some(Restart {
                hosts: hosts.clone(),
                account: account.clone(),
                mode,
                session: parts.session.clone(),
                last: last.clone(),
            }),
            _ => None,
        };
        let (first, waiting) = first_start(parts.link, &hosts, categories, mode, last).await;
        let slot = ServiceSlot::new(first, restart, waiting, kept);
        slot.set_in_front(!tells_when_in_front(parts.config.platform));
        let (settle_done, settled) = tokio::sync::watch::channel(false);
        if matches!(mode, ServiceMode::TeamsOnly) {
            slot.forbid_personal();
        }
        let host = Arc::new(Self {
            tasks,
            account: parts.account,
            config: parts.config,
            icloud,
            service: Arc::new(slot),
            connections: parts.connections,
            secrets,
            legacy_marks: alone.marks,
            _marks_hear_stores: alone.hear,
            cloudkit,
            files,
            _kept: parts.kept,
            _policy: std::sync::Mutex::new(None),
            settled,
        });
        let watching = host.tasks.spawn_owned(hold_to_policy(&Arc::downgrade(&host)));
        *host._policy.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watching);
        if host.service.waits_for_file() {
            drop(
                host.tasks
                    .spawn_task(settle_when_free(Arc::downgrade(&host), settle_done, alone.file_read)),
            );
        } else {
            settle(&host, alone.file_read).await;
            settle_done.send_replace(true);
        }
        host
    }
}

// The service before this one still holds the state files the move rows are in: they are read once it lets go and
// this one starts.
async fn settle_when_free(
    host: std::sync::Weak<SyncHost>,
    settle_done: tokio::sync::watch::Sender<bool>,
    file_read: Option<TaskResult<()>>,
) {
    let Some(slot) = host.upgrade().map(|held| Arc::downgrade(&held.service)) else {
        return;
    };
    ServiceSlot::start_when_free(slot).await;
    if let Some(held) = host.upgrade() {
        settle(&held, file_read).await;
    }
    settle_done.send_replace(true);
}

// One process holds a state file at a time, so the moves are settled once the downgrade marks let go of the iCloud
// file they read their owners from.
async fn settle(host: &Arc<SyncHost>, file_read: Option<TaskResult<()>>) {
    host.acknowledge_moves().await;
    if let Some(file_read) = file_read
        && let Err(failure) = file_read.await
    {
        tracing::warn!(
            panicked = failure.is_panic(),
            "the downgrade marks' read of the owners ended early"
        );
    }
    settle_open_move(host).await;
}

#[cfg(test)]
#[path = "my_queries_tests.rs"]
mod my_queries_tests;
