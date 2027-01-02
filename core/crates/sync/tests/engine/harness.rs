// Devices over the in-memory `/v2` server: each with its state file, its stores as in-memory adapters, and the engine.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, Origin, TeamId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_keys::keys::Ed25519Seed;
use tablepro_records::Kind;
use tablepro_sync::api::adapter::{LocalChange, LocalRecord, LocalRecords, RecordAdapter, StoreStamp};
use tablepro_sync::api::control::{ConflictChoice, RecordApproval, SyncControl};
use tablepro_sync::api::device_store::HostDeviceStore;
use tablepro_sync::api::error::{AdapterError, StateError, SyncError};
use tablepro_sync::api::events::{EventStream, NoStream};
use tablepro_sync::api::ids::{ChangeTag, DeviceRowId, IdempotencyKey, KindName, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountDevice, AccountFlows, ApprovalFlows, ApprovalRequest, ArrivalOrder, DeviceFlows, KeyApplied, KeyArrival,
    KeyChangeSet, KeyState, LockCause, OpenedEnvelope, OpenedRecords, PushBackVerdict, RecordBody, RecordIds,
    RecordToOpen, RecordToSeal, ResetFlows, RestoreFlows, Roster, SealedOut, StopAction, StopFlows, TeamFlows,
};
use tablepro_sync::api::scopes::ScopesAnswer;
use tablepro_sync::api::state::{
    Committed, KeysSettled, Opened, Row, RowKey, RowRange, Standing, StateFiles, StateIdentity, StateStore, StateTxn,
};
use tablepro_sync::api::transport::{
    Change, ChangeOp, ChangeOutcome, ClearedKeyDevice, DeletedReason, DpopKey, Proof, PullRequest, PulledPage,
    PushAnswer, PushBatch, RowKeyDevice, ServiceTransport, Transport, TransportError,
};
use tablepro_sync::engine::{Adapters, Clock, EngineEvents, EngineHooks, Journal, QueryCarrier, StopSignal, Wake};
use tablepro_sync::live::Follow;
use tablepro_sync::service::{PassReport, ServiceMode, ServiceParts, ServiceSync};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::service::{ScopeOwner, StoredRecord};
use tablepro_sync_testing::{FakeClient, FakeDeviceStore, FakeServer, MemoryStateFiles, TestPersonalKeys};
use uuid::Uuid;

pub const ACCOUNT: &str = "019A6B2E-8F3C-7D41-B2A5-6C0E9F14D7B8";

pub fn account() -> AccountId {
    AccountId::from_wire(ACCOUNT).unwrap()
}

pub fn origin() -> Origin {
    Origin::parse("https://sync.example.com").unwrap()
}

pub fn id(n: u8) -> String {
    format!("6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C{n:02X}")
}

pub fn identity(row: &str) -> StateIdentity {
    StateIdentity::Service {
        origin: origin(),
        sign_in: "sign-in".to_owned(),
        account: account(),
        device_row: DeviceRowId(row.to_owned()),
    }
}

pub fn personal() -> ScopeOwner {
    ScopeOwner::Personal(account())
}

// The test account's personal keys at a newest version and a root, as every device of it holds them.
pub fn personal_keys(newest: u32, root: u32) -> TestPersonalKeys {
    let mut keys = TestPersonalKeys::new(origin(), account());
    keys.newest = Version::new(newest).unwrap();
    keys.root = Version::new(root).unwrap();
    keys
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// One store file, which every kind it holds shares: its generation and write sequence.
#[derive(Debug)]
pub struct StoreFile {
    stamp: Mutex<StoreStamp>,
}

impl StoreFile {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            stamp: Mutex::new(StoreStamp {
                generation: Uuid::new_v4(),
                sequence: 0,
            }),
        })
    }

    fn advance(&self) {
        lock(&self.stamp).sequence += 1;
    }

    pub fn stamp(&self) -> StoreStamp {
        *lock(&self.stamp)
    }

    // The file put back from a backup: another generation.
    pub fn restored(&self) {
        let mut stamp = lock(&self.stamp);
        stamp.generation = Uuid::new_v4();
        stamp.sequence = 0;
    }
}

#[derive(Default)]
struct Held {
    records: BTreeMap<String, (Value, Standing)>,
    unreadable: Vec<String>,
    // What `hide` took out of `records`, given back by `show`.
    hidden: BTreeMap<String, (Value, Standing)>,
    tombstones: Vec<String>,
    applies: Vec<Vec<LocalChange>>,
}

impl Held {
    fn local(&self) -> LocalRecords {
        LocalRecords {
            records: self
                .records
                .iter()
                .map(|(id, (fields, standing))| LocalRecord {
                    record_id: id.clone(),
                    fields: fields.clone(),
                    standing: *standing,
                })
                .collect(),
            unreadable: self.unreadable.clone(),
            tombstones: self.tombstones.clone(),
        }
    }

    fn apply(&mut self, changes: Vec<LocalChange>) {
        for change in &changes {
            match change {
                LocalChange::Put { record_id, fields } => {
                    let standing = self
                        .records
                        .get(record_id)
                        .map_or(Standing::Syncs, |(_, standing)| *standing);
                    self.records.insert(record_id.clone(), (fields.clone(), standing));
                }
                LocalChange::Delete { record_id } => {
                    self.records.remove(record_id);
                }
            }
        }
        self.applies.push(changes);
    }
}

// A kind's store in memory: local edits through `put` and `remove` in the scope the device registered it for, what a
// pull settles through `apply`. The kind's records of any other scope it syncs in are kept apart.
pub struct MemoryAdapter {
    kind: Kind,
    name: String,
    file: Arc<StoreFile>,
    home: Mutex<ScopeName>,
    held: Mutex<Held>,
    elsewhere: Mutex<std::collections::HashMap<ScopeName, Held>>,
    on_apply: Mutex<Option<Box<dyn Fn() + Send>>>,
    // Ids whose pulled change the store cannot take: a write that touches one fails whole.
    refused_values: Mutex<std::collections::HashSet<String>>,
    // A store with no identity of its own, as the device's secret store, never puts its kind into refill.
    refills: AtomicBool,
}

impl MemoryAdapter {
    pub fn new(kind: Kind, name: &str, file: Arc<StoreFile>) -> Arc<Self> {
        Arc::new(Self {
            kind,
            name: name.to_owned(),
            file,
            home: Mutex::new(ScopeName::Personal),
            held: Mutex::default(),
            elsewhere: Mutex::default(),
            on_apply: Mutex::new(None),
            refused_values: Mutex::default(),
            refills: AtomicBool::new(true),
        })
    }

