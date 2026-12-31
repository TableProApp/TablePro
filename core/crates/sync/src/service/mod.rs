// The TablePro Sync pass (0051, Protocol; Restore; 0054, The engine): the scopes body, then each scope's pull, the key
// objects a new epoch needs pushed back, the flows to resume, each scope's push with its outbox, and the stop reports.

mod arrival;
mod control;
mod identity;
mod keys;
mod library_seal;
mod pull;
mod push;
mod refill;
mod reread;
mod scopes;
pub(crate) mod sealed;
mod signal;
mod status;
mod stores;
mod team_library;
mod transfers;
mod vaults;

pub use identity::unsent_changes;
use push::AfterPush;
pub use team_library::{keep_departed_queries, keep_team_pins};

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_keys::encoding::{KeyPurpose, TeamId, Version};
use tablepro_records::Kind;

use crate::adapters::approval::{self, Earlier, Queue};
use crate::adapters::categories::DeviceCategories;
use crate::adapters::conflict::Conflicts;
use crate::api::adapter::StoreStamp;
use crate::api::control::{PassReason, SyncCategories, SyncPhase, SyncStatus, Unsynced};
use crate::api::error::SyncError;
use crate::api::ids::{EpochId, IdempotencyKey, RecordKey, ScopeName};
use crate::api::key_flows::{KeyFlows, KeyState, LockCause};
use crate::api::scopes::{LineageEpoch, ScopeInfo, ScopesBody, SignInMethod};
use crate::api::state::{
    KeyVersionState, MoveRow, Provider, Row, RowKey, RowRange, StateIdentity, StateStore, StateTxn, StoppedCause, Table,
};
use crate::api::transport::{ServiceTransport, TransportError};
use crate::engine::{
    Adapters, ChangeSignal, Clock, EngineEvents, EngineHooks, Journal, JournalEntry, JournalIds, QueryCarrier,
    StopSignal, Waiting, retry_after_ms, retryable,
};
use crate::keys::newer_suite::holds_keys_back;
use crate::moves::Arrival;

// What the service carries for this device (0054, Providers). Team scopes always use it, and so do the key objects in
// the personal scope, since team secrets need the account keys; personal data only while it is the personal provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ServiceMode {
    #[default]
    Personal,
    // The personal provider is iCloud or Off: personal data rests here as if every category were off, so turning
    // personal sync on later reads it again against the copies last agreed, and the history scope is not reached.
    TeamsOnly,
}

pub struct ServiceParts {
    pub transport: Arc<dyn ServiceTransport>,
    pub state: Arc<dyn StateStore>,
    pub adapters: Adapters,
    pub keys: Arc<dyn KeyFlows>,
    pub hooks: Arc<EngineHooks>,
    pub clock: Arc<dyn Clock>,
    pub stop: StopSignal,
    pub journal: Journal,
    pub events: Option<Arc<dyn EngineEvents>>,
    // The categories the app opened sync with (`SyncConfig.categories`), so no pass runs before they are known.
    pub categories: SyncCategories,
    // Known before the first pass, so no pass of a device on iCloud or Off ever carries personal data.
    pub mode: ServiceMode,
    // Who carries My Queries while `mode` leaves them out.
    pub carrier: QueryCarrier,
    // This account follows another account or server on this device: the changes the last one's file held unsent,
    // which the opener counts with `unsent_changes`. Nothing personal goes up until the person chooses (0054,
    // Another account or server).
    pub follows: Option<u64>,
}

