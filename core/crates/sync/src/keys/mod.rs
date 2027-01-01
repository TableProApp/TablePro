// The end-to-end flows of 0056 over the `api` contracts. `KeyService` is the one type the K7 lanes implement
// `api::key_flows`'s traits on, each in its own files: K7-1 `account*`, `pins*` and `personal*`; K7-2 `approval*`,
// `reset*` and `rotation*`; K7-3 `team*`; K7-4 `restore*` and `stop*`. What every lane shares sits here: the parts
// the service runs on, the drafts a flow keeps between two calls, and the key objects the state file holds.

mod account;
mod account_apply;
mod account_flows;
mod account_genesis;
mod account_replace;
mod account_sign_out;
mod approval;
pub(crate) mod newer_suite;
pub mod personal;
mod personal_envelopes;
mod personal_records;
pub mod pins;
mod pins_alerts;
mod replaced_row;
mod reset;
mod restore;
mod rotation;
mod stop;
mod team;

use std::any::Any;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use tablepro_keys::KeysError;
use tablepro_keys::body::{KeyObject, check_same_object};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, Origin, RequestId, ResetId, TeamId, random_uuid};
use tablepro_keys::record_id::KeyKind;
use tablepro_keys::sas::Comparison;
use tokio::sync::Mutex as AsyncMutex;

use crate::api::device_store::HostDeviceStore;
use crate::api::error::SyncError;
use crate::api::ids::{DeviceRowId, EpochId, IdempotencyKey, KindName, ScopeName};
use crate::api::key_flows::{
    DraftId, KeyHooks, KeyNotice, KeyNoticeKind, NoticeId, PendingReset, Roster, SessionPhase, ShownAs, VaultMaker,
};
use crate::api::state::{
    KeyObjectRow, KeyTrust, KeysSettled, Row, RowKey, RowRange, ScopeRow, Served, StateStore, StateTxn, Table,
};
use crate::api::transport::{
    Change, ChangeOp, ChangeOutcome, DpopKey, Proof, PulledRecord, PushBatch, ServiceTransport, TransportError,
};
use crate::engine::key_base;
use crate::state::integrity::{Reading, rebuild_shown};

pub use account::{AccountObjectsPlan, HeldDeviceKeys, KeptDevice, OwnAccount, ResetKeys};
pub use personal::{CurrentPersonal, ScopeKeyPlan};
pub(crate) use personal_envelopes::keep_taken_envelope;
pub use pins::{IkStanding, PinChange};
pub use replaced_row::{erase_left_sign_in, open_service_state};
// The restore tests' state in memory and the vectors' world, for the unit tests of other modules.
#[cfg(test)]
pub(crate) use restore::tests::{fakes as test_fakes, world as test_world};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MetRotation {
    pub epoch: EpochId,
    pub revision: u64,
}

// Microseconds since the Unix epoch in UTC, as the service's times are (0051, Pull).
pub trait Clock: Send + Sync {
    fn now_us(&self) -> i64;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_us(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_micros()).unwrap_or(i64::MAX))
    }
}

// What a `KeyService` runs on, for one (origin, account, device row) on TablePro Sync.
pub struct KeyServiceParts {
    pub origin: Origin,
    pub account: AccountId,
    pub device_row: DeviceRowId,
    pub state: Arc<dyn StateStore>,
    pub device_store: Arc<dyn HostDeviceStore>,
    pub transport: Arc<dyn ServiceTransport>,
    pub hooks: Arc<dyn KeyHooks>,
    pub clock: Arc<dyn Clock>,
}