    pub fn without_identity(&self) {
        self.refills.store(false, Ordering::SeqCst);
    }

    fn home(&self) -> ScopeName {
        *lock(&self.home)
    }

    pub fn register(&self, scope: ScopeName) {
        *lock(&self.home) = scope;
    }

    pub fn put(&self, id: &str, fields: Value) {
        lock(&self.held)
            .records
            .insert(id.to_owned(), (fields, Standing::Syncs));
        self.file.advance();
    }

    pub fn put_local_only(&self, id: &str, fields: Value) {
        lock(&self.held)
            .records
            .insert(id.to_owned(), (fields, Standing::LocalOnly));
        self.file.advance();
    }

    pub fn remove(&self, id: &str) {
        lock(&self.held).records.remove(id);
        self.file.advance();
    }

    // The store cannot keep a value for this id, as a build that does not know it would; false takes it again.
    pub fn refuse_value(&self, id: &str, refused: bool) {
        let mut values = lock(&self.refused_values);
        if refused {
            values.insert(id.to_owned());
        } else {
            values.remove(id);
        }
    }

    // A copy the store still holds and can no longer read, as one a newer build rewrote.
    pub fn make_unreadable(&self, id: &str) {
        let mut held = lock(&self.held);
        held.records.remove(id);
        held.unreadable.push(id.to_owned());
    }

    // A create-once entry the person deleted: a tombstone the store keeps until it is pushed.
    pub fn delete_entry(&self, id: &str) {
        let mut held = lock(&self.held);
        held.records.remove(id);
        held.tombstones.push(id.to_owned());
        drop(held);
        self.file.advance();
    }

    pub fn get(&self, id: &str) -> Option<Value> {
        lock(&self.held).records.get(id).map(|(fields, _)| fields.clone())
    }

    // The store can no longer read the record, as a newer build's, until `show` gives it back unchanged.
    pub fn hide(&self, id: &str) {
        let mut held = lock(&self.held);
        if let Some(record) = held.records.remove(id) {
            held.hidden.insert(id.to_owned(), record);
            held.unreadable.push(id.to_owned());
        }
    }

    pub fn show(&self, id: &str) {
        let mut held = lock(&self.held);
        if let Some(record) = held.hidden.remove(id) {
            held.unreadable.retain(|unreadable| unreadable != id);
            held.records.insert(id.to_owned(), record);
        }
    }

    pub fn applies(&self) -> usize {
        lock(&self.held).applies.len()
    }

    pub fn tombstones(&self) -> Vec<String> {
        lock(&self.held).tombstones.clone()
    }

    // Runs inside the next store writes, as a stop arriving while a pull writes would.
    pub fn on_apply(&self, run: impl Fn() + Send + 'static) {
        *lock(&self.on_apply) = Some(Box::new(run));
    }
}

#[async_trait]
impl RecordAdapter for MemoryAdapter {
    fn kind(&self) -> Kind {
        self.kind
    }

    fn store(&self) -> &str {
        &self.name
    }