pub struct ServiceSync {
    transport: Arc<dyn ServiceTransport>,
    state: Arc<dyn StateStore>,
    adapters: Adapters,
    team_adapters: Adapters,
    keys: Arc<dyn KeyFlows>,
    hooks: Arc<EngineHooks>,
    clock: Arc<dyn Clock>,
    stop: StopSignal,
    // Switches to teams-only still waiting for the session: while one waits, the pass in flight ends at its next store
    // write, commit or send, and so does any pass queued before it, so nothing personal goes on once personal sync
    // stops (0055, Leaving a provider). A count, so no other switch can lift it.
    leaving: AtomicUsize,
    journal: Journal,
    signal: ChangeSignal,
    // The key version of each team this engine last reported stopped.
    reported: Mutex<BTreeMap<TeamId, Version>>,
    // The vaults asked for whose answer hasn't come, by team and name.
    making_vaults: Mutex<HashMap<(TeamId, String), IdempotencyKey>>,
    // Those the last list of their team said have no key.
    keyless_vaults: Mutex<HashSet<TeamId>>,
    events: Option<Arc<dyn EngineEvents>>,
    // Changed only under the session lock, so one pass and one decision each see one mode.
    mode: Mutex<ServiceMode>,
    carrier: QueryCarrier,
    // What the last full pass found to send, per scope, so the count shown leaves out the scopes that rest.
    queued: Mutex<HashMap<ScopeName, usize>>,
    // The managed values forbid personal data on TablePro Sync for this engine's life.
    policy_forbids: std::sync::atomic::AtomicBool,
    // A restored or replaced file's move row was dropped, so the rows this engine writes since are its own.
    stale_move_dropped: std::sync::atomic::AtomicBool,
    // Bumped each time a provider choice ends the moves, so a move begun before it commits nothing more (0086).
    moves_ended: std::sync::atomic::AtomicU64,
    // One move, or the end of the moves, at a time.
    moving: tokio::sync::Mutex<()>,
    // The person chose for the account this engine follows another one with.
    chosen: std::sync::atomic::AtomicBool,
    // The last pass failed as a later try can get past, as the network: the passes after it wait to retry until the
    // server answers one (E2E F21).
    retrying: std::sync::atomic::AtomicBool,
    // One pass at a time per state file (0054, Scheduling).
    session: tokio::sync::Mutex<Session>,
    status: Mutex<SyncStatus>,
    // The values waiting as the app was last told of them, and what the log last said was held or waiting.
    approvals_mark: Mutex<[u8; 32]>,
    waiting_logged: Mutex<Waiting>,
    categories: Mutex<DeviceCategories>,
    // The history entries this device keeps, its retention, which a snapshot takes newest first; None takes all.
    history_window: Mutex<Option<u32>>,
    // The scopes as the last body served them, which the app reads while a pass holds the session.
    scopes_seen: Mutex<Vec<ScopeInfo>>,
    transfers: transfers::Transfers,
    follows: Option<u64>,
    team_library: team_library::TeamLibrarySlot,
}

#[derive(Debug, Default)]
struct Session {
    etag: Option<String>,
    body: Option<ScopesBody>,
    stale_handled: bool,
    // What each scope's waiting envelopes were last judged against in a snapshot.
    waited: HashMap<ScopeName, keys::KeyMark>,
    // When a snapshot last looked for the key objects each scope holds for an update.
    looked: HashMap<ScopeName, pull::Look>,
}

impl Session {
    fn info(&self, scope: ScopeName) -> Option<&ScopeInfo> {
        self.body.as_ref()?.scopes.iter().find(|info| info.scope == scope)
    }
}

// What one pass did, for the status and for tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PassReport {
    pub pulled: usize,
    pub pushed: usize,
    pub conflicts: usize,
    pub refused: Vec<(RecordKey, String)>,
    // The scopes this pass reached, as the device's keys and lock let it.
    pub reached: Vec<ScopeName>,
    // Pulled records the store refused to keep, held by id.
    pub store_refused: Vec<RecordKey>,
    pub skipped: Vec<(ScopeName, &'static str)>,
    pub pull_only: bool,
    pub queued: usize,
    pub queued_in: HashMap<ScopeName, usize>,
    // What held the push of the own scopes back.
    pub push_wait: Option<crate::api::state::PushWait>,
    // The server lists no `sealed_records`, so the personal scope synced its key objects only.
    pub unsealed_server: bool,
    // The teams whose items did not go up as they are, and why (0152).
    pub team_problems: HashMap<ScopeName, String>,
}

// One store as the pass found it: its identity at the start, and the kinds that still owe a refill.
#[derive(Debug, Clone)]
struct StoreSeen {
    start: StoreStamp,
    stored: Option<StoreStamp>,
    owed: BTreeSet<Kind>,
    // This pass found the store restored, replaced or new and marked its kinds.
    marked: bool,
    scopes: HashSet<ScopeName>,
}

// The epoch a scope's snapshot refilled against.
struct Adoption {
    scope: ScopeName,
    epoch: EpochId,
    // None after a snapshot of key objects alone. The refill then stays open, and so does the lineage its lost writes
    // are judged by; the epoch serves this device's own key calls, as the request or the recovery that opens its keys
    // (0051, Refill).
    whole: Option<Vec<LineageEpoch>>,
}