pub struct KeyService {
    origin: Origin,
    account: AccountId,
    device_row: DeviceRowId,
    state: Arc<dyn StateStore>,
    device_store: Arc<dyn HostDeviceStore>,
    transport: Arc<dyn ServiceTransport>,
    hooks: Arc<dyn KeyHooks>,
    clock: Arc<dyn Clock>,
    drafts: Drafts,
    // One key flow or `apply_*` call changes the key tables at a time.
    serial: AsyncMutex<()>,
    notices: Mutex<Vec<KeyNotice>>,
    rosters: Rosters,
    // A stale file takes no wrap or envelope and writes no secret until its rebuild has seen every anchored pin and
    // version (0054, A stale file).
    rebuilding: AtomicBool,
    // A file opened with no anchor handles no secret until an approval or a recovery applies (0054, A stale file).
    unanchored: AtomicBool,
    // The held account key objects were judged once since the start.
    settled_held: AtomicBool,
    // Other devices' resets as pulls served them this session: the times the server serves beside each `key.reset`,
    // which `key_objects` does not keep, and how each ended (0064).
    served_resets: Mutex<HashMap<ResetId, PendingReset>>,
    // Teams whose rotation on a roster read the server refused, which this session backs off from.
    refused_rotations: Mutex<HashMap<TeamId, team::RefusedRotation>>,
    // Each approval session's comparison until its reveal. Only memory holds r_N before it is revealed, so a restart
    // ends a session that has not reached it (0056, Approving a device).
    comparisons: Mutex<HashMap<RequestId, Comparison>>,
    // N's sessions whose approval applied and that N took back, with how each now reads: the row keeps only that
    // the session was cancelled, so an older build still reads it (0102).
    taken_back: Mutex<HashMap<RequestId, SessionPhase>>,
    // Where each team's last rotation from this device applied, which met the team's `rotation_due` mark.
    met_rotations: Mutex<HashMap<TeamId, MetRotation>>,
    // Whom this person put in a team and compared before, until the next roster read there.
    added: Mutex<BTreeSet<(TeamId, AccountId)>>,
    // Whom the app showed as the Owner of each vault this device starts the key of. Gone with the app, and then the
    // person compares the Owner again (0160).
    owners_shown: Mutex<HashMap<TeamId, ShownAs>>,
    // The last scopes body listed no personal scope: the plan gives no keys and the account never had any (0051, Gates).
    personal_unlisted: AtomicBool,
    // A restore lost this device's approval, which nothing puts back (0051, After a restore). Each push-back says so
    // again, since the refill stays open while it holds.
    approval_lost: AtomicBool,
    epochs_left: Mutex<HashMap<ScopeName, EpochId>>,
    // The last scopes body was served to a license key's sign-in (0112).
    license_key_sign_in: AtomicBool,
    // The key devices a push-back set kept that the server refused once their rows released them, in the epoch it
    // pushed back for. No row takes a released key device again within an epoch, so every later plan in it leaves them
    // out whatever a listing says, and planning again ends. Another restore can give a row its key device back.
    released_key_devices: Mutex<(Option<EpochId>, HashSet<KeyDeviceId>)>,
    // Each own reset whose lost proposal asked the person to step up this session: the personal epoch it asked in, and
    // whether the person dismissed the notice, which then stays dismissed until another restore (0106).
    step_up_asks: Mutex<HashMap<ResetId, reset::StepUpAsk>>,
}

impl KeyService {
    pub fn new(parts: KeyServiceParts) -> Self {
        let unanchored = parts.state.opened().key_tables == KeyTrust::Unanchored;
        let rebuilding = matches!(parts.state.opened().key_tables, KeyTrust::Rebuild { .. });
        Self {
            origin: parts.origin,
            account: parts.account,
            device_row: parts.device_row,
            state: parts.state,
            device_store: parts.device_store,
            transport: parts.transport,
            hooks: parts.hooks,
            clock: parts.clock,
            drafts: Drafts::default(),
            serial: AsyncMutex::new(()),
            notices: Mutex::new(Vec::new()),
            unanchored: AtomicBool::new(unanchored),
            rosters: Rosters::default(),
            rebuilding: AtomicBool::new(rebuilding),
            settled_held: AtomicBool::new(false),
            served_resets: Mutex::new(HashMap::new()),
            refused_rotations: Mutex::new(HashMap::new()),
            comparisons: Mutex::new(HashMap::new()),
            taken_back: Mutex::new(HashMap::new()),
            met_rotations: Mutex::new(HashMap::new()),
            added: Mutex::new(BTreeSet::new()),
            owners_shown: Mutex::default(),
            personal_unlisted: AtomicBool::new(false),
            approval_lost: AtomicBool::new(false),
            epochs_left: Mutex::default(),
            license_key_sign_in: AtomicBool::new(false),
            released_key_devices: Mutex::new((None, HashSet::new())),
            step_up_asks: Mutex::new(HashMap::new()),
        }
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub(crate) fn served_resets(&self) -> MutexGuard<'_, HashMap<ResetId, PendingReset>> {
        lock(&self.served_resets)
    }