    fn refills(&self) -> bool {
        self.refills.load(Ordering::SeqCst)
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        Ok(self.file.stamp())
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        if scope == self.home() {
            return Ok(lock(&self.held).local());
        }
        Ok(lock(&self.elsewhere).get(&scope).map(Held::local).unwrap_or_default())
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        if let Some(run) = lock(&self.on_apply).as_ref() {
            run();
        }
        let refused = lock(&self.refused_values);
        if changes.iter().any(|change| match change {
            LocalChange::Put { record_id, .. } | LocalChange::Delete { record_id } => refused.contains(record_id),
        }) {
            return Err(AdapterError::Unreadable {
                detail: "a value this store cannot keep".to_owned(),
            });
        }
        drop(refused);
        if scope == self.home() {
            lock(&self.held).apply(changes);
        } else {
            lock(&self.elsewhere).entry(scope).or_default().apply(changes);
        }
        self.file.advance();
        Ok(self.file.stamp())
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        if scope == self.home() {
            lock(&self.held).tombstones.retain(|id| !record_ids.contains(id));
        } else if let Some(held) = lock(&self.elsewhere).get_mut(&scope) {
            held.tombstones.retain(|id| !record_ids.contains(id));
        }
        self.file.advance();
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct TestClock(pub AtomicI64);

impl TestClock {
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

// The transport over a fake client, which can drop a push before it is sent, lose the answer to one the server
// applied, expire a cursor, or open a new epoch just before a push. It logs the kinds of each push.
pub struct Wire {
    pub client: FakeClient,
    drop_next_push: AtomicBool,
    // What the server answers every push with while set.
    pub refuse_pushes: Mutex<Option<TransportError>>,
    // How many more pushes the network carries.
    pub pushes_left: AtomicUsize,
    pub lose_next_answer: AtomicBool,
    // No call reaches the server.
    pub offline: AtomicBool,
    expire_next_cursor: AtomicBool,
    new_epoch_before_push: AtomicBool,
    new_epoch_before_pull: AtomicBool,
    keys: Mutex<Vec<IdempotencyKey>>,
    pushed: Mutex<Vec<Vec<String>>>,
    pub pulls: AtomicUsize,
    held_pull: Mutex<Option<HeldPull>>,
    cut_next_pull: Mutex<Option<ScopeName>>,
    // A proxy's body limit: a push over it is answered 413 before it reaches the server.
    proxy_body_bytes: AtomicUsize,
    // When the scopes body was asked for, which every pass does first.
    pub polls: Mutex<Vec<tokio::time::Instant>>,
    // Runs once, as the next scopes body is asked for.
    pub on_next_poll: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    // The team key versions reported as stopped, in order.
    pub stop_reports: Mutex<Vec<Version>>,
    // The `limit` of each pull asked for.
    pub limits: Mutex<Vec<Option<u32>>>,
}

// The next pull of a scope waits here once the server answered it: told when it is reached, then let go.
struct HeldPull {
    scope: ScopeName,
    reached: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

impl Wire {
    pub fn new(client: FakeClient) -> Arc<Self> {
        Arc::new(Self {
            client,
            drop_next_push: AtomicBool::new(false),
            refuse_pushes: Mutex::default(),
            pushes_left: AtomicUsize::new(usize::MAX),
            lose_next_answer: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            expire_next_cursor: AtomicBool::new(false),
            new_epoch_before_push: AtomicBool::new(false),
            new_epoch_before_pull: AtomicBool::new(false),
            keys: Mutex::default(),
            pushed: Mutex::default(),
            pulls: AtomicUsize::new(0),
            held_pull: Mutex::default(),
            cut_next_pull: Mutex::default(),
            proxy_body_bytes: AtomicUsize::new(usize::MAX),
            polls: Mutex::default(),
            on_next_poll: Mutex::default(),
            stop_reports: Mutex::default(),
            limits: Mutex::default(),
        })
    }

    // The network drops the next pull of `scope`.
    pub fn cut_next_pull(&self, scope: ScopeName) {
        *lock(&self.cut_next_pull) = Some(scope);
    }

    pub fn proxy_takes_bodies_up_to(&self, bytes: usize) {
        self.proxy_body_bytes.store(bytes, Ordering::SeqCst);
    }

    // The next pull of `scope` holds its answer until the second notify; the first says it was reached.
    pub fn hold_next_pull(&self, scope: ScopeName) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        let reached = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        *lock(&self.held_pull) = Some(HeldPull {
            scope,
            reached: Arc::clone(&reached),
            release: Arc::clone(&release),
        });
        (reached, release)
    }

    pub fn drop_next_push(&self) {
        self.drop_next_push.store(true, Ordering::SeqCst);
    }

    pub fn lose_next_answer(&self) {
        self.lose_next_answer.store(true, Ordering::SeqCst);
    }

    pub fn expire_next_cursor(&self) {
        self.expire_next_cursor.store(true, Ordering::SeqCst);
    }

    pub fn new_epoch_before_push(&self) {
        self.new_epoch_before_push.store(true, Ordering::SeqCst);
    }

    pub fn new_epoch_before_pull(&self) {
        self.new_epoch_before_pull.store(true, Ordering::SeqCst);
    }

    pub fn keys(&self) -> Vec<IdempotencyKey> {
        lock(&self.keys).clone()
    }

    pub fn pushed(&self) -> Vec<Vec<String>> {
        lock(&self.pushed).clone()
    }
}

fn network() -> TransportError {
    TransportError::Network {
        detail: "the connection dropped".to_owned(),
    }
}

// What a push can fail with while the pull before it went through.
pub fn refusals() -> Vec<TransportError> {
    vec![
        TransportError::RateLimited {
            retry_after_ms: Some(1_000),
        },
        TransportError::Server {
            status: 503,
            code: "http_503".to_owned(),
            retry_after_ms: None,
        },
        network(),
    ]
}

#[async_trait]
impl Transport for Wire {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        if self.offline.load(Ordering::SeqCst) {
            return Err(network());
        }
        if self.new_epoch_before_pull.swap(false, Ordering::SeqCst) {
            self.client.server().new_epoch();
        }
        if request.cursor.is_some() && self.expire_next_cursor.swap(false, Ordering::SeqCst) {
            return Err(TransportError::CursorExpired);
        }
        let scope = request.scope;
        lock(&self.limits).push(request.limit);
        let cut = {
            let mut cut = lock(&self.cut_next_pull);
            match *cut {
                Some(waits) if waits == scope => cut.take(),
                _ => None,
            }
        };
        if cut.is_some() {
            return Err(network());
        }
        let answer = self.client.pull(request).await;
        let held = {
            let mut held = lock(&self.held_pull);
            match held.as_ref() {
                Some(waits) if waits.scope == scope => held.take(),
                _ => None,
            }
        };
        if let Some(held) = held {
            held.reached.notify_one();
            held.release.notified().await;
        }
        answer
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        if self.new_epoch_before_push.swap(false, Ordering::SeqCst) {
            self.client.server().new_epoch();
        }
        if let Some(key) = &batch.idempotency_key {
            lock(&self.keys).push(key.clone());
        }
        if let Some(error) = lock(&self.refuse_pushes).clone() {
            return Err(error);
        }
        if self.drop_next_push.swap(false, Ordering::SeqCst) {
            return Err(network());
        }
        if self.offline.load(Ordering::SeqCst) || self.pushes_left.load(Ordering::SeqCst) == 0 {
            return Err(network());
        }
        self.pushes_left.fetch_sub(1, Ordering::SeqCst);
        let body: usize = batch.changes.iter().map(tablepro_sync::engine::change_bytes).sum();
        if body > self.proxy_body_bytes.load(Ordering::SeqCst) {
            return Err(TransportError::Server {
                status: 413,
                code: "http_413".to_owned(),
                retry_after_ms: None,
            });
        }
        let kinds = batch
            .changes
            .iter()
            .map(|change| change.kind.as_str().to_owned())
            .collect();
        let answer = self.client.push(batch).await;
        if answer.is_ok() {
            lock(&self.pushed).push(kinds);
        }
        if self.lose_next_answer.swap(false, Ordering::SeqCst) {
            return Err(network());
        }
        answer
    }
}

#[async_trait]
impl ServiceTransport for Wire {
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        lock(&self.polls).push(tokio::time::Instant::now());
        if let Some(run) = lock(&self.on_next_poll).take() {
            run();
        }
        if self.offline.load(Ordering::SeqCst) {
            return Err(network());
        }
        self.client.scopes(if_none_match, proof).await
    }

    async fn events(
        &self,
        first_comment_within: Duration,
        follow: Option<Follow>,
    ) -> Result<Box<dyn EventStream>, NoStream> {
        self.client.events(first_comment_within, follow).await
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        self.client.revoke_key_device(proof).await
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        lock(&self.stop_reports).push(version);
        self.client.report_stopped(team, version, proof).await
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.client.withdraw_stopped(team, proof).await
    }

    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        self.client.remove_device_row(device, expected, proof).await
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        self.client.rows_with_key_devices().await
    }
}

