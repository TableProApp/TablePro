use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tablepro_account::{Account, SyncProvider};
use tablepro_records::Kind;
use tablepro_session::runtime::Tasks;
use tablepro_sync::SyncError;
use tablepro_sync::adapters::library::DriverNames;
use tablepro_sync::api::control::{
    ConflictChoice, HeldRecord, NewIdentityChoice, NewIdentityPlan, PassReason, RecordApproval, SyncCategories,
    SyncControl, SyncPhase, SyncStatus, TeamConflict, Unsynced,
};
use tablepro_sync::api::state::Provider;
use tablepro_sync::api::{RecordKey, ScopeInfo, ScopeName, TransportError};
use tablepro_sync::engine::Journal;
use tokio_util::task::AbortOnDropHandle;

use crate::engines::{IcloudEngine, ServiceEngine, ServiceSlot, icloud_categories, journal};
use crate::open::{HostAccount, HostConfig, driver_names};

// One per app, over the stores it was opened on and the sign-in it was given. The app closes it when it is done with
// it, at a sign-in change, a provider change and a quit; dropping it stops the engines too.
pub struct SyncHost {
    pub(crate) tasks: Tasks,
    pub(crate) account: Option<HostAccount>,
    pub(crate) config: HostConfig,
    pub(crate) icloud: Result<IcloudEngine, SyncError>,
    pub(crate) service: Arc<ServiceSlot>,
    // The host's connections, which name what a removed party could read.
    pub(crate) connections: Option<tablepro_storage::ConnectionStore>,
    // The device's secrets, which a publish to a team seals from.
    pub(crate) secrets: Option<Arc<dyn tablepro_sync::api::secrets::DeviceSecrets>>,
    // The downgrade mirror's marks while no iCloud engine carries them.
    pub(crate) legacy_marks: Option<Arc<tablepro_sync::cloudkit::LegacyMarks>>,
    pub(crate) _marks_hear_stores: Option<tablepro_sync::adapters::store_journal::Listening>,
    // CloudKit and the host's state files, which the moves between providers need whatever the provider is.
    pub(crate) cloudkit: Option<Arc<dyn tablepro_sync::api::CloudKitTransport>>,
    pub(crate) files: Option<Arc<dyn tablepro_sync::api::StateFiles>>,
    // What the app keeps alive while the host runs, a resumed move included.
    pub(crate) _kept: Option<Box<dyn Send + Sync>>,
    // Leaves a provider as soon as the values the host passes again no longer allow it (core ADR 0055).
    pub(crate) _policy: std::sync::Mutex<Option<AbortOnDropHandle<()>>>,
    // True once the moves sync opened with are settled, which waits for the service before this one to let go of the
    // state files they are in.
    pub(crate) settled: tokio::sync::watch::Receiver<bool>,
}

// A call that read and changed what it must as it was made: its answer when that settled it, else the rest, which the
// app runs on the runtime.
pub enum Call<T, E = SyncError> {
    Done(Result<T, E>),
    Run(Pin<Box<dyn Future<Output = Result<T, E>> + Send>>),
    // A move's rest, which goes to the runtime once sync settled the moves it opened with. The app waits for that where
    // it awaits the call, so a call it drops meanwhile leaves nothing on the runtime.
    AfterSettle(MovesSettled, Pin<Box<dyn Future<Output = Result<T, E>> + Send>>),
}

// Whether sync settled the moves it opened with.
pub struct MovesSettled(pub(crate) tokio::sync::watch::Receiver<bool>);

impl MovesSettled {
    pub async fn wait(mut self) {
        drop(self.0.wait_for(|settled| *settled).await);
    }
}

impl<T, E> Call<T, E> {
    pub(crate) fn run(rest: impl Future<Output = Result<T, E>> + Send + 'static) -> Self {
        Self::Run(Box::pin(rest))
    }
}

impl<T: Send + 'static, E: Send + 'static> IntoFuture for Call<T, E> {
    type Output = Result<T, E>;
    type IntoFuture = Pin<Box<dyn Future<Output = Result<T, E>> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        match self {
            Self::Done(answer) => Box::pin(std::future::ready(answer)),
            Self::Run(rest) => rest,
            Self::AfterSettle(settled, rest) => Box::pin(async move {
                settled.wait().await;
                rest.await
            }),
        }
    }
}

impl std::fmt::Debug for SyncHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncHost")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