    pub(crate) fn refused_rotations(&self) -> MutexGuard<'_, HashMap<TeamId, team::RefusedRotation>> {
        lock(&self.refused_rotations)
    }

    pub(crate) fn comparisons(&self) -> MutexGuard<'_, HashMap<RequestId, Comparison>> {
        lock(&self.comparisons)
    }

    pub(crate) fn taken_back(&self) -> MutexGuard<'_, HashMap<RequestId, SessionPhase>> {
        lock(&self.taken_back)
    }

    pub(crate) fn added(&self) -> MutexGuard<'_, BTreeSet<(TeamId, AccountId)>> {
        lock(&self.added)
    }

    pub(crate) fn owners_shown(&self) -> MutexGuard<'_, HashMap<TeamId, ShownAs>> {
        lock(&self.owners_shown)
    }

    pub(crate) fn met_rotations(&self) -> MutexGuard<'_, HashMap<TeamId, MetRotation>> {
        lock(&self.met_rotations)
    }

    // The key devices refused as released in `epoch`; none once the server is in another.
    pub(crate) fn released_key_devices(
        &self,
        epoch: EpochId,
    ) -> MutexGuard<'_, (Option<EpochId>, HashSet<KeyDeviceId>)> {
        let mut released = lock(&self.released_key_devices);
        if released.0 != Some(epoch) {
            *released = (Some(epoch), HashSet::new());
        }
        released
    }

    pub fn account(&self) -> AccountId {
        self.account
    }

    pub fn device_row(&self) -> &DeviceRowId {
        &self.device_row
    }

    pub fn state(&self) -> &Arc<dyn StateStore> {
        &self.state
    }

    pub fn device_store(&self) -> &Arc<dyn HostDeviceStore> {
        &self.device_store
    }

    pub fn transport(&self) -> &Arc<dyn ServiceTransport> {
        &self.transport
    }

    pub fn hooks(&self) -> &Arc<dyn KeyHooks> {
        &self.hooks
    }

    pub fn now_us(&self) -> i64 {
        self.clock.now_us()
    }

    pub fn drafts(&self) -> &Drafts {
        &self.drafts
    }

    pub fn rosters(&self) -> &Rosters {
        &self.rosters
    }

    // Held for the whole of a flow or an `apply_*` call, so two never interleave their reads and writes.
    pub async fn serialized(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.serial.lock().await
    }

    pub async fn begin(&self) -> Result<Box<dyn StateTxn>, SyncError> {
        Ok(self.state.begin().await?)
    }

    pub fn is_unanchored(&self) -> bool {
        self.unanchored.load(Ordering::SeqCst)
    }

    // An approval, a recovery or a genesis applied, so the device holds keys again under what it verified since. The
    // anchor stops owing it only through the commit that applied it (`StateTxn::settle_keys`).
    pub(crate) fn clear_unanchored(&self) {
        self.unanchored.store(false, Ordering::SeqCst);
        self.withdraw_lock_notices();
    }

    // This device adopted its own recovery, approval, genesis or reset activation: the lock notices a pull raised
    // before the adoption no longer hold.
    pub(crate) fn withdraw_lock_notices(&self) {
        self.approval_lost.store(false, Ordering::SeqCst);
        let withdrawn = {
            let mut notices = lock(&self.notices);
            let before = notices.len();
            notices.retain(|notice| !matches!(notice.kind, KeyNoticeKind::Locked { .. }));
            notices.len() != before
        };
        if withdrawn {
            self.hooks.resume_scope(ScopeName::Personal);
        }
    }

    pub(crate) fn approval_lost(&self) -> bool {
        self.approval_lost.load(Ordering::SeqCst)
    }

    pub(crate) fn set_approval_lost(&self, lost: bool) {
        if self.approval_lost.swap(lost, Ordering::SeqCst) != lost {
            self.hooks.pass_soon();
        }
    }

    pub(crate) fn personal_unlisted(&self) -> bool {
        self.personal_unlisted.load(Ordering::SeqCst)
    }

    pub(crate) fn served_license_key(&self) -> bool {
        self.license_key_sign_in.load(Ordering::SeqCst)
    }

    pub fn is_rebuilding(&self) -> bool {
        self.rebuilding.load(Ordering::SeqCst)
    }

    // The rebuild of a stale file's key tables has seen every anchored pin and version.
    pub(crate) fn rebuilt(&self) {
        self.rebuilding.store(false, Ordering::SeqCst);
    }

    // Ends a stale file's rebuild once the server shows every pin and version its anchor holds of the scopes the
    // device reads (0054, A stale file). Run at the end of a pass, when every team the pass read has its roster, so a
    // team pulled later in the same pass is never passed over. The caller holds the serial lock.
    pub(crate) async fn check_rebuild(&self) -> Result<(), SyncError> {
        if !self.is_rebuilding() {
            return Ok(());
        }
        let KeyTrust::Rebuild { checkpoint } = &self.state.opened().key_tables else {
            return Ok(());
        };
        let reading = Reading {
            teams: self
                .rosters
                .all()
                .into_iter()
                .map(|(team, roster)| (team, roster.members.iter().map(|member| member.account).collect()))
                .collect(),
        };
        let mut txn = self.begin().await?;
        if !rebuild_shown(txn.as_mut(), &self.origin, self.account, checkpoint, &reading).await? {
            return Ok(());
        }
        // The teams take the wraps their pulls kept while the rebuild took none, in the commit that ends it.
        let mut judged = Vec::new();
        for team in key_teams(txn.as_mut()).await? {
            judged.push(self.judge_team(txn.as_mut(), team).await?);
        }
        // The anchor stops owing the rebuild only once this commit lands, so a restart before it rebuilds again.
        txn.settle_keys(KeysSettled::Rebuilt);
        txn.commit().await?;
        self.rebuilt();
        for judged in &judged {
            self.tell_judged(judged).await?;
        }
        // The envelopes held while the tables rebuilt are read again.
        self.hooks.pass_soon();
        Ok(())
    }

    // Records a notice for `notices` and tells the app. Every lane raises its notices here.
    pub fn raise_notice(&self, kind: KeyNoticeKind) -> Result<NoticeId, SyncError> {
        let notice = KeyNotice {
            id: NoticeId(random_uuid()?),
            kind,
        };
        lock(&self.notices).push(notice.clone());
        self.hooks.notice(notice.clone());
        Ok(notice.id)
    }

    pub fn held_notices(&self) -> Vec<KeyNotice> {
        lock(&self.notices).clone()
    }

    pub(crate) fn clear_notices(&self) {
        lock(&self.notices).clear();
    }

    pub fn dismiss(&self, notice: NoticeId) -> bool {
        // The step-up asks first, as a pass that raises one takes them, so no pass raises it again between the notice
        // going and the mark that keeps it dismissed.
        let mut asks = lock(&self.step_up_asks);
        let dismissed = {
            let mut notices = lock(&self.notices);
            let at = notices.iter().position(|held| held.id == notice);
            at.map(|at| notices.remove(at))
        };
        let Some(dismissed) = dismissed else {
            return false;
        };
        if let KeyNoticeKind::ResetWaitsForStepUp { reset } = dismissed.kind
            && let Some(ask) = asks.get_mut(&reset)
        {
            ask.dismissed = true;
        }
        true
    }

    // A key object at its id in a scope, as `key_objects` holds it.
    pub async fn held_object(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        kind: KeyKind,
        record_id: &str,
    ) -> Result<Option<HeldObject>, SyncError> {
        let key = RowKey::KeyObject(scope, KindName::parse(kind.name())?, record_id.to_owned());
        match txn.get(&key).await? {
            Some(Row::KeyObject(row)) => HeldObject::of(&row).map(Some),
            _ => Ok(None),
        }
    }

    // Every key object of one kind in a scope, in record id order.
    pub async fn held_objects(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        kind: KeyKind,
    ) -> Result<Vec<HeldObject>, SyncError> {
        let range = RowRange::ScopeKind(Table::KeyObjects, scope, KindName::parse(kind.name())?);
        txn.scan(&range)
            .await?
            .iter()
            .filter_map(|row| match row {
                Row::KeyObject(row) => Some(HeldObject::of(row)),
                _ => None,
            })
            .collect()
    }

    // A key object in force at its id: served by the server, or written by this device and applied. A candidate that
    // never applied counts for nothing, since it gives way to what the server serves (0054, `key_objects`).
    pub async fn applied_object(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        kind: KeyKind,
        record_id: &str,
    ) -> Result<Option<KeyObject>, SyncError> {
        Ok(self
            .held_object(txn, scope, kind, record_id)
            .await?
            .filter(|held| held.applied)
            .map(|held| held.object))
    }

    pub async fn applied_objects(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        kind: KeyKind,
    ) -> Result<Vec<KeyObject>, SyncError> {
        Ok(self
            .held_objects(txn, scope, kind)
            .await?
            .into_iter()
            .filter(|held| held.applied)
            .map(|held| held.object)
            .collect())
    }

    // Keeps a key object served or written. Every key kind is create-only: another object at the id of an applied one
    // is `keys.conflict`, while this device's own candidate gives way to what the server serves (0054, `key_objects`).
    pub async fn hold_object(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        object: &KeyObject,
        applied: bool,
    ) -> Result<(), SyncError> {
        self.hold(txn, scope, object, applied, None).await
    }

    // Keeps a key object a pull served, with the server's times, so a restart reads them as they were (0066,
    // `key_objects.served`).
    pub async fn hold_served(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        object: &KeyObject,
        record: &PulledRecord,
    ) -> Result<(), SyncError> {
        self.hold(txn, scope, object, true, served_of(record)).await
    }

    // The server's times for a key object a pull served, once this device holds it in force (0066,
    // `key_objects.served`).
    pub(crate) async fn note_served(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        object: &KeyObject,
        record: &PulledRecord,
    ) -> Result<(), SyncError> {
        let key = RowKey::KeyObject(scope, KindName::parse(object.id.kind().name())?, object.id.to_wire());
        if let Some(Row::KeyObject(row)) = txn.get(&key).await?
            && row.applied
            && row.fields == object.fields_json()
        {
            let times = later_times(row.served, served_of(record));
            if times != row.served {
                txn.put(Row::KeyObject(KeyObjectRow { served: times, ..row })).await?;
            }
        }
        Ok(())
    }

    async fn hold(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        object: &KeyObject,
        applied: bool,
        served: Option<Served>,
    ) -> Result<(), SyncError> {
        let kind = KindName::parse(object.id.kind().name())?;
        let record_id = object.id.to_wire();
        let fields = object.fields_json();
        let key = RowKey::KeyObject(scope, kind.clone(), record_id.clone());
        let held = match txn.get(&key).await? {
            Some(Row::KeyObject(row)) => Some(row),
            _ => None,
        };
        let row = match held {
            None => KeyObjectRow {
                scope,
                kind,
                record_id,
                fields,
                applied,
                served,
            },
            Some(row) => {
                let same = check_same_object(
                    row.kind.as_str(),
                    &row.record_id,
                    row.fields.as_bytes(),
                    kind.as_str(),
                    &record_id,
                    fields.as_bytes(),
                )
                .is_ok();
                let times = later_times(row.served, served);
                match (same, row.applied, applied) {
                    (true, true, _) if times == row.served => return Ok(()),
                    (true, false, false) => return Ok(()),
                    (true, _, _) => KeyObjectRow {
                        applied: true,
                        served: times,
                        ..row
                    },
                    (false, true, _) => return Err(KeysError::Conflict.into()),
                    (false, false, _) => KeyObjectRow {
                        scope,
                        kind,
                        record_id,
                        fields,
                        applied,
                        served,
                    },
                }
            }
        };
        txn.put(Row::KeyObject(row)).await?;
        Ok(())
    }

    // Removes this device's own candidates that never applied, as a change set the server refused leaves them.
    pub async fn drop_candidates(
        &self,
        txn: &mut dyn StateTxn,
        scope: ScopeName,
        objects: &[KeyObject],
    ) -> Result<(), SyncError> {
        for object in objects {
            let key = RowKey::KeyObject(scope, KindName::parse(object.id.kind().name())?, object.id.to_wire());
            if let Some(Row::KeyObject(row)) = txn.get(&key).await?
                && !row.applied
            {
                txn.delete(&key).await?;
            }
        }
        Ok(())
    }

    // A key call named an epoch the server has left: a pass reads the new one, and the next try names it. One pass per
    // epoch left, since a pass that could not read the new one sends its queued calls in the same epoch again.
    fn read_epoch_soon(&self, scope: ScopeName, left: EpochId) {
        if lock(&self.epochs_left).insert(scope, left) != Some(left) {
            self.hooks().pass_soon();
        }
    }

    // One change set as one push, applied whole or not at all (0051, Change sets), under the epoch the scope holds.
    // What applied keeps its base, so a push-back after a restore judges what the server holds by it (0051, After a
    // restore).
    pub async fn push_change_set(
        &self,
        scope: ScopeName,
        changes: Vec<Change>,
        proof: DpopKey,
    ) -> Result<Vec<ChangeOutcome>, SyncError> {
        let epoch = {
            let mut txn = self.begin().await?;
            match txn.get(&RowKey::Scope(scope)).await? {
                Some(Row::Scope(row)) => row.epoch,
                _ => None,
            }
        }
        .ok_or(SyncError::NotAllowed {
            what: "push before the scope is read",
        })?;
        let batch = PushBatch {
            scope,
            epoch: Some(epoch),
            idempotency_key: Some(IdempotencyKey::parse(&random_uuid()?.to_string())?),
            changes: changes.clone(),
            proof: Proof::Dpop(proof),
        };
        let answer = self.transport.push(batch).await.inspect_err(|error| {
            if *error == TransportError::EpochChanged {
                self.read_epoch_soon(scope, epoch);
            }
        })?;
        if answer.outcomes.len() != changes.len() {
            return Err(SyncError::Malformed { what: "push answer" });
        }
        let bases: Vec<_> = changes
            .iter()
            .zip(&answer.outcomes)
            .filter_map(|(change, outcome)| key_base(scope, epoch, change, outcome))
            .collect();
        if !bases.is_empty() {
            let mut txn = self.begin().await?;
            for base in bases {
                txn.put(Row::Base(base)).await?;
            }
            txn.commit().await?;
        }
        Ok(answer.outcomes)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// A key object as `key_objects` holds it: parsed, with the exact `fields` text, whether it is in force and the times
// the server served it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldObject {
    pub object: KeyObject,
    pub fields: String,
    pub applied: bool,
    pub served: Option<Served>,
}