struct PassCtx {
    body: ScopesBody,
    mode: ServiceMode,
    // Personal data arriving this pass, and by which rule its snapshot meets the device's records.
    arrival: Option<Arc<Arrival>>,
    // The device held a key when the pass began, which decides the scopes it reaches; each call reads the key itself.
    keyed: bool,
    stores: HashMap<String, StoreSeen>,
    snapshots_done: HashSet<ScopeName>,
    // A refill against a new epoch was pulled, and the key objects still have to go back before anything else.
    new_epoch: bool,
    pushed_back: Option<EpochId>,
    // The scopes whose refill snapshot is done: each adopts its epoch once the push-back for that epoch answered.
    adopt: Vec<Adoption>,
    // Nothing personal syncs while the device is locked, and no secret goes up under a stopped or ended key.
    locked: bool,
    // A locked device that asks to be approved again pulls the personal scope for its session's steps, and one that
    // missed a new epoch pulls it for that.
    asking: bool,
    approved: bool,
    // This device's own key state says it holds its keys, whatever the server says: only then is an envelope checked
    // or sealed.
    keys_ready: bool,
    // A journal pass diffs only these records.
    named: Option<JournalIds>,
    // An approval sheet's poll, which reads the personal scope and sends nothing a pass over everything owes.
    approval_poll: bool,
    person: bool,
    // The categories as the pass began.
    categories: DeviceCategories,
    // What each history entry sealed this pass was before sealing, so a refusal is remembered by it.
    sealed_prints: HashMap<RecordKey, [u8; 32]>,
    // Records a push conflict named a stored copy of that no pull since brought.
    awaiting_copies: HashSet<RecordKey>,
    // How personal records are sealed and opened this pass; None while they neither go up nor come down (0114).
    sealing: Option<Arc<sealed::Sealing>>,
    // The server lists no `sealed_records`: no personal data goes either way.
    unsealed_server: bool,
    // What each sealed write of this pass sent, until its answer writes the base and the floor.
    sealed_sent: HashMap<RecordKey, sealed::SentPlain>,
    // The deletions and restores among them, whose replaced copy the server keeps (0161).
    keep_replaced: HashSet<RecordKey>,
    // Teams whose marker a pull brought in this pass, which the body polled before it may not know of (0152).
    newly_pinned: HashSet<ScopeName>,
    // Teams whose scopes body a push asked for again in this pass, which it does once.
    asked_again: HashSet<ScopeName>,
    // Teams that are not encrypted and took no unsealed item in this pass.
    refused_plain: HashSet<ScopeName>,
    // Scopes the network cut off this pass: the others still pull and push, and the pass fails with the first.
    cut_off: Vec<(ScopeName, SyncError)>,
    // Scopes this pass pulled to the end with their records readable.
    read_to_end: HashSet<ScopeName>,
    // Why no team is read or sent: what is left of one the account lost would read as new and go up.
    teams_wait: Option<&'static str>,
    report: PassReport,
}

impl PassCtx {
    fn owes(&self, store: &str, kind: Kind) -> bool {
        self.stores.get(store).is_some_and(|seen| seen.owed.contains(&kind))
    }

    fn marked(&self, store: &str) -> bool {
        self.stores.get(store).is_some_and(|seen| seen.marked)
    }

    // What a scope takes and sends this pass: in teams-only mode, and with a server that seals nothing, the personal
    // scope keeps to its key objects; a device that cannot seal yet takes and sends no personal record (0114).
    fn categories_in(&self, scope: ScopeName) -> DeviceCategories {
        if !carries_personal(self.mode, scope) || (scope == ScopeName::Personal && self.unsealed_server) {
            DeviceCategories::keys_only()
        } else if scope == ScopeName::Personal && self.sealing.is_none() {
            self.categories.clone().without_personal_data()
        } else {
            self.categories.clone()
        }
    }
}

// Whether the mode carries the records of `scope`, the key objects aside.
const fn carries_personal(mode: ServiceMode, scope: ScopeName) -> bool {
    matches!(mode, ServiceMode::Personal) || matches!(scope, ScopeName::Team(_))
}

// A whole-request refusal that ends one scope's sync this pass and leaves the others to go on.
fn scope_refusal(scope: ScopeName, error: &SyncError) -> Option<&'static str> {
    match error {
        SyncError::Transport(error @ TransportError::InteractiveSignInRequired)
            if matches!(scope, ScopeName::Team(_)) =>
        {
            Some(error.code())
        }
        SyncError::Transport(
            error @ (TransportError::SeatRequired | TransportError::NotFound | TransportError::DeviceNotApproved),
        ) => Some(error.code()),
        _ => None,
    }
}

const ROUNDS: usize = 3;

// Every personal row but the key objects', the floors of sealed records, the batch in flight and where the pull stood.
async fn drop_personal_rows(txn: &mut dyn StateTxn) -> Result<(), SyncError> {
    let scope = ScopeName::Personal;
    for table in [
        Table::Bases,
        Table::PendingBases,
        Table::Held,
        Table::Deferred,
        Table::Approvals,
        Table::Conflicts,
        Table::SealedFloors,
    ] {
        for row in txn.scan(&RowRange::Scope(table, scope)).await? {
            let key = match &row {
                Row::Base(row) | Row::PendingBase(row) => &row.key,
                Row::Held(row) => &row.key,
                Row::Deferred(row) => &row.key,
                Row::Approval(row) => &row.key,
                Row::Conflict(row) => &row.key,
                Row::SealedFloor(row) => &row.key,
                _ => continue,
            };
            if !key.kind.is_key() {
                txn.delete(&row.key()).await?;
            }
        }
    }
    txn.delete(&RowKey::Outbox(scope)).await?;
    if let Some(Row::Scope(mut row)) = txn.get(&RowKey::Scope(scope)).await? {
        row.cursor = None;
        row.read_kinds.clear();
        txn.put(Row::Scope(row)).await?;
    }
    Ok(())
}