// What the engine handed the key flows, and the versions in force they answer: a `key.version` record's id ends in
// its version, and an envelope opens only at the version in force at its place, or at most the newest in a snapshot.
#[derive(Debug, Default)]
pub struct KeyLog {
    // In the order the engine called: arrivals, then envelopes opened.
    events: Mutex<Vec<KeyEvent>>,
    rosters: Mutex<Vec<(TeamId, Roster)>>,
    push_back: Mutex<Vec<KeyChangeSet>>,
    pushed_back_at: Mutex<Vec<tablepro_sync::api::ids::EpochId>>,
    answered: Mutex<Vec<Vec<ChangeOutcome>>>,
    verdict: Mutex<Option<PushBackVerdict>>,
    newest: Mutex<BTreeMap<String, u32>>,
    pub waiting_for_approval: AtomicBool,
    rebuilding: AtomicBool,
    // A lock the flows report, and whether this device's own approval session runs meanwhile.
    locked: Mutex<Option<LockCause>>,
    asking: AtomicBool,
    // The teams stopped here with the version each stopped at. A report stays queued once sent, as in the real flows.
    stopped: Mutex<BTreeMap<TeamId, Version>>,
    // The device's key, which the builder sets.
    proof: Mutex<Option<DpopKey>>,
    // The key devices the account certifies, as another device's approval or removal leaves them.
    devices: Mutex<Vec<KeyDeviceId>>,
    // The requests waiting for this device's approval, as another device asking or a decision leaves them.
    requests: Mutex<Vec<ApprovalRequest>>,
    // What the next resume of an account rotation's team steps fails with.
    resume_failure: Mutex<Option<SyncError>>,
    // The newest PK version and the root of the PK chain, 1 until a test moves them (0114).
    pk_newest: AtomicU32,
    pk_root: AtomicU32,
    // Whether this account opens every team's key, for a server that calls a team encrypted.
    pub team_opens: Mutex<Option<bool>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEvent {
    Arrived {
        scope: ScopeName,
        order: ArrivalOrder,
        ids: Vec<String>,
    },
    Opened {
        id: String,
        in_force: Option<Version>,
        taken: bool,
    },
}

impl KeyLog {
    pub fn stop_team(&self, team: TeamId, version: Version) {
        lock(&self.stopped).insert(team, version);
    }

    // The device holds no keys until `approved`.
    pub fn waiting_for_approval() -> Self {
        let keys = Self::default();
        keys.waiting_for_approval.store(true, Ordering::SeqCst);
        keys
    }

    pub fn approved(&self) {
        self.waiting_for_approval.store(false, Ordering::SeqCst);
    }

    // Locked for `cause`, asking to be approved again when `asking`; `None` clears the lock as an approval does.
    pub fn lock_for(&self, cause: Option<LockCause>, asking: bool) {
        *lock(&self.locked) = cause;
        self.asking.store(asking, Ordering::SeqCst);
    }

    // The personal keys this device holds: PK at each version up to the newest, a rotation's version record included.
    pub fn personal(&self) -> TestPersonalKeys {
        let applied = lock(&self.newest)
            .get(&ScopeName::Personal.wire())
            .copied()
            .unwrap_or(0);
        personal_keys(
            self.pk_newest.load(Ordering::SeqCst).max(applied).max(1),
            self.pk_root.load(Ordering::SeqCst).max(1),
        )
    }

    // A rotation this device took: PK moves to its next version, from the same root.
    pub fn rotate_personal(&self) -> u32 {
        let next = self.pk_newest.load(Ordering::SeqCst).max(1) + 1;
        self.pk_newest.store(next, Ordering::SeqCst);
        next
    }

    // A kind 3 reset: PK starts over at its next version, which roots new wire ids.
    pub fn reset_personal(&self) -> u32 {
        let next = self.rotate_personal();
        self.pk_root.store(next, Ordering::SeqCst);
        next
    }

    fn can_open_records(&self) -> Result<(), SyncError> {
        if let Some(cause) = *lock(&self.locked) {
            return Err(SyncError::Locked { cause });
        }
        if self.waiting_for_approval.load(Ordering::SeqCst) || self.rebuilding.load(Ordering::SeqCst) {
            return Err(SyncError::NotAllowed {
                what: "open a personal record before holding the personal key",
            });
        }
        Ok(())
    }

    // A stale file's key tables rebuild: the device is approved, but opens no envelope until `rebuilt`.
    pub fn rebuilding() -> Self {
        let keys = Self::default();
        keys.rebuilding.store(true, Ordering::SeqCst);
        keys
    }

    pub fn rebuilt(&self) {
        self.rebuilding.store(false, Ordering::SeqCst);
    }

    pub fn set_devices(&self, devices: &[KeyDeviceId]) {
        *lock(&self.devices) = devices.to_vec();
    }

    pub fn set_requests(&self, requests: &[ApprovalRequest]) {
        *lock(&self.requests) = requests.to_vec();
    }

    pub fn fail_next_resume(&self, error: SyncError) {
        *lock(&self.resume_failure) = Some(error);
    }

    pub fn events(&self) -> Vec<KeyEvent> {
        lock(&self.events).clone()
    }

    pub fn rosters(&self) -> Vec<(TeamId, Roster)> {
        lock(&self.rosters).clone()
    }

    pub fn queue_push_back(&self, set: KeyChangeSet, verdict: PushBackVerdict) {
        lock(&self.push_back).push(set);
        *lock(&self.verdict) = Some(verdict);
    }

    pub fn pushed_back_at(&self) -> Vec<tablepro_sync::api::ids::EpochId> {
        lock(&self.pushed_back_at).clone()
    }

    pub fn answered(&self) -> Vec<Vec<ChangeOutcome>> {
        lock(&self.answered).clone()
    }

    fn applied(&self, arrival: &KeyArrival, purpose: &str) -> KeyApplied {
        lock(&self.events).push(KeyEvent::Arrived {
            scope: arrival.scope,
            order: arrival.order,
            ids: arrival.records.iter().map(|record| record.record_id.clone()).collect(),
        });
        let versions = arrival
            .records
            .iter()
            .filter(|record| record.kind.as_str() == "key.version")
            .filter_map(|record| {
                let mut parts = record.record_id.rsplitn(2, '/');
                let version = parts.next()?.parse::<u32>().ok()?;
                parts.next()?.ends_with(purpose).then_some(version)
            })
            .max();
        let mut newest = lock(&self.newest);
        let held = newest.entry(arrival.scope.wire()).or_default();
        if let Some(version) = versions {
            *held = (*held).max(version);
        }
        KeyApplied {
            in_force: versions.and_then(|version| Version::new(version).ok()),
            ..KeyApplied::default()
        }
    }