impl HeldObject {
    fn of(row: &KeyObjectRow) -> Result<Self, SyncError> {
        Ok(Self {
            object: KeyObject::parse(row.kind.as_str(), &row.record_id, row.fields.as_bytes())?,
            fields: row.fields.clone(),
            applied: row.applied,
            served: row.served,
        })
    }
}

// The server's times a pull serves beside a key object, never in its fields (0051, Pull).
pub(crate) fn served_of(record: &PulledRecord) -> Option<Served> {
    record.service.as_ref().map(|meta| Served {
        taken_at_us: meta.taken_at_us,
        held_until_us: meta.held_until_us,
    })
}

// What a key object keeps of the times served for it: the newest `taken_at`, and a `held_until` a server may lengthen
// but never shorten.
fn later_times(held: Option<Served>, served: Option<Served>) -> Option<Served> {
    match (held, served) {
        (Some(held), Some(served)) => Some(Served {
            taken_at_us: served.taken_at_us,
            held_until_us: held.held_until_us.max(served.held_until_us),
        }),
        (held, served) => served.or(held),
    }
}

// The create change of a key object: no base, its `fields` as the patch (0051, Push).
pub fn create_change(object: &KeyObject) -> Result<Change, SyncError> {
    let fields: Value =
        serde_json::from_str(&object.fields_json()).map_err(|_| SyncError::Malformed { what: "key object" })?;
    Ok(Change {
        kind: KindName::parse(object.id.kind().name())?,
        record_id: object.id.to_wire(),
        base: None,
        op: ChangeOp::Write {
            patch: fields.clone(),
            fields,
        },
        keep_replaced: false,
    })
}