pub(crate) async fn begin(state: &Arc<dyn StateStore>) -> Result<Box<dyn StateTxn>, SyncError> {
    state.begin().await.map_err(SyncError::from)
}

impl ServiceSync {
    pub fn new(parts: ServiceParts) -> Self {
        parts.carrier.service_wakes(&parts.journal);
        Self {
            transport: parts.transport,
            state: parts.state,
            team_adapters: parts.adapters.teams_only(),
            adapters: parts.adapters,
            keys: parts.keys,
            hooks: parts.hooks,
            clock: parts.clock,
            stop: parts.stop,
            leaving: AtomicUsize::new(0),
            signal: ChangeSignal::new(parts.journal.wake().clone()),
            reported: Mutex::default(),
            making_vaults: Mutex::default(),
            keyless_vaults: Mutex::default(),
            journal: parts.journal,
            events: parts.events,
            mode: Mutex::new(parts.mode),
            carrier: parts.carrier,
            queued: Mutex::default(),
            policy_forbids: std::sync::atomic::AtomicBool::new(false),
            stale_move_dropped: std::sync::atomic::AtomicBool::new(false),
            moves_ended: std::sync::atomic::AtomicU64::new(0),
            moving: tokio::sync::Mutex::new(()),
            chosen: std::sync::atomic::AtomicBool::new(false),
            retrying: std::sync::atomic::AtomicBool::new(false),
            session: tokio::sync::Mutex::new(Session::default()),
            status: Mutex::new(SyncStatus {
                provider: Some(Provider::Service),
                phase: SyncPhase::Idle,
                last_pass_ms: None,
                last_synced_ms: None,
                problem: None,
                waiting_approvals: 0,
                conflicts: 0,
                held: 0,
                queued_changes: 0,
                unsynced: Unsynced::NONE,
            }),
            approvals_mark: Mutex::new(approval::tally(std::iter::empty()).mark),
            waiting_logged: Mutex::default(),
            categories: Mutex::new(DeviceCategories::from(&parts.categories)),
            history_window: Mutex::new(None),
            scopes_seen: Mutex::new(Vec::new()),
            transfers: transfers::Transfers::default(),
            follows: parts.follows,
            team_library: team_library::TeamLibrarySlot::default(),
        }
    }