    fn open(
        &self,
        scope: ScopeName,
        envelope: &EnvelopeId,
        fields: &Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        if self.rebuilding.load(Ordering::SeqCst) {
            return Err(SyncError::NotAllowed {
                what: "handle a secret before the key tables are rebuilt",
            });
        }
        let kv = fields.get("kv").and_then(Value::as_u64).unwrap_or(0);
        let newest = u64::from(lock(&self.newest).get(&scope.wire()).copied().unwrap_or(0));
        let fits = in_force.map_or(kv <= newest && kv > 0, |held| u64::from(held.get()) == kv);
        lock(&self.events).push(KeyEvent::Opened {
            id: envelope.to_wire(),
            in_force,
            taken: fits,
        });
        if !fits {
            return Err(SyncError::Keys(tablepro_keys::KeysError::Stale {
                held: u32::try_from(newest).unwrap_or(0),
                offered: u32::try_from(kv).unwrap_or(0),
            }));
        }
        let opened_kv = Version::new(u32::try_from(kv).unwrap_or(1)).unwrap_or(Version::FIRST);
        Ok(OpenedEnvelope {
            secret: secrecy::SecretString::from(String::new()),
            dest: Value::Null,
            kv: opened_kv,
            since: opened_kv,
        })
    }
}

#[async_trait]
impl AccountFlows for KeyLog {
    async fn key_state(&self) -> Result<KeyState, SyncError> {
        if let Some(cause) = *lock(&self.locked) {
            return Ok(KeyState::Locked { cause });
        }
        Ok(if self.waiting_for_approval.load(Ordering::SeqCst) {
            KeyState::NeedsApproval { request: None }
        } else {
            KeyState::Approved {
                av: Version::FIRST,
                key_device: KeyDeviceId(Uuid::nil()),
            }
        })
    }

    async fn apply_account_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        Ok(self.applied(&arrival, "personal"))
    }

    async fn open_personal_envelope(
        &self,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        self.open(ScopeName::Personal, &envelope, &fields, in_force)
    }

    // Sealed under history version 1, the plaintext carried as text so a pull reads it back.
    async fn seal_history_entry(
        &self,
        _entry: tablepro_keys::encoding::HistoryId,
        plaintext: Value,
    ) -> Result<Value, SyncError> {
        Ok(json!({"suite": "tp1", "kv": 1, "ct": plaintext.to_string()}))
    }

    async fn open_history_entry(
        &self,
        _entry: tablepro_keys::encoding::HistoryId,
        fields: Value,
    ) -> Result<Value, SyncError> {
        fields
            .get("ct")
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or(SyncError::Malformed {
                what: "sealed history entry",
            })
    }

    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        Ok(lock(&self.proof).clone())
    }

    async fn personal_envelope_version(&self) -> Result<Option<Version>, SyncError> {
        if self.can_open_records().is_err() {
            return Ok(None);
        }
        Ok(Some(self.personal().newest))
    }

    async fn record_ids(&self) -> Result<Option<RecordIds>, SyncError> {
        self.can_open_records()?;
        Ok(Some(self.personal().record_ids()))
    }

    async fn seal_personal_records(
        &self,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        self.can_open_records()?;
        let keys = self.personal();
        if kv != keys.newest {
            return Err(SyncError::NotAllowed {
                what: "seal a record under a version it is not written under now",
            });
        }
        keys.seal(kv, &records)
    }

    async fn open_personal_records(&self, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        self.can_open_records()?;
        Ok(self.personal().open(&records))
    }

    fn rebuilding(&self) -> bool {
        self.rebuilding.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ApprovalFlows for KeyLog {
    async fn apply_session_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = self.applied(&arrival, "none");
        Ok(KeyApplied::default())
    }

    async fn approval_requests(&self) -> Result<Vec<ApprovalRequest>, SyncError> {
        Ok(lock(&self.requests).clone())
    }

    async fn asks_for_approval(&self) -> Result<bool, SyncError> {
        Ok(self.asking.load(Ordering::SeqCst))
    }
}

#[async_trait]
impl DeviceFlows for KeyLog {
    async fn account_devices(&self) -> Result<Vec<AccountDevice>, SyncError> {
        Ok(lock(&self.devices)
            .iter()
            .map(|key_device| AccountDevice {
                key_device: *key_device,
                device: None,
                requested_by: None,
                name: None,
                platform: None,
                added_at_us: None,
                this_device: false,
                compared: false,
            })
            .collect())
    }

    async fn resume_rotation(&self, av: Version) -> Result<(), SyncError> {
        let _ = av;
        lock(&self.resume_failure).take().map_or(Ok(()), Err)
    }
}

#[async_trait]
impl ResetFlows for KeyLog {
    async fn apply_reset_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = self.applied(&arrival, "none");
        Ok(KeyApplied::default())
    }
}

#[async_trait]
impl TeamFlows for KeyLog {
    async fn team_opens(&self, _team: TeamId) -> Result<bool, SyncError> {
        lock(&self.team_opens).ok_or(SyncError::Unimplemented {
            what: "keys.team_opens",
        })
    }

    async fn apply_team_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        Ok(self.applied(&arrival, "team"))
    }

    // Each arrival placed the version records it carried, so the replay goes no further.
    async fn team_replay(&self, team: TeamId, from: Option<Version>) -> Result<Option<Version>, SyncError> {
        let _ = team;
        Ok(from)
    }

    async fn open_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        self.open(ScopeName::Team(team), &envelope, &fields, in_force)
    }

    async fn roster_read(&self, team: TeamId, roster: Roster) -> Result<(), SyncError> {
        lock(&self.rosters).push((team, roster));
        Ok(())
    }
}

#[async_trait]
impl RestoreFlows for KeyLog {
    async fn push_back(&self, epoch: tablepro_sync::api::ids::EpochId) -> Result<Vec<KeyChangeSet>, SyncError> {
        lock(&self.pushed_back_at).push(epoch);
        Ok(std::mem::take(&mut *lock(&self.push_back)))
    }

    async fn push_back_answered(
        &self,
        set: KeyChangeSet,
        outcomes: Vec<ChangeOutcome>,
    ) -> Result<PushBackVerdict, SyncError> {
        let _ = set;
        lock(&self.answered).push(outcomes);
        Ok(lock(&self.verdict).clone().unwrap_or(PushBackVerdict::Continue))
    }
}

#[async_trait]
impl StopFlows for KeyLog {
    async fn stop_actions(&self) -> Result<Vec<StopAction>, SyncError> {
        Ok(lock(&self.stopped)
            .iter()
            .map(|(team, version)| StopAction::Report {
                team: *team,
                version: *version,
            })
            .collect())
    }

    async fn stop_action_sent(&self, _: StopAction) -> Result<(), SyncError> {
        Ok(())
    }