// Each team's last roster read once its pull was caught up (0051, `members`): a server assertion, never a holder check.
#[derive(Debug, Default)]
pub struct Rosters(Mutex<HashMap<TeamId, Roster>>);

impl Rosters {
    pub fn get(&self, team: TeamId) -> Option<Roster> {
        lock(&self.0).get(&team).cloned()
    }

    pub fn put(&self, team: TeamId, roster: Roster) {
        lock(&self.0).insert(team, roster);
    }

    pub(crate) fn forget_maker(&self, team: TeamId) {
        if let Some(roster) = lock(&self.0).get_mut(&team) {
            *roster = roster.clone().made_by(VaultMaker::Unread);
        }
    }

    pub fn all(&self) -> Vec<(TeamId, Roster)> {
        lock(&self.0)
            .iter()
            .map(|(team, roster)| (*team, roster.clone()))
            .collect()
    }
}

// Every team the key tables hold a version row or a key object of.
pub(crate) async fn key_teams(txn: &mut dyn StateTxn) -> Result<Vec<TeamId>, SyncError> {
    let mut teams = Vec::new();
    for table in [Table::KeyVersions, Table::KeyObjects] {
        for row in txn.scan(&RowRange::Table(table)).await? {
            let scope = match &row {
                Row::KeyVersion(row) => row.scope,
                Row::KeyObject(row) => row.scope,
                _ => continue,
            };
            if let ScopeName::Team(team) = scope
                && !teams.contains(&team)
            {
                teams.push(team);
            }
        }
    }
    Ok(teams)
}