// What the app shows: the personal provider's status, with what the team scopes hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostStatus {
    pub provider: Option<SyncProvider>,
    pub phase: SyncPhase,
    // When the last pass ended, whatever it ended in.
    pub last_pass_ms: Option<i64>,
    // When a pass last ended without an error, kept across launches: what an app shows as the last sync.
    pub last_synced_ms: Option<i64>,
    // The last pass's error code.
    pub problem: Option<&'static str>,
    // Records with a value waiting for the person, the team scopes' included whatever the personal provider is.
    pub waiting_approvals: u32,
    pub conflicts: u32,
    pub held: u32,
    pub queued_changes: u32,
    // The personal provider's only: Team Library words its own.
    pub unsynced: Unsynced,
}

impl From<SyncStatus> for HostStatus {
    fn from(status: SyncStatus) -> Self {
        Self {
            provider: status.provider.map(|provider| match provider {
                Provider::Service => SyncProvider::TableProSync,
                Provider::ICloud => SyncProvider::ICloud,
            }),
            phase: status.phase,
            last_pass_ms: status.last_pass_ms,
            last_synced_ms: status.last_synced_ms,
            problem: status.problem,
            waiting_approvals: status.waiting_approvals,
            conflicts: status.conflicts,
            held: status.held,
            queued_changes: status.queued_changes,
            unsynced: status.unsynced,
        }
    }
}

// What the team scopes hold is the person's to see too, and a value waiting there asks for them, whatever the personal
// provider is.
pub(crate) fn with_teams(mut status: HostStatus, teams: Option<&SyncStatus>) -> HostStatus {
    if let Some(teams) = teams {
        status.waiting_approvals = status.waiting_approvals.saturating_add(teams.waiting_approvals);
        status.conflicts = status.conflicts.saturating_add(teams.conflicts);
        status.held = status.held.saturating_add(teams.held);
    }
    if status.waiting_approvals > 0 && matches!(status.phase, SyncPhase::Idle | SyncPhase::Off) {
        status.phase = SyncPhase::NeedsApproval;
    }
    status
}

// Which engine a call reaches on the runtime: the personal provider's for personal data and history, and TablePro
// Sync's for the team scopes, whatever the personal provider is (core ADR 0054, Providers).
#[derive(Clone)]
struct Route {
    provider: SyncProvider,
    icloud: Result<Arc<dyn SyncControl>, SyncError>,
    service: Arc<ServiceSlot>,
}

const OFF: SyncError = SyncError::NotAllowed {
    what: "sync personal data while sync is off",
};

impl Route {
    async fn service(&self) -> Result<Arc<dyn SyncControl>, SyncError> {
        self.service
            .engine()
            .await
            .map(|engine| Arc::clone(&engine.sync) as Arc<dyn SyncControl>)
    }

    async fn personal(&self) -> Result<Arc<dyn SyncControl>, SyncError> {
        match self.provider {
            SyncProvider::ICloud => self.icloud.clone(),
            SyncProvider::TableProSync => self.service().await,
            SyncProvider::Off => Err(OFF),
        }
    }

    // The engine a decision on a record of `scope` reaches, the one that listed it. A first upload puts personal data on
    // TablePro Sync before the app opens sync again with it as the provider, so while the provider is still Off that
    // engine takes personal decisions too, and refuses them when it carries only the team scopes.
    async fn for_scope(&self, scope: ScopeName) -> Result<Arc<dyn SyncControl>, SyncError> {
        match (scope, self.provider) {
            (ScopeName::Team(_), _) => self.service().await,
            (ScopeName::Personal | ScopeName::History, SyncProvider::Off) => {
                self.service().await.map_err(|error| match error {
                    SyncError::Transport(TransportError::SignedOut) => OFF,
                    other => other,
                })
            }
            (ScopeName::Personal | ScopeName::History, _) => self.personal().await,
        }
    }