    async fn resume_withdrawal(&self, _: TeamId) -> Result<(), SyncError> {
        Ok(())
    }
}

// A state file whose next commit fails, as a crash between the store write and the commit leaves it.
pub struct Crashing {
    inner: Arc<dyn StateStore>,
    pub armed: Arc<AtomicBool>,
    // While set, no commit that asks about a conflict lands.
    pub asks_nothing: Arc<AtomicBool>,
    // The next purge fails, as a crash or a full disk right after the rows it follows went.
    pub purges_nothing: Arc<AtomicBool>,
    // The next commit that forgets a scope fails.
    pub forgets_no_scope: Arc<AtomicBool>,
}

impl Crashing {
    pub fn new(inner: Arc<dyn StateStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            armed: Arc::new(AtomicBool::new(false)),
            asks_nothing: Arc::new(AtomicBool::new(false)),
            purges_nothing: Arc::new(AtomicBool::new(false)),
            forgets_no_scope: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[async_trait]
impl StateStore for Crashing {
    fn identity(&self) -> &StateIdentity {
        self.inner.identity()
    }

    fn opened(&self) -> &Opened {
        self.inner.opened()
    }

    async fn begin(&self) -> Result<Box<dyn StateTxn>, StateError> {
        Ok(Box::new(CrashingTxn {
            inner: self.inner.begin().await?,
            armed: Arc::clone(&self.armed),
            asks_nothing: Arc::clone(&self.asks_nothing),
            asks: false,
            forgets_no_scope: Arc::clone(&self.forgets_no_scope),
            forgets: false,
        }))
    }

    async fn purge(&self) -> Result<(), StateError> {
        if self.purges_nothing.swap(false, Ordering::SeqCst) {
            return Err(StateError::Io {
                detail: "the process ended before the purge".to_owned(),
            });
        }
        self.inner.purge().await
    }
}

struct CrashingTxn {
    inner: Box<dyn StateTxn>,
    armed: Arc<AtomicBool>,
    asks_nothing: Arc<AtomicBool>,
    asks: bool,
    forgets_no_scope: Arc<AtomicBool>,
    forgets: bool,
}

#[async_trait]
impl StateTxn for CrashingTxn {
    async fn get(&mut self, key: &RowKey) -> Result<Option<Row>, StateError> {
        self.inner.get(key).await
    }

    async fn scan(&mut self, range: &RowRange) -> Result<Vec<Row>, StateError> {
        self.inner.scan(range).await
    }

    async fn put(&mut self, row: Row) -> Result<(), StateError> {
        self.asks |= matches!(row, Row::Conflict(_));
        self.inner.put(row).await
    }

    async fn delete(&mut self, key: &RowKey) -> Result<(), StateError> {
        self.forgets |= matches!(key, RowKey::Scope(_));
        self.inner.delete(key).await
    }

    async fn clear_key_tables(&mut self) -> Result<(), StateError> {
        self.inner.clear_key_tables().await
    }

    fn settle_keys(&mut self, settled: KeysSettled) {
        self.inner.settle_keys(settled);
    }

    async fn commit(self: Box<Self>) -> Result<Committed, StateError> {
        let cut = self.asks && self.asks_nothing.load(Ordering::SeqCst)
            || self.forgets && self.forgets_no_scope.swap(false, Ordering::SeqCst);
        if cut || self.armed.swap(false, Ordering::SeqCst) {
            return Err(StateError::Io {
                detail: "the process ended before the commit".to_owned(),
            });
        }
        self.inner.commit().await
    }
}

// One device: its sign-in, its state file and its stores, with the engine over them.
pub struct Device {
    pub server: Arc<FakeServer>,
    pub wire: Arc<Wire>,
    pub state: Arc<dyn StateStore>,
    pub connections: Arc<MemoryAdapter>,
    pub connections_file: Arc<StoreFile>,
    pub keys: Arc<KeyLog>,
    pub hooks: Arc<EngineHooks>,
    pub wake: Wake,
    pub stop: StopSignal,
    pub clock: Arc<TestClock>,
    pub sync: Arc<ServiceSync>,
    pub seed: Arc<Ed25519Seed>,
}

pub struct DeviceBuilder {
    server: Arc<FakeServer>,
    row: String,
    // Another person's, for a test of a team two people are in.
    pub signed_in_as: AccountId,
    approved: bool,
    mode: ServiceMode,
    carrier: QueryCarrier,
    state: Option<Arc<dyn StateStore>>,
    connections: Option<(Arc<MemoryAdapter>, Arc<StoreFile>)>,
    extra: Vec<(ScopeName, Arc<MemoryAdapter>)>,
    others: Vec<Arc<dyn RecordAdapter>>,
    memory_connections: bool,
    keys: Option<Arc<KeyLog>>,
    seed: Option<Arc<Ed25519Seed>>,
    follows: Option<u64>,
    events: Option<Arc<dyn EngineEvents>>,
    personal_key: PersonalKey,
}

// What the server holds of the account's personal key when the first device is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PersonalKey {
    // Version 1 with its version record, which every device's first pull applies.
    Served,
    // Version 1 with no record served, for a test that pushes the version records itself.
    Unserved,
    // None, as before genesis.
    None,
}

impl DeviceBuilder {
    pub fn new(server: &Arc<FakeServer>, row: &str) -> Self {
        Self {
            server: Arc::clone(server),
            row: row.to_owned(),
            signed_in_as: account(),
            approved: true,
            mode: ServiceMode::Personal,
            carrier: QueryCarrier::nobody(),
            state: None,
            connections: None,
            extra: Vec::new(),
            others: Vec::new(),
            memory_connections: true,
            keys: None,
            seed: None,
            follows: None,
            events: None,
            personal_key: PersonalKey::Served,
        }
    }

    // The account has no personal key on the server yet, as before genesis.
    pub fn no_personal_key(mut self) -> Self {
        self.personal_key = PersonalKey::None;
        self
    }

    // The account's personal key at version 1 with no version record served: the test pushes the records itself.
    pub fn personal_key_unserved(mut self) -> Self {
        self.personal_key = PersonalKey::Unserved;
        self
    }

    // What the app hears from the engine.
    pub fn events(mut self, events: Arc<dyn EngineEvents>) -> Self {
        self.events = Some(events);
        self
    }