// A roster speaks for the epoch the device synced the team in: the one its scope row adopted, with no refill against
// a newer one under way. One read in an earlier epoch, or while a refill has not been adopted, decides nothing (0051,
// `members`; After a restore).
pub(crate) fn roster_in_epoch(roster: &Roster, scope: &ScopeRow) -> bool {
    roster.caught_up() && !scope.refill && scope.epoch.is_some() && roster.epoch() == scope.epoch
}

impl KeyService {
    // What a file with no anchor held of the keys (0054, A stale file). A vault whose version goes is joined again on an
    // answer from after this only (0163).
    pub(crate) async fn drop_unanchored(&self, txn: &mut dyn StateTxn) -> Result<(), SyncError> {
        for table in [
            Table::KeyPins,
            Table::KeyVersions,
            Table::KeyDevicePins,
            Table::KeyEnvelopes,
        ] {
            for row in txn.scan(&RowRange::Table(table)).await? {
                if let Row::KeyVersion(row) = &row
                    && let ScopeName::Team(team) = row.scope
                {
                    self.rosters().forget_maker(team);
                }
                txn.delete(&row.key()).await?;
            }
        }
        Ok(())
    }

    // The team's roster when it speaks for the epoch the device is in.
    pub(crate) async fn current_roster(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<Option<Roster>, SyncError> {
        let Some(roster) = self.rosters().get(team) else {
            return Ok(None);
        };
        let in_epoch = match txn.get(&RowKey::Scope(ScopeName::Team(team))).await? {
            Some(Row::Scope(scope)) => roster_in_epoch(&roster, &scope),
            _ => false,
        };
        Ok(in_epoch.then_some(roster))
    }
}

// What a flow keeps between two calls, by draft id: a recovery key shown and not yet typed back, a review, a session.
// Each lane stores its own type and takes it back by the same type; another type at the id is `sync.unknown`.
#[derive(Default)]
pub struct Drafts {
    held: Mutex<HashMap<DraftId, Box<dyn Any + Send>>>,
}

impl Drafts {
    fn lock(&self) -> MutexGuard<'_, HashMap<DraftId, Box<dyn Any + Send>>> {
        lock(&self.held)
    }