    // TablePro Sync's engine for the team scopes, or None when there is no sign-in to run it on a device whose
    // personal provider is another; any other failure is the answer.
    async fn teams(&self) -> Result<Option<Arc<dyn SyncControl>>, SyncError> {
        match self.service().await {
            Ok(control) => Ok(Some(control)),
            Err(SyncError::Transport(TransportError::SignedOut)) if self.provider != SyncProvider::TableProSync => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    // The engines that hold records here, the personal provider's first, each looked up on its own, and the first
    // failure of one that should run.
    async fn running(&self) -> (Vec<Arc<dyn SyncControl>>, Option<SyncError>) {
        let mut engines = Vec::new();
        let mut failed = None;
        if self.provider == SyncProvider::ICloud {
            match self.icloud.clone() {
                Ok(control) => engines.push(control),
                Err(error) => failed = Some(error),
            }
        }
        match self.teams().await {
            Ok(Some(control)) => engines.push(control),
            Ok(None) => {}
            Err(error) => {
                failed.get_or_insert(error);
            }
        }
        (engines, failed)
    }
}

impl SyncHost {
    pub fn tasks(&self) -> &Tasks {
        &self.tasks
    }

    pub fn account(&self) -> Option<&Account> {
        self.account.as_ref().map(|held| &held.account)
    }

    pub fn config(&self) -> &HostConfig {
        &self.config
    }

    pub fn slot(&self) -> &Arc<ServiceSlot> {
        &self.service
    }

    // This sign-in's TablePro Sync engine, which starts it again first after a start that failed for a reason that
    // passes.
    pub async fn engine(&self) -> Result<Arc<ServiceEngine>, SyncError> {
        self.service.engine().await
    }

    pub fn driver_names(&self) -> DriverNames {
        driver_names(self.config.platform)
    }

    fn route(&self) -> Route {
        Route {
            provider: self.config.provider,
            icloud: self
                .icloud
                .as_ref()
                .map(|engine| Arc::clone(&engine.sync) as Arc<dyn SyncControl>)
                .map_err(Clone::clone),
            service: Arc::clone(&self.service),
        }
    }

    fn personal_status(&self) -> HostStatus {
        if self.config.provider == SyncProvider::Off {
            return HostStatus {
                provider: Some(SyncProvider::Off),
                phase: SyncPhase::Off,
                last_pass_ms: None,
                last_synced_ms: None,
                problem: None,
                waiting_approvals: 0,
                conflicts: 0,
                held: 0,
                queued_changes: 0,
                unsynced: Unsynced::NONE,
            };
        }
        match self.control_now() {
            Ok(control) => control.status().into(),
            // No engine holds personal data, so none of it can be counted.
            Err(error) => HostStatus {
                provider: Some(self.config.provider),
                // A start waiting for the state file the closing service still holds is a wait, not an outage.
                phase: if self.config.provider == SyncProvider::TableProSync && self.service.waits_for_file() {
                    SyncPhase::Waiting {
                        retry_in_ms: u64::try_from(crate::engines::FILE_POLL.as_millis()).unwrap_or(u64::MAX),
                    }
                } else {
                    SyncPhase::Unavailable
                },
                last_pass_ms: None,
                last_synced_ms: None,
                problem: Some(error.code()),
                waiting_approvals: 0,
                conflicts: 0,
                held: 0,
                queued_changes: 0,
                unsynced: Unsynced::NONE,
            },
        }
    }

    // The personal provider's engine as it stands, for the calls that answer at once.
    fn control_now(&self) -> Result<Arc<dyn SyncControl>, SyncError> {
        match self.config.provider {
            SyncProvider::ICloud => self.route().icloud,
            SyncProvider::TableProSync => self
                .service
                .now()
                .map(|engine| Arc::clone(&engine.sync) as Arc<dyn SyncControl>),
            SyncProvider::Off => Err(OFF),
        }
    }
}

// The calls below answer at once or return a `Call`, which reads what it needs from the host as it is made and holds
// only that, never the host: an iCloud engine stops as soon as the app drops the host, whatever call is in flight.
impl SyncHost {
    // At once.
    pub fn status(&self) -> HostStatus {
        // TablePro Sync runs the team scopes alone when another provider, or none, holds personal data.
        let teams = match self.config.provider {
            SyncProvider::TableProSync => None,
            SyncProvider::ICloud | SyncProvider::Off => self.service.now().ok().map(|engine| engine.sync.status()),
        };
        with_teams(self.personal_status(), teams.as_ref())
    }

    // A pass of each engine that holds records here; the first failure is the answer, after every pass ran.
    pub fn sync_now(&self, why: PassReason) -> Call<()> {
        let route = self.route();
        Call::run(async move {
            let (engines, mut failed) = route.running().await;
            for control in engines {
                if let Err(error) = control.sync_now(why).await {
                    failed.get_or_insert(error);
                }
            }
            failed.map_or(Ok(()), Err)
        })
    }

    // At once: each running engine's scheduler runs a pass soon, after any retry delay it holds.
    pub fn wake(&self, why: PassReason) {
        if let Ok(engine) = &self.icloud {
            engine.journal.pass_soon(why);
        }
        match self.service.now() {
            Ok(engine) => engine.journal.pass_soon(why),
            // The engine that starts again runs a first pass of its own.
            Err(_) if self.service.waits_for_a_call() => {
                let slot = Arc::clone(&self.service);
                drop(self.tasks.spawn_task(async move { drop(slot.engine().await) }));
            }
            Err(_) => {}
        }
    }

    // At once. Whether the app is in front, which a phone's app says each time it changes: TablePro Sync's event stream
    // is open only then (core ADR 0159). A desktop app counts as in front and never calls this.
    pub fn set_in_front(&self, in_front: bool) {
        self.service.set_in_front(in_front);
    }

    // Each running engine takes them; the iCloud engine reads a category turned on whole on its next fetch.
    pub fn set_categories(&self, categories: SyncCategories) -> Call<()> {
        if let Ok(engine) = &self.icloud {
            engine.sync.set_categories(icloud_categories(&categories));
        }
        let slot = Arc::clone(&self.service);
        Call::run(async move { slot.set_categories(categories).await })
    }

    // At once. A store the app still keeps wrote these records of `kind`, after its write landed (core ADR 0060).
    pub fn record_host_changes(&self, kind: Kind, written: Vec<String>, deleted: Vec<String>) {
        let service = self.service.now().ok();
        let journals: Vec<&Journal> = self
            .icloud
            .iter()
            .map(|engine| &engine.journal)
            .chain(service.iter().map(|engine| &engine.journal))
            .collect();
        journal(&journals, self.legacy_marks.as_deref(), kind, written, deleted);
    }

    // The engine whose file waits for the choice: TablePro Sync's after another account or server, whatever the
    // personal provider is now, else the personal provider's, as iCloud after another Apple ID.
    pub fn plan_new_identity(&self) -> Call<NewIdentityPlan> {
        let (slot, personal) = (Arc::clone(&self.service), self.control_now());
        Call::run(async move {
            if let Ok(engine) = slot.engine().await
                && let Ok(plan) = engine.sync.plan_new_identity().await
            {
                return Ok(plan);
            }
            personal?.plan_new_identity().await
        })
    }

    // `account` is the plan's; an answer for another account than the one signed in now answers `sync.changed`.
    pub fn choose_for_new_identity(&self, choice: NewIdentityChoice, account: String) -> Call<()> {
        let (slot, personal) = (Arc::clone(&self.service), self.control_now());
        let last = (
            self.files.clone(),
            self.config
                .service_account
                .as_deref()
                .and_then(crate::engines::identity_of),
        );
        Call::run(async move {
            if let Ok(engine) = slot.engine().await
                && engine.sync.plan_new_identity().await.is_ok()
            {
                engine.sync.choose_for_new_identity(choice, account).await?;
                // Chosen: the last sign-in's file has told what it held and goes, as iCloud's does, but for what pins its
                // encrypted teams. A restored file can hold a wait under the sign-in the app kept, whose file is this
                // engine's own and stays.
                if let (Some(files), Some(previous)) = last
                    && previous != *engine.sync.identity()
                {
                    tablepro_sync::service::keep_team_pins(files.as_ref(), previous)
                        .await
                        .map_err(SyncError::from)?;
                }
                return Ok(());
            }
            personal?.choose_for_new_identity(choice, account).await
        })
    }

    pub fn upload_again(&self) -> Call<()> {
        let route = self.route();
        Call::run(async move { route.personal().await?.upload_again().await })
    }

    // One entry per record, the personal provider's first, then the team scopes'.
    pub fn approvals(&self) -> Call<Vec<RecordApproval>> {
        let route = self.route();
        Call::run(async move {
            let (engines, failed) = route.running().await;
            if let Some(error) = failed {
                return Err(error);
            }
            let mut approvals = Vec::new();
            for control in engines {
                approvals.extend(control.approvals().await?);
            }
            Ok(approvals)
        })
    }

    // One value. `seen` is the field's digest, as `approvals` gave it; a pull that changed the value since answers
    // `sync.changed`. A refusal keeps the device's value, and the same pulled value is not asked again.
    pub fn decide_approval(&self, key: RecordKey, field: String, seen: [u8; 32], approve: bool) -> Call<()> {
        let route = self.route();
        Call::run(async move {
            let control = route.for_scope(key.scope).await?;
            control.decide_approval(key, field, seen, approve).await
        })
    }

    // Every value the record's entry listed. `seen` is the record's digest, as `approvals` gave it; a pull that changed
    // any of them since answers `sync.changed` and decides nothing. Approving a new record lands it before this returns.
    pub fn decide_record_approval(&self, key: RecordKey, seen: [u8; 32], approve: bool) -> Call<()> {
        let route = self.route();
        Call::run(async move {
            let control = route.for_scope(key.scope).await?;
            control.decide_record_approval(key, seen, approve).await
        })
    }

    // Team records meet in a conflict, and so do personal ones both sides changed while this device was off (0104). All
    // are TablePro Sync's, so with no sign-in there are none.
    pub fn conflicts(&self) -> Call<Vec<TeamConflict>> {
        let route = self.route();
        Call::run(async move {
            match route.teams().await? {
                Some(control) => control.conflicts().await,
                None => Ok(Vec::new()),
            }
        })
    }

    // `seen` is the conflict's digest, as `conflicts` gave it; a pull that replaced the conflict since answers
    // `sync.changed`.
    pub fn resolve_conflict(&self, key: RecordKey, seen: [u8; 32], keep: ConflictChoice) -> Call<()> {
        let route = self.route();
        Call::run(async move {
            let control = route.for_scope(key.scope).await?;
            control.resolve_conflict(key, seen, keep).await
        })
    }

    pub fn held_records(&self) -> Call<Vec<HeldRecord>> {
        let route = self.route();
        Call::run(async move {
            let (engines, failed) = route.running().await;
            if let Some(error) = failed {
                return Err(error);
            }
            let mut held = Vec::new();
            for control in engines {
                held.extend(control.held_records().await?);
            }
            Ok(held)
        })
    }

    // True while older entries remain on the server.
    pub fn load_older_history(&self) -> Call<bool> {
        let route = self.route();
        Call::run(async move { route.personal().await?.load_older_history().await })
    }

    // At once. The history entries this device keeps, its retention setting: a snapshot of the history scope takes
    // that many, newest first, and `load_older_history` pages back. None keeps every entry.
    pub fn set_history_window(&self, entries: Option<u32>) {
        self.service.set_history_window(entries);
    }

    // At once. The scopes TablePro Sync's last scopes body named, for the server's policy switches; empty before its
    // first poll or while it does not run. `status_changed` follows a body that changed them.
    pub fn scope_statuses(&self) -> Vec<ScopeInfo> {
        self.service
            .now()
            .map_or_else(|_| Vec::new(), |engine| engine.sync.scopes_seen())
    }

    // The app awaits it as it quits: it returns once every write the app reported so far has marked the Swift sync
    // metadata the previous stable reads, and fails while the app refuses a mark (core ADR 0054, Downgrade mirror).
    pub fn flush_legacy_marks(&self) -> Call<()> {
        match &self.icloud {
            Ok(engine) => {
                let sync = Arc::clone(&engine.sync);
                Call::run(async move { sync.flush_legacy_marks().await })
            }
            Err(_) => match self.legacy_marks.clone() {
                Some(marks) => Call::run(async move { marks.flush().await }),
                None => Call::Done(Ok(())),
            },
        }
    }

    // The app is done with the host: no pass runs from now on, the one in flight has ended once the call has, and no
    // engine starts again. iCloud's engine lets go of its state file then, TablePro Sync's once the app lets go of the
    // host, which no scheduler holds any more, so a host opened next starts on them at once. A call that is no pass, as
    // Team Library's delete after a sign-out, still runs. Calling it again waits as the first does, and both wait for a
    // change to a state file that a dropped call left landing, so a quit right after cuts none.
    pub fn close(&self) -> Call<()> {
        drop(
            self._policy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
        let icloud = self.icloud.as_ref().ok().map(IcloudEngine::close);
        let (slot, files) = (Arc::clone(&self.service), self.files.clone());
        Call::run(async move {
            if let Some(icloud) = icloud {
                icloud.await;
            }
            slot.close().await;
            if let Some(files) = files {
                files.settled().await;
            }
            Ok(())
        })
    }

    // At once. The iCloud account whose state file the device uses now, for the app to keep and pass back as
    // `HostConfig::icloud_account` at the next launch.
    pub fn icloud_account(&self) -> Option<String> {
        match &self.icloud {
            Ok(engine) => engine.sync.account(),
            Err(_) => self.config.icloud_account.clone(),
        }
    }

    // At once. The TablePro Sync sign-in whose state file the device uses now, for the app to keep and pass back as
    // `HostConfig::service_account` at the next launch.
    pub fn service_account(&self) -> Option<String> {
        match self.service.now() {
            // Until the person chooses, the app keeps the sign-in this one follows, so the next open asks again.
            Ok(engine) if !engine.sync.awaits_account_choice() => crate::engines::identity_text(engine.sync.identity()),
            Ok(_) | Err(_) => self.config.service_account.clone(),
        }
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