    // The core's own stores in place of the in-memory connections, as an app opens the engine over them.
    pub fn core_stores(mut self, adapters: Vec<Arc<dyn RecordAdapter>>) -> Self {
        self.memory_connections = false;
        self.others.extend(adapters);
        self
    }

    // This account follows another account or server on the device, whose file held `unsent` changes.
    pub fn follows(mut self, unsent: u64) -> Self {
        self.follows = Some(unsent);
        self
    }

    // An adapter of the test's own, over a store that behaves as a core store does.
    pub fn extra_adapter(mut self, adapter: Arc<dyn RecordAdapter>) -> Self {
        self.others.push(adapter);
        self
    }

    // A device whose personal provider is iCloud or Off: Team Library and the key objects only.
    pub fn teams_only(mut self, carrier: QueryCarrier) -> Self {
        self.mode = ServiceMode::TeamsOnly;
        self.carrier = carrier;
        self
    }

    pub fn unapproved(mut self) -> Self {
        self.approved = false;
        self
    }

    pub fn state(mut self, state: Arc<dyn StateStore>) -> Self {
        self.state = Some(state);
        self
    }

    pub fn connections(mut self, adapter: Arc<MemoryAdapter>, file: Arc<StoreFile>) -> Self {
        self.connections = Some((adapter, file));
        self
    }

    // `connections` holds a team's Team Library connections, where a pulled change still waits for the person (0114,
    // Approvals). The test adds the team to the server.
    // The personal scope serves no key object to a device whose connections are its team's, so a test of the team's
    // pulls meets no personal cursor.
    pub fn team_library(mut self, team: TeamId) -> Self {
        let file = StoreFile::new();
        let adapter = MemoryAdapter::new(Kind::LibraryConnection, "team_library", Arc::clone(&file));
        adapter.register(ScopeName::Team(team));
        self.connections = Some((adapter, file));
        self.personal_key = PersonalKey::Unserved;
        self
    }

    pub fn adapter(mut self, scope: ScopeName, adapter: Arc<MemoryAdapter>) -> Self {
        self.extra.push((scope, adapter));
        self
    }

    pub fn keys(mut self, keys: Arc<KeyLog>) -> Self {
        self.keys = Some(keys);
        self
    }

    pub fn seed(mut self, seed: Arc<Ed25519Seed>) -> Self {
        self.seed = Some(seed);
        self
    }

    pub async fn build(self) -> Device {
        let seed = self.seed.unwrap_or_else(|| Arc::new(Ed25519Seed::generate().unwrap()));
        let row = DeviceRowId(self.row.clone());
        if self.approved {
            self.server.approve(&row, seed.public().unwrap().0);
        }
        // The account's personal key at version 1, as genesis left it: its version record puts it in force at each
        // device's pull, so a sealed record counts there (0114, Reading).
        match self.personal_key {
            PersonalKey::None => self.server.forget_personal_version(account()),
            _ if self.server.personal_version(account()).is_some() => {}
            PersonalKey::Unserved => self.server.set_personal_version(account(), 1),
            PersonalKey::Served => {
                self.server.set_personal_version(account(), 1);
                self.server.plant(
                    personal(),
                    Kind::KeyVersion,
                    &format!("{ACCOUNT}/personal/1"),
                    json!({"suite": "tp1"}),
                );
            }
        }
        let wire = Wire::new(self.server.client(self.signed_in_as, row));
        let state = match self.state {
            Some(state) => state,
            None => MemoryStateFiles::new().open(identity(&self.row)).await.unwrap(),
        };
        let (connections, connections_file) = self.connections.unwrap_or_else(|| {
            let file = StoreFile::new();
            (
                MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file)),
                file,
            )
        });
        let mut adapters: Vec<Arc<dyn RecordAdapter>> = Vec::new();
        if self.memory_connections {
            adapters.push(Arc::clone(&connections) as Arc<dyn RecordAdapter>);
        }
        for (scope, adapter) in &self.extra {
            adapter.register(*scope);
            adapters.push(Arc::clone(adapter) as Arc<dyn RecordAdapter>);
        }
        adapters.extend(self.others);
        let keys = self.keys.unwrap_or_default();
        *lock(&keys.proof) = Some(DpopKey(Arc::clone(&seed)));
        let wake = Wake::new();
        let hooks = Arc::new(EngineHooks::new(wake.clone(), self.events.clone()));
        let stop = StopSignal::new();
        let clock = Arc::new(TestClock::default());
        let sync = Arc::new(ServiceSync::new(ServiceParts {
            transport: Arc::clone(&wire) as Arc<dyn ServiceTransport>,
            state: Arc::clone(&state),
            adapters: Adapters::new(adapters),
            keys: Arc::clone(&keys) as Arc<dyn tablepro_sync::api::key_flows::KeyFlows>,
            hooks: Arc::clone(&hooks),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            stop: stop.clone(),
            journal: Journal::new(wake.clone()),
            events: self.events,
            categories: tablepro_sync::api::control::SyncCategories {
                off: Vec::new(),
                passwords: true,
            },
            mode: self.mode,
            carrier: self.carrier,
            follows: self.follows,
        }));
        sync.read_last_synced().await;
        Device {
            server: self.server,
            wire,
            state,
            connections,
            connections_file,
            keys,
            hooks,
            wake,
            stop,
            clock,
            sync,
            seed,
        }
    }
}

impl Device {
    pub async fn new(server: &Arc<FakeServer>, row: &str) -> Self {
        DeviceBuilder::new(server, row).build().await
    }

    // Decides the approval as the person would: on the value `approvals` shows now.
    pub async fn decide(&self, key: RecordKey, field: &str, approve: bool) -> Result<(), SyncError> {
        let seen = values(self.sync.approvals().await?)
            .into_iter()
            .find(|approval| approval.key == key && approval.field == field)
            .map_or([0; 32], |approval| approval.digest);
        self.sync.decide_approval(key, field.to_owned(), seen, approve).await
    }

    // Decides every value of a record that waits, as the review listed it now.
    pub async fn decide_record(&self, record: &str, approve: bool) {
        let listed = self
            .sync
            .approvals()
            .await
            .unwrap()
            .into_iter()
            .find(|listed| listed.key.record_id == record)
            .unwrap();
        self.sync
            .decide_record_approval(listed.key, listed.digest, approve)
            .await
            .unwrap();
    }

    // The values waiting, one per field, as `approvals` lists them record by record.
    pub async fn waiting(&self) -> Vec<WaitingValue> {
        values(self.sync.approvals().await.unwrap())
    }