    pub fn put<T: Any + Send>(&self, value: T) -> Result<DraftId, SyncError> {
        let id = DraftId(random_uuid()?);
        self.lock().insert(id, Box::new(value));
        Ok(id)
    }

    pub fn take<T: Any + Send>(&self, id: DraftId) -> Result<T, SyncError> {
        let mut held = self.lock();
        if !held.get(&id).is_some_and(|value| value.is::<T>()) {
            return Err(SyncError::Unknown { what: "draft" });
        }
        held.remove(&id)
            .and_then(|value| value.downcast::<T>().ok())
            .map(|value| *value)
            .ok_or(SyncError::Unknown { what: "draft" })
    }

    // Runs `f` on the draft in place, leaving it held.
    pub fn with<T: Any + Send, R>(&self, id: DraftId, f: impl FnOnce(&mut T) -> R) -> Result<R, SyncError> {
        let mut held = self.lock();
        let value = held
            .get_mut(&id)
            .and_then(|value| value.downcast_mut::<T>())
            .ok_or(SyncError::Unknown { what: "draft" })?;
        Ok(f(value))
    }

    pub fn remove(&self, id: DraftId) {
        self.lock().remove(&id);
    }

    // Sign Out drops every draft, and with them any recovery key a flow still held; so does a service that closes.
    pub fn clear(&self) {
        self.lock().clear();
    }
}