    pub(crate) fn categories(&self) -> DeviceCategories {
        self.categories.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn history_window(&self) -> Option<u32> {
        *self.history_window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Each scope as the last scopes body served it: its policies, whether it takes writes, its role (0051, Scopes;
    // Policies). Empty before the first poll.
    pub fn scopes_seen(&self) -> Vec<ScopeInfo> {
        self.scopes_seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    // A body that changed what the app shows of its scopes tells the app to read them again.
    fn saw_scopes(&self, body: &ScopesBody, served_to: Option<SignInMethod>) {
        self.keys.saw_personal_scope(
            body.scopes.iter().any(|info| info.scope == ScopeName::Personal),
            served_to,
        );
        let changed = {
            let mut seen = self.scopes_seen.lock().unwrap_or_else(PoisonError::into_inner);
            let changed = *seen != body.scopes;
            seen.clone_from(&body.scopes);
            changed
        };
        if changed && let Some(events) = &self.events {
            events.status_changed();
        }
    }

    // The app's history retention, in entries: a snapshot of the history scope takes that many, newest first, and the
    // history view pages back for older ones (0051, Pull; F18).
    pub fn set_history_window(&self, entries: Option<u32>) {
        *self.history_window.lock().unwrap_or_else(PoisonError::into_inner) = entries;
    }

    // The sign-in this engine's state file belongs to.
    pub fn identity(&self) -> &StateIdentity {
        self.state.identity()
    }

    pub fn mode(&self) -> ServiceMode {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Between passes: a move between providers, or the person turning personal sync on or off. Turning it on reads the
    // personal scope again on the next pass, since its kinds were off meanwhile.
    pub async fn set_mode(&self, mode: ServiceMode) {
        let mode = if self.policy_rests() {
            ServiceMode::TeamsOnly
        } else {
            mode
        };
        let leaving = mode == ServiceMode::TeamsOnly;
        if leaving {
            self.leaving.fetch_add(1, Ordering::SeqCst);
        }
        let session = self.session.lock().await;
        let changed = {
            let mut held = self.mode.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *held, mode) != mode
        };
        if leaving {
            self.leaving.fetch_sub(1, Ordering::SeqCst);
        }
        drop(session);
        if changed {
            // The pass below offers it again when a team is left to sync.
            self.signal.offer(false, false);
            self.refresh_counts().await;
            let queued = self.queued_shown();
            self.status_lock().queued_changes = queued;
            if let Some(events) = &self.events {
                events.status_changed();
            }
            self.journal.pass_soon(PassReason::Person);
        }
    }

    fn check_stop(&self) -> Result<(), SyncError> {
        self.stop.check()?;
        if self.switching() || (self.policy_rests() && self.mode() == ServiceMode::Personal) {
            return Err(SyncError::Cancelled);
        }
        Ok(())
    }

    // The managed values forbid personal data on TablePro Sync (0055): it rests for this engine's life, and no move
    // or mode change brings it back, so a move in flight when they changed commits nothing more.
    pub fn forbid_personal(&self) {
        self.policy_forbids.store(true, Ordering::SeqCst);
        self.signal.offer(false, false);
    }

    fn policy_rests(&self) -> bool {
        self.policy_forbids.load(Ordering::SeqCst)
    }

    fn switching(&self) -> bool {
        self.leaving.load(Ordering::SeqCst) > 0
    }

    fn stopping(&self) -> bool {
        self.stop.is_stopped() || self.switching()
    }

    fn queued_shown(&self) -> u32 {
        let queued = self.queued.lock().unwrap_or_else(PoisonError::into_inner);
        let shown: usize = queued
            .iter()
            .filter(|(scope, _)| carries_personal(self.mode(), **scope))
            .map(|(_, count)| *count)
            .sum();
        u32::try_from(shown).unwrap_or(u32::MAX)
    }

    // The stores as the person's decisions reach them: a value the service pulled for personal data while it rests
    // stays out of them.
    fn decided_adapters(&self) -> &Adapters {
        match self.mode() {
            ServiceMode::Personal => &self.adapters,
            ServiceMode::TeamsOnly => &self.team_adapters,
        }
    }

    fn shows(&self, key: &RecordKey) -> bool {
        carries_personal(self.mode(), key.scope)
    }

    fn queue(&self) -> Queue<'_> {
        Queue {
            state: &self.state,
            adapters: self.decided_adapters(),
            fence: self,
        }
    }

    fn conflict_table(&self) -> Conflicts<'_> {
        Conflicts {
            state: &self.state,
            adapters: self.decided_adapters(),
            fence: self,
            held: None,
        }
    }

    // A decision changed the stores and the counts: the app reads them again, and the record goes up soon.
    fn decided(&self, key: &RecordKey) {
        self.conversion_looks_again(key.scope);
        if let Some(kind) = key.kind.known() {
            self.journal.changed(&[JournalEntry {
                kind,
                written: vec![key.record_id.clone()],
                deleted: Vec::new(),
            }]);
        }
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }

    pub fn stop_signal(&self) -> &StopSignal {
        &self.stop
    }

    // Returns once no pass runs and nothing a stopped one began is still landing, a state file commit or a Team Library
    // store call, so after a stop nothing more commits or writes.
    pub async fn idle(&self) {
        drop(self.session.lock().await);
        self.state.settled().await;
        self.team_library_settled().await;
    }

    // Where each store's write path tells what it wrote (0060).
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    pub async fn run_pass(&self, why: PassReason) -> Result<PassReport, SyncError> {
        let mut session = self.session.lock().await;
        self.pass_locked(&mut session, why, None).await
    }

    async fn pass_locked(
        &self,
        session: &mut Session,
        why: PassReason,
        arrival: Option<Arc<Arrival>>,
    ) -> Result<PassReport, SyncError> {
        tracing::debug!(?why, "sync pass");
        // A move back to iCloud, open or done, keeps personal data resting here until the person moves it again, and so
        // does a managed policy that forbids it.
        if self.policy_rests() {
            *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = ServiceMode::TeamsOnly;
        }
        if matches!(
            self.move_row().await,
            Ok(Some(MoveRow {
                target: Provider::ICloud,
                ..
            }))
        ) {
            *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = ServiceMode::TeamsOnly;
        }
        // Whoever runs it, a pass after one the network failed is a retry until the server answers it.
        self.set_phase(if self.retrying.load(Ordering::SeqCst) {
            SyncPhase::Waiting { retry_in_ms: 0 }
        } else {
            SyncPhase::Syncing
        });
        self.before_team_pass().await;
        // An approval poll diffs no store outside the personal scope, so the journal keeps what it named for a pass
        // that does.
        let taken = match why {
            PassReason::ApprovalPoll => JournalIds::default(),
            _ => self.journal.take(),
        };
        let named = why.diffs_named_only().then(|| taken.clone());
        let began = tokio::time::Instant::now();
        let outcome = self.run(session, why, named, arrival).await;
        self.told_the_signal(why, began, &outcome);
        // An approval poll reads no team scope, so it says nothing of the teams' last pull.
        if why != PassReason::ApprovalPoll {
            self.after_team_pass(session, &outcome).await;
        }
        if let Ok(keys) = self.keys.key_state().await {
            self.hooks.read_keys(keys);
        }
        if let Ok(devices) = self.keys.certified_key_devices().await {
            self.hooks.read_roster(devices.into_iter().collect());
        }
        // A device that holds no keys approves none, so its requests read as none.
        let requests = self.keys.approval_requests().await.unwrap_or_default();
        self.hooks
            .read_requests(requests.into_iter().map(|request| request.request).collect());
        if outcome.is_err() {
            self.journal.give_back(taken);
        }
        if let Err(SyncError::Transport(TransportError::DeviceRemoved)) = &outcome {
            crate::api::key_flows::KeyHooks::lock(self.hooks.as_ref(), LockCause::DeviceRemoved);
        }
        self.finish(&outcome, !why.covers_all()).await;
        outcome
    }

    async fn run(
        &self,
        session: &mut Session,
        why: PassReason,
        named: Option<JournalIds>,
        arrival: Option<Arc<Arrival>>,
    ) -> Result<PassReport, SyncError> {
        self.check_stop()?;
        self.refill_stale_file(session).await?;
        let teams_wait = self.finish_leaving().await.err();
        self.check_stop()?;
        if let Some(error) = &teams_wait {
            tracing::warn!(
                code = error.code(),
                "a lost team is still here, so the teams wait for the next pass"
            );
        }
        self.finish_saves_before_pass().await?;
        self.count_recovery_wait().await?;
        self.owe_account_choice().await?;
        self.queue().settle_personal(Earlier::Drop).await?;
        self.queue().finish_decided().await?;
        if teams_wait.is_none() {
            self.ask_kept_tunnels().await?;
        }
        let body = self.poll_scopes(session).await?;
        if self.retrying.swap(false, Ordering::SeqCst) {
            self.set_phase(SyncPhase::Syncing);
        }
        let keyed = self.keys.dpop_key().await?.is_some();
        let approved = body
            .scopes
            .iter()
            .any(|info| info.scope == ScopeName::Personal && info.approved == Some(true));
        let mut ctx = PassCtx {
            body,
            mode: self.mode(),
            arrival,
            keyed,
            stores: HashMap::new(),
            snapshots_done: HashSet::new(),
            new_epoch: false,
            pushed_back: None,
            adopt: Vec::new(),
            locked: false,
            asking: false,
            approved,
            keys_ready: false,
            named,
            approval_poll: why == PassReason::ApprovalPoll,
            person: why == PassReason::Person,
            categories: self.categories(),
            sealed_prints: HashMap::new(),
            awaiting_copies: HashSet::new(),
            sealing: None,
            unsealed_server: false,
            sealed_sent: HashMap::new(),
            keep_replaced: HashSet::new(),
            newly_pinned: HashSet::new(),
            asked_again: HashSet::new(),
            refused_plain: HashSet::new(),
            cut_off: Vec::new(),
            read_to_end: HashSet::new(),
            teams_wait: teams_wait.map(|error| error.code()),
            report: PassReport::default(),
        };
        if let Err(error) = self.keys.settle_held().await {
            tracing::debug!(code = error.code(), "the held account keys wait for the next pass");
        }
        self.read_key_state(&mut ctx).await?;
        self.read_sealing(&mut ctx).await?;
        ctx.report.unsealed_server = ctx.unsealed_server;
        let departed = self.departures_before_pull().await;
        let mut scopes = self.reachable(&ctx);
        // The session's steps and the approval arrive in the personal scope alone (0056), so the sheet's poll costs the
        // scopes body and one pull whatever the teams (0051, Rate limits).
        if ctx.approval_poll {
            scopes.retain(|info| info.scope == ScopeName::Personal);
        } else if let Some(code) = ctx.teams_wait {
            let teams = ctx.body.scopes.iter().map(|info| info.scope);
            ctx.report.skipped.extend(
                teams
                    .filter(|scope| matches!(scope, ScopeName::Team(_)))
                    .map(|scope| (scope, code)),
            );
        }
        self.read_stores(&mut ctx, &scopes).await?;
        // Each scope as the newest scopes body says, which a re-read after an expired cursor may have replaced.
        let names: Vec<ScopeName> = scopes.iter().map(|info| info.scope).collect();
        ctx.report.reached.clone_from(&names);
        for scope in &names {
            if let Some(info) = ctx.body.scopes.iter().find(|info| info.scope == *scope).cloned() {
                self.pull_or_skip(&mut ctx, session, &info).await?;
            }
        }
        self.push_back(&mut ctx).await?;
        self.departures_after_pull(&ctx, &departed).await;
        // A key flow's failure ends the pass only after the rest of it ran, so the records still go up. The sheet's own
        // session moves on at each of its polls (`approval_session`), so its poll resumes no flow.
        let flows = if ctx.approval_poll {
            Ok(())
        } else {
            self.resume_flows().await
        };
        let pushed = self.push_and_write(&mut ctx, session, &names).await;
        match (pushed, flows) {
            (Err(pushed), Err(flow)) => Err(longer_wait(pushed, flow)),
            (pushed, flows) => pushed.and(flows),
        }?;
        self.departures_after_push(&departed).await;
        Ok(ctx.report)
    }

    // The pushes, the stores written and the stop actions; a scope a transfer cut off ends the pass once they ran.
    async fn push_and_write(
        &self,
        ctx: &mut PassCtx,
        session: &mut Session,
        names: &[ScopeName],
    ) -> Result<(), SyncError> {
        for scope in names {
            if let Some(info) = ctx.body.scopes.iter().find(|info| info.scope == *scope).cloned() {
                self.push_rounds(ctx, session, &info).await?;
            }
        }
        if !ctx.approval_poll {
            self.convert_libraries(ctx, names).await?;
        }
        self.write_stores(ctx).await?;
        // A team's stop report goes again on every full pass, so the sheet's poll leaves them to the others.
        if !ctx.approval_poll {
            self.stop_actions(ctx).await?;
        }
        self.transfers.pass_ended(&ctx.body.limits);
        match ctx.cut_off.first() {
            Some((_, error)) => Err(error.clone()),
            None => Ok(()),
        }
    }

    // A team that was skipped or cut off in this pass is one whose rows and keys were not read.
    async fn convert_libraries(&self, ctx: &mut PassCtx, names: &[ScopeName]) -> Result<(), SyncError> {
        for scope in names {
            let left_out = ctx.report.skipped.iter().any(|(skipped, _)| skipped == scope)
                || ctx.cut_off.iter().any(|(cut, _)| cut == scope);
            let info = ctx.body.scopes.iter().find(|info| info.scope == *scope).cloned();
            if let Some(info) = info.filter(|_| !left_out) {
                self.convert_library(ctx, &info).await?;
            }
        }
        Ok(())
    }

    // An expired cursor reads the scopes body again first, so a new epoch behind it refills (0051, `cursor_expired`).
    async fn pull_or_skip(&self, ctx: &mut PassCtx, session: &mut Session, info: &ScopeInfo) -> Result<(), SyncError> {
        let mut pulled = self.pull_scope(ctx, session, info).await;
        if let Err(SyncError::Transport(TransportError::CursorExpired)) = pulled {
            ctx.body = self.poll_scopes(session).await?;
            let Some(fresh) = ctx.body.scopes.iter().find(|held| held.scope == info.scope).cloned() else {
                return Ok(());
            };
            pulled = self.pull_scope(ctx, session, &fresh).await;
        }
        match pulled {
            Err(error) if transfers::cut_off(&error) => {
                ctx.cut_off.push((info.scope, error));
                Ok(())
            }
            Err(error) => match scope_refusal(info.scope, &error) {
                Some(code) => {
                    ctx.report.skipped.push((info.scope, code));
                    Ok(())
                }
                None => Err(error),
            },
            Ok(()) => Ok(()),
        }
    }

    // What outlives the process: the lock the key flows report and the scopes whose key version stopped or ended
    // (0054, `key_versions`), which the hooks hold for the pass as the one gate a flow's calls then move. A personal or
    // history key that stops or ends locks the device, so only a team's row holds a scope's secrets on its own.
    async fn read_key_state(&self, ctx: &mut PassCtx) -> Result<(), SyncError> {
        let state = self.keys.key_state().await;
        let mut stopped = HashMap::new();
        let mut ended = HashMap::new();
        let mut txn = begin(&self.state).await?;
        for row in txn.scan(&RowRange::Table(Table::KeyVersions)).await? {
            let Row::KeyVersion(row) = row else { continue };
            let scope = match row.purpose {
                KeyPurpose::History => ScopeName::History,
                KeyPurpose::Personal | KeyPurpose::Team => row.scope,
            };
            match row.state {
                KeyVersionState::Ok => {}
                KeyVersionState::Stopped => {
                    stopped.insert(scope, row.stopped_cause.unwrap_or(StoppedCause::CatchUp));
                }
                KeyVersionState::Ended => {
                    ended.insert(scope, row.epoch);
                }
            }
        }
        let waits_for_update = holds_keys_back(txn.as_mut(), ScopeName::Personal).await?;
        let missed_epoch = matches!(
            txn.get(&RowKey::Scope(ScopeName::Personal)).await?,
            Some(Row::Scope(row)) if row.epoch.is_some_and(|held| held != ctx.body.epoch)
        );
        drop(txn);
        // A key state that could not be read, as with a locked device store, keeps the lock the hooks hold.
        let lock = match &state {
            Ok(KeyState::Locked { cause }) => Some(*cause),
            Ok(_) => None,
            Err(_) => self.hooks.locked(),
        };
        self.hooks.refresh(lock, stopped, ended);
        ctx.locked = self.hooks.locked().is_some();
        ctx.keys_ready = !ctx.locked && matches!(state, Ok(KeyState::Approved { .. }));
        // The personal scope is where a key object that holds a locked device back goes, or comes to be read, and its
        // row's epoch is the one a recovery names.
        let clears = !matches!(
            self.hooks.locked(),
            Some(LockCause::DeviceRemoved | LockCause::AccountEnded)
        );
        ctx.asking = ((waits_for_update || missed_epoch) && clears)
            || ctx.locked
                && match self.keys.asks_for_approval().await {
                    Ok(asking) => asking,
                    Err(error) => {
                        tracing::debug!(code = error.code(), "a locked device's session could not be read");
                        false
                    }
                };
        Ok(())
    }

    async fn push_rounds(&self, ctx: &mut PassCtx, session: &mut Session, info: &ScopeInfo) -> Result<(), SyncError> {
        let left_out = |ctx: &PassCtx| {
            ctx.report.skipped.iter().any(|(scope, _)| *scope == info.scope)
                || ctx.cut_off.iter().any(|(scope, _)| *scope == info.scope)
        };
        if left_out(ctx) {
            return Ok(());
        }
        let mut info = info.clone();
        for _ in 0..ROUNDS {
            let after = match self.push_scope(ctx, &info).await {
                Err(error) if transfers::cut_off(&error) => {
                    ctx.cut_off.push((info.scope, error));
                    return Ok(());
                }
                Err(error) => match scope_refusal(info.scope, &error) {
                    Some(code) => {
                        ctx.report.skipped.push((info.scope, code));
                        return Ok(());
                    }
                    None => return Err(error),
                },
                Ok(after) => after,
            };
            match after {
                AfterPush::Done => return Ok(()),
                AfterPush::Pull => {}
                AfterPush::NewEpoch | AfterPush::Scopes => {
                    ctx.body = self.poll_scopes(session).await?;
                    let Some(fresh) = ctx.body.scopes.iter().find(|held| held.scope == info.scope) else {
                        return Ok(());
                    };
                    info = fresh.clone();
                }
            }
            self.pull_or_skip(ctx, session, &info).await?;
            // The cursor passed the copy a conflict named, so the next push would meet the same conflict (0105).
            let missed = ctx.awaiting_copies.iter().any(|key| key.scope == info.scope);
            ctx.awaiting_copies.retain(|key| key.scope != info.scope);
            if missed && !left_out(ctx) {
                self.read_again(info.scope).await?;
                self.pull_or_skip(ctx, session, &info).await?;
            }
            if ctx.cut_off.iter().any(|(scope, _)| *scope == info.scope) {
                return Ok(());
            }
            self.push_back(ctx).await?;
        }
        Ok(())
    }

    // Personal and history calls need this device's key, and nothing personal syncs on a locked device. One that asks to
    // be approved again still pulls the personal scope, since its session's steps and the approval arrive there and
    // nowhere else (0056, Rotation, A device left out), and so does one that missed a new epoch (0051, Refill). It
    // opens no record there: each waits, or is read again once it can. The history scope takes no call before approval
    // (0051, Whole-request refusals).
    fn reachable(&self, ctx: &PassCtx) -> Vec<ScopeInfo> {
        let locked = ctx.locked;
        ctx.body
            .scopes
            .iter()
            .filter(|info| match info.scope {
                ScopeName::Team(_) => !self.team_library_off() && ctx.teams_wait.is_none(),
                ScopeName::Personal => ctx.keyed && (!locked || ctx.asking),
                ScopeName::History => {
                    ctx.mode == ServiceMode::Personal && ctx.keyed && !locked && info.approved == Some(true)
                }
            })
            .cloned()
            .collect()
    }
}

// Of a pass's failure and a key flow's, the one the scheduler waits on: the pass's, unless both pass by themselves and
// the flow's server named the longer wait.
fn longer_wait(pass: SyncError, flow: SyncError) -> SyncError {
    if retryable(&pass) && retry_after_ms(&flow) > retry_after_ms(&pass) {
        flow
    } else {
        pass
    }
}