    // Resolves the conflict as the person would: as `conflicts` shows it now.
    pub async fn resolve(&self, key: RecordKey, keep: ConflictChoice) -> Result<(), SyncError> {
        let seen = self
            .sync
            .conflicts()
            .await?
            .into_iter()
            .find(|conflict| conflict.key == key)
            .map_or([0; 32], |conflict| conflict.digest);
        self.sync.resolve_conflict(key, seen, keep).await
    }

    pub async fn pass(&self) -> Result<PassReport, SyncError> {
        self.sync
            .run_pass(tablepro_sync::api::control::PassReason::Person)
            .await
    }

    pub async fn sync(&self) -> PassReport {
        self.pass().await.unwrap()
    }

    pub fn proof(&self) -> Proof {
        Proof::Dpop(DpopKey(Arc::clone(&self.seed)))
    }

    // A personal record written straight through this device's sign-in, as another device of the account seals it: on
    // the server's copy at its next revision under the server's current key version, or a deletion with no fields.
    pub async fn push_sealed(&self, kind: &str, local_id: &str, fields: Option<Value>) -> ChangeOutcome {
        let kv = self.server.personal_version(account()).unwrap_or(1);
        let held = opened(&self.server, kind, local_id);
        let rv = held.as_ref().filter(|held| held.kv == kv).map_or(1, |held| held.rv + 1);
        let body = match fields {
            Some(fields) => RecordBody::Fields(fields),
            None => RecordBody::Deleted,
        };
        let sealed = personal_keys(kv, 1).seal_one(
            kind,
            local_id,
            Version::new(kv).unwrap(),
            Version::new(rv).unwrap(),
            body,
        );
        let change = write(
            kind,
            &wire_id(kind, local_id),
            held.map(|held| held.stored.change_tag()),
            sealed,
        );
        self.push_raw(ScopeName::Personal, vec![change]).await.remove(0)
    }

    // A write straight through this device's sign-in, as another app or flow makes it.
    pub async fn push_raw(&self, scope: ScopeName, changes: Vec<Change>) -> Vec<ChangeOutcome> {
        let batch = PushBatch {
            scope,
            epoch: Some(self.server.epoch()),
            idempotency_key: Some(IdempotencyKey(Uuid::new_v4().to_string())),
            changes,
            proof: self.proof(),
        };
        self.wire.client.push(batch).await.unwrap().outcomes
    }

    pub async fn rows(&self, range: RowRange) -> Vec<Row> {
        self.state.begin().await.unwrap().scan(&range).await.unwrap()
    }

    pub async fn row(&self, key: RowKey) -> Option<Row> {
        self.state.begin().await.unwrap().get(&key).await.unwrap()
    }
}

// What the server holds of a personal record, opened as the account's devices read it: the stored row under its wire id,
// and the revision and body sealed in it (0114).
#[derive(Debug, Clone)]
pub struct ServerCopy {
    pub stored: StoredRecord,
    pub kv: u32,
    pub rv: u32,
    // None for a sealed deletion.
    pub fields: Option<Value>,
}

// Every key version a test reaches, so a reader opens any copy the account's devices wrote.
fn reader(root: u32) -> TestPersonalKeys {
    personal_keys(64.max(root), root)
}

pub fn wire_id(kind: &str, local_id: &str) -> String {
    reader(1).wire_id(kind, local_id)
}

pub fn opened_at(server: &FakeServer, root: u32, kind: &str, local_id: &str) -> Option<ServerCopy> {
    let keys = reader(root);
    let wire = keys.wire_id(kind, local_id);
    let stored = server.stored(personal(), kind, &wire)?;
    let Some(fields) = stored.fields.as_ref() else {
        return Some(ServerCopy {
            stored: stored.clone(),
            kv: 0,
            rv: 0,
            fields: None,
        });
    };
    let opened = keys.read(kind, &wire, fields)?;
    Some(ServerCopy {
        kv: opened.kv.get(),
        rv: opened.rv.get(),
        fields: match opened.body {
            RecordBody::Fields(fields) => Some(fields),
            RecordBody::Deleted => None,
        },
        stored,
    })
}

pub fn opened(server: &FakeServer, kind: &str, local_id: &str) -> Option<ServerCopy> {
    opened_at(server, 1, kind, local_id)
}

// The server's personal record as its owner reads it: under its local id, with its opened fields, and a sealed deletion
// as a `user` tombstone.
pub fn stored_personal(server: &FakeServer, kind: &str, local_id: &str) -> Option<StoredRecord> {
    let opened = opened(server, kind, local_id)?;
    let deleted = opened
        .stored
        .deleted
        .or(opened.fields.is_none().then_some(DeletedReason::User));
    Some(StoredRecord {
        record_id: local_id.to_owned(),
        fields: opened.fields,
        deleted,
        ..opened.stored
    })
}

pub fn write(kind: &str, id: &str, base: Option<ChangeTag>, fields: Value) -> Change {
    Change {
        kind: KindName::parse(kind).unwrap(),
        record_id: id.to_owned(),
        base,
        op: ChangeOp::Write {
            patch: fields.clone(),
            fields,
        },
        keep_replaced: false,
    }
}

// A value waiting for the person, with the record it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitingValue {
    pub key: RecordKey,
    pub field: String,
    pub pulled: Value,
    pub digest: [u8; 32],
    pub current: Option<Value>,
}

pub fn values(records: Vec<RecordApproval>) -> Vec<WaitingValue> {
    records
        .into_iter()
        .flat_map(|record| {
            let key = record.key;
            record.fields.into_iter().map(move |field| WaitingValue {
                key: key.clone(),
                field: field.field,
                pulled: field.pulled,
                digest: field.digest,
                current: field.current,
            })
        })
        .collect()
}

pub fn connection(name: &str) -> Value {
    json!({"name": name, "icon_name": "database", "sort_order": 1})
}

// The state files in `dir`, anchored in `store`, which a restart keeps as the device does.
pub fn files_at(dir: &Path, store: &Arc<FakeDeviceStore>) -> SqliteStateFiles {
    SqliteStateFiles::at(dir.to_path_buf(), Arc::clone(store) as Arc<dyn HostDeviceStore>)
}

pub async fn open_on_disk(dir: &Path, row: &str, store: &Arc<FakeDeviceStore>) -> Arc<dyn StateStore> {
    files_at(dir, store).open(identity(row)).await.unwrap()
}