// A roster as a pull that caught up after its scopes body leaves it, or as one read before that when `caught_up` is
// false, from a body whose current epoch is `epoch`.
#[cfg(test)]
pub(crate) fn test_roster(
    team: TeamId,
    members: Vec<crate::api::scopes::TeamMember>,
    role: Option<crate::api::scopes::Role>,
    rotation_due: bool,
    caught_up: bool,
    epoch: crate::api::ids::EpochId,
) -> Roster {
    let scope = ScopeName::Team(team);
    let info = crate::api::scopes::ScopeInfo {
        scope,
        role,
        horizon: 0,
        epochs: vec![crate::api::scopes::LineageEpoch {
            id: epoch,
            kept_revision: 0,
        }],
        writable: true,
        policies: crate::api::scopes::ScopePolicies::default(),
        quota: None,
        rotation_due,
        members,
        stopped: Vec::new(),
        approved: None,
        library: None,
        live_editing: false,
        team: None,
        name: None,
    };
    let page = crate::api::transport::PulledPage {
        records: Vec::new(),
        cursor: None,
        changes_cursor: None,
        caught_up: true,
        unread: Vec::new(),
    };
    let pull = crate::api::key_flows::CaughtUp::from_page(scope, &page).filter(|_| caught_up);
    Roster::of(&info, pull)
}
