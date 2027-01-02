use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use live_text::Edit;
use tablepro_keys::encoding::{KeyPurpose, LiveLogId, LiveSessionId, TeamId, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::keys::{Ed25519Seed, ScopeKey, Signature};
use tablepro_keys::live::{Sender, SnapshotHead};
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use zeroize::Zeroizing;

use super::*;
use crate::api::device_store::{DeviceItem, DeviceStoreError, HostDeviceStore};
use crate::api::ids::EpochId;
use crate::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, HeldVaultKey, ResetFlows, RestoreFlows, StopFlows, TeamFlows, VaultKeyAt,
};
use crate::api::transport::{DpopKey, TransportError};
use crate::engine::{SystemClock, Wake};
use crate::live::calls::{JoinLive, Joined, LiveEvent, LiveNews, LogPage, LogState, NotTaken, Shown};
use crate::live::{LogName, Numbered, Over, Refused, SentBatch};

const SAVED: &str = "SELECT 1";

fn texts(tab: &str) -> OpenTexts<'_> {
    OpenTexts {
        saved: SAVED,
        change_tag: "first",
        waiting: None,
        tab,
    }
}

fn place() -> QueryPlace {
    QueryPlace {
        vault: TeamId(Uuid::from_u128(1)),
        record_id: "a query".to_owned(),
    }
}

fn origin() -> Origin {
    Origin::parse("https://api.tablepro.app").unwrap()
}

#[derive(Default)]
struct Items(Mutex<HashMap<DeviceItem, Zeroizing<Vec<u8>>>>);

#[async_trait]
impl HostDeviceStore for Items {
    async fn load(&self, item: DeviceItem) -> Result<Option<Zeroizing<Vec<u8>>>, DeviceStoreError> {
        Ok(self.0.lock().unwrap().get(&item).cloned())
    }

    async fn store(&self, item: DeviceItem, value: Zeroizing<Vec<u8>>) -> Result<(), DeviceStoreError> {
        self.0.lock().unwrap().insert(item, value);
        Ok(())
    }

    async fn delete(&self, item: DeviceItem) -> Result<(), DeviceStoreError> {
        self.0.lock().unwrap().remove(&item);
        Ok(())
    }

    async fn account_items(&self, _: &Origin, _: AccountId) -> Result<Vec<DeviceItem>, DeviceStoreError> {
        Ok(self.0.lock().unwrap().keys().cloned().collect())
    }
}

struct Log {
    name: LogName,
    sessions: BTreeMap<LiveSessionId, AccountId>,
    ended: HashSet<LiveSessionId>,
    batches: Vec<Numbered>,
    snapshot: Option<(SnapshotHead, Sealed)>,
    shown: Vec<Shown>,
}

// One query's log and the devices that hear of it. Its rules are those of 0164, as far as these tests need them.
struct Server {
    keys: Mutex<BTreeMap<Version, ScopeKey>>,
    log: Mutex<Option<Log>>,
    ears: Mutex<Vec<(u128, LiveFeed)>>,
    calls: Mutex<Vec<(u128, &'static str)>>,
    offline: Mutex<HashSet<u128>>,
    refuses: Mutex<Option<NotTaken>>,
    // Who gets no answer to a batch.
    hangs: Mutex<HashSet<u128>>,
    // What the next join says is the log's last number, as if the rest came right after it.
    joins_at: Mutex<Option<u64>>,
    // A join waits for whoever holds it, and so does a snapshot.
    joins: tokio::sync::Mutex<()>,
    // So does a read from a number on.
    reads: tokio::sync::Mutex<()>,
    snapshots: tokio::sync::Mutex<()>,
    // How many more snapshots get no answer.
    drops: Mutex<usize>,
    // Whose next join comes at the same moment as another one that makes the log.
    collides: Mutex<HashSet<u128>>,
    // How many batches a log has that doesn't end where it should.
    runs_on_to: Mutex<u64>,
}

impl Server {
    fn new() -> Arc<Self> {
        let server = Arc::new(Self {
            keys: Mutex::default(),
            log: Mutex::default(),
            ears: Mutex::default(),
            calls: Mutex::default(),
            offline: Mutex::default(),
            refuses: Mutex::default(),
            hangs: Mutex::default(),
            joins_at: Mutex::default(),
            joins: tokio::sync::Mutex::default(),
            reads: tokio::sync::Mutex::default(),
            snapshots: tokio::sync::Mutex::default(),
            drops: Mutex::default(),
            collides: Mutex::default(),
            runs_on_to: Mutex::default(),
        });
        server.new_key(1);
        server
    }

    fn new_key(&self, version: u32) {
        let key = ScopeKey::generate().unwrap();
        self.keys.lock().unwrap().insert(Version::new(version).unwrap(), key);
    }

    fn held(&self, version: Version) -> HeldVaultKey {
        let key = self.keys.lock().unwrap()[&version].clone();
        let record = VersionRecord {
            key: KeyRef {
                owner: place().vault.0,
                purpose: KeyPurpose::Team,
                version,
            },
            start: Start::Next,
            kid: key.kid().unwrap(),
            signer: AccountId(Uuid::from_u128(1)),
            signer_av: Version::new(1).unwrap(),
            sig: Signature([0; 64]),
        };
        HeldVaultKey { record, key }
    }

    fn newest(&self) -> Version {
        *self.keys.lock().unwrap().keys().last().unwrap()
    }

    fn tell(&self, log: &Log, news: &LiveNews) {
        for (_, feed) in self.ears.lock().unwrap().iter() {
            feed.heard(&LiveEvent {
                query: place(),
                epoch: Some(log.name.epoch),
                log: Some(log.name.log),
                news: news.clone(),
            });
        }
    }

    // The device's stream works from here on, or is lost.
    fn stream(&self, device: &Device, up: bool) {
        let mut ears = self.ears.lock().unwrap();
        ears.retain(|(id, _)| *id != device.id);
        if up {
            ears.push((device.id, device.feed.clone()));
            device.feed.opened(&[place()]);
        } else {
            device.feed.lost();
        }
    }

    // The device's stream opens, but not for this query.
    fn leaves_out(&self, device: &Device) {
        self.ears.lock().unwrap().retain(|(id, _)| *id != device.id);
        device.feed.opened(&[place()]);
        device.feed.heard(&LiveEvent {
            query: place(),
            epoch: None,
            log: None,
            news: LiveNews::Refused,
        });
    }

    fn goes_offline(&self, device: &Device, offline: bool) {
        if offline {
            self.offline.lock().unwrap().insert(device.id);
            self.stream(device, false);
        } else {
            self.offline.lock().unwrap().remove(&device.id);
            self.stream(device, true);
        }
    }

    fn end_log(&self) {
        let log = self.log.lock().unwrap().take().unwrap();
        self.tell(&log, &LiveNews::Ended);
    }

    fn end_sessions(&self) {
        let mut log = self.log.lock().unwrap();
        let log = log.as_mut().unwrap();
        log.ended = log.sessions.keys().copied().collect();
    }

    fn end_session(&self, device: &Device) {
        let mut log = self.log.lock().unwrap();
        let log = log.as_mut().unwrap();
        let theirs = log.sessions.iter().filter(|(_, of)| of.0.as_u128() == device.id);
        log.ended.extend(theirs.map(|(session, _)| *session));
    }

    fn count(&self, device: &Device, call: &str) -> usize {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(id, name)| *id == device.id && *name == call)
            .count()
    }

    fn batches(&self) -> usize {
        self.log.lock().unwrap().as_ref().map_or(0, |log| log.batches.len())
    }
}

fn starting() -> NotTaken {
    NotTaken {
        why: Refused::Later(None),
        error: TransportError::Server {
            status: 409,
            code: "live_starting".to_owned(),
            retry_after_ms: None,
        },
        format: None,
    }
}

fn refused(why: Refused) -> NotTaken {
    NotTaken {
        why,
        error: TransportError::NotFound,
        format: None,
    }
}

struct Wire {
    server: Arc<Server>,
    id: u128,
}

impl Wire {
    fn call(&self, name: &'static str) -> Result<(), NotTaken> {
        self.server.calls.lock().unwrap().push((self.id, name));
        if self.server.offline.lock().unwrap().contains(&self.id) {
            return Err(TransportError::Network { detail: String::new() }.into());
        }
        self.server.refuses.lock().unwrap().clone().map_or(Ok(()), Err)
    }

    fn with<T>(
        &self,
        log: LiveLogId,
        session: Option<LiveSessionId>,
        then: impl FnOnce(&mut Log) -> Result<T, NotTaken>,
    ) -> Result<T, NotTaken> {
        let mut held = self.server.log.lock().unwrap();
        let held = held
            .as_mut()
            .filter(|held| held.name.log == log)
            .ok_or_else(|| refused(Refused::Over(Over::Log)))?;
        if session.is_some_and(|session| held.ended.contains(&session) || !held.sessions.contains_key(&session)) {
            return Err(refused(Refused::Over(Over::Session)));
        }
        then(held)
    }
}

#[async_trait]
impl LiveTransport for Wire {
    async fn join_live(&self, _: &QueryPlace, join: JoinLive, _: &DpopKey) -> Result<Joined, NotTaken> {
        self.call("join")?;
        let _may = self.server.joins.lock().await;
        if self.server.collides.lock().unwrap().remove(&self.id) {
            return Err(starting());
        }
        let mut held = self.server.log.lock().unwrap();
        let state = match held.as_ref() {
            None => LogState::New,
            Some(log) if log.snapshot.is_none() => LogState::Starting,
            Some(_) => LogState::Open,
        };
        let log = held.get_or_insert_with(|| Log {
            name: LogName {
                epoch: EpochId(Uuid::from_u128(2)),
                log: LiveLogId(Uuid::new_v4()),
                format: 1,
            },
            sessions: BTreeMap::new(),
            ended: HashSet::new(),
            batches: Vec::new(),
            snapshot: None,
            shown: Vec::new(),
        });
        let known = join.replaces.filter(|old| log.sessions.contains_key(old));
        let had_ended = join.replaces.map(|old| known.is_none() || !log.ended.insert(old));
        log.sessions.insert(join.session, AccountId(Uuid::from_u128(self.id)));
        Ok(Joined {
            name: log.name,
            state,
            number: self
                .server
                .joins_at
                .lock()
                .unwrap()
                .take()
                .unwrap_or(log.batches.len() as u64),
            mark: 0,
            had_ended,
        })
    }

    async fn read_live(
        &self,
        _: &QueryPlace,
        log: LiveLogId,
        after: Option<u64>,
        _: &DpopKey,
    ) -> Result<LogPage, NotTaken> {
        self.call("read")?;
        if after.is_some() {
            let _may = self.server.reads.lock().await;
        }
        let runs_on_to = *self.server.runs_on_to.lock().unwrap();
        self.with(log, None, |log| {
            if log.snapshot.is_none() {
                return Err(starting());
            }
            if runs_on_to > 0 {
                return Ok(long_page(log, after, runs_on_to));
            }
            let snapshot = log.snapshot.clone().filter(|_| after.is_none());
            let after = after.or(snapshot.as_ref().map(|(head, _)| head.number)).unwrap_or(0);
            // Two at a time, so that a longer log is read on.
            let batches: Vec<_> = log
                .batches
                .iter()
                .filter(|batch| batch.number > after)
                .cloned()
                .collect();
            Ok(LogPage {
                epoch: log.name.epoch,
                number: log.batches.len() as u64,
                mark: 0,
                snapshot,
                more: batches.len() > 2,
                batches: batches.into_iter().take(2).collect(),
                shown: log.shown.clone(),
            })
        })
    }

    async fn send_live(
        &self,
        _: &QueryPlace,
        log: LiveLogId,
        session: LiveSessionId,
        batch: &SentBatch,
        _: &DpopKey,
    ) -> Result<(EpochId, u64), NotTaken> {
        self.call("send")?;
        if self.server.hangs.lock().unwrap().contains(&self.id) {
            std::future::pending::<()>().await;
        }
        self.with(log, Some(session), |log| {
            let head = batch.head(AccountId(Uuid::from_u128(self.id)), session);
            let repeat = log
                .batches
                .iter()
                .find(|held| held.head.from == head.from && held.head.count == head.count);
            if let Some(held) = repeat {
                return Ok((log.name.epoch, held.number));
            }
            if batch.sealed.kv != self.server.newest() {
                return Err(refused(Refused::OtherKey(self.server.newest())));
            }
            let numbered = Numbered {
                number: log.batches.len() as u64 + 1,
                head,
                sealed: batch.sealed.clone(),
            };
            log.batches.push(numbered.clone());
            let answer = (log.name.epoch, numbered.number);
            self.server.tell(log, &LiveNews::Batch(numbered));
            Ok(answer)
        })
    }

    async fn put_live_snapshot(
        &self,
        _: &QueryPlace,
        log: LiveLogId,
        head: &SnapshotHead,
        sealed: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        self.call("snapshot")?;
        let _may = self.server.snapshots.lock().await;
        {
            let mut drops = self.server.drops.lock().unwrap();
            if *drops > 0 {
                *drops -= 1;
                return Err(TransportError::Network { detail: String::new() }.into());
            }
        }
        self.with(log, Some(head.from.session), |log| {
            log.snapshot = Some((*head, sealed.clone()));
            let number = Some(log.batches.len() as u64);
            self.server.tell(log, &LiveNews::Moved { number });
            Ok(())
        })
    }

    async fn show_live(
        &self,
        _: &QueryPlace,
        log: Option<LiveLogId>,
        session: LiveSessionId,
        sealed: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        self.call("show")?;
        self.with(log.unwrap(), Some(session), |held| {
            let shown = Shown {
                log,
                from: Sender {
                    account: AccountId(Uuid::from_u128(self.id)),
                    session,
                },
                sealed: sealed.clone(),
            };
            held.shown.retain(|other| other.from.session != session);
            held.shown.push(shown.clone());
            self.server.tell(held, &LiveNews::Shown(shown));
            Ok(())
        })
    }

    async fn end_live(&self, _: &QueryPlace, log: LiveLogId, _: &DpopKey) -> Result<(), NotTaken> {
        self.call("end")?;
        self.with(log, None, |_| Ok(()))?;
        self.server.end_log();
        Ok(())
    }
}

// One batch of a mebibyte, as many times as it takes.
fn long_page(log: &Log, after: Option<u64>, last: u64) -> LogPage {
    let number = after.unwrap_or(0) + 1;
    let mut batch = log.batches[0].clone();
    batch.number = number;
    batch.sealed.ct = vec![0; 1 << 20];
    LogPage {
        epoch: log.name.epoch,
        number: last,
        mark: 0,
        snapshot: log.snapshot.clone().filter(|_| after.is_none()),
        more: number < last,
        batches: vec![batch],
        shown: Vec::new(),
    }
}

// The vault's keys as this device has them.
struct Keys {
    server: Arc<Server>,
    misses: Mutex<Option<Version>>,
    // Nothing is sealed while someone holds it.
    seals: tokio::sync::Mutex<()>,
}

#[async_trait]
impl AccountFlows for Keys {
    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        Ok(Some(DpopKey(Arc::new(Ed25519Seed::from_bytes([7; 32])))))
    }
}

#[async_trait]
impl TeamFlows for Keys {
    async fn vault_key_at(&self, _: TeamId, version: Version) -> Result<VaultKeyAt, SyncError> {
        if *self.misses.lock().unwrap() == Some(version) {
            return Ok(VaultKeyAt::NotYet);
        }
        Ok(VaultKeyAt::Held(self.server.held(version)))
    }

    async fn vault_sealing_key(&self, _: TeamId) -> Result<HeldVaultKey, SyncError> {
        let _may = self.seals.lock().await;
        let misses = *self.misses.lock().unwrap();
        let keys: Vec<Version> = self.server.keys.lock().unwrap().keys().copied().collect();
        let held = keys.into_iter().rfind(|version| Some(*version) != misses).unwrap();
        Ok(self.server.held(held))
    }
}

impl ApprovalFlows for Keys {}
impl DeviceFlows for Keys {}
impl ResetFlows for Keys {}
impl RestoreFlows for Keys {}
impl StopFlows for Keys {}

struct Silent;

impl LiveListener for Silent {
    fn changed(&self) {}
}

struct Device {
    id: u128,
    folder: PathBuf,
    feed: LiveFeed,
    keys: Arc<Keys>,
    editing: LiveEditing,
}

impl Device {
    fn new(server: &Arc<Server>, id: u128, folder: &Path, items: &Arc<Items>) -> Self {
        let keys = Arc::new(Keys {
            server: Arc::clone(server),
            misses: Mutex::default(),
            seals: tokio::sync::Mutex::default(),
        });
        let weak = Arc::downgrade(&keys);
        let feed = LiveFeed::new(weak.clone());
        let account = AccountId(Uuid::from_u128(id));
        let folder = folder.join(id.to_string());
        let editing = LiveEditing::new(LiveParts {
            origin: origin(),
            account,
            transport: Arc::new(Wire {
                server: Arc::clone(server),
                id,
            }),
            keys: weak,
            drafts: LiveDrafts::at(
                &folder,
                origin(),
                account,
                Arc::clone(items) as Arc<dyn HostDeviceStore>,
            ),
            feed: feed.clone(),
            journal: Journal::new(Wake::new()),
            clock: Arc::new(SystemClock),
        });
        Self {
            id,
            folder,
            feed,
            keys,
            editing,
        }
    }

    async fn open(&self, server: &Server, text: &str) -> Editor {
        self.open_with(server, texts(text)).await
    }

    async fn open_with(&self, server: &Server, texts: OpenTexts<'_>) -> Editor {
        let query = self.editing.open(place(), texts, Arc::new(Silent)).await.unwrap();
        server.stream(self, true);
        let text = query.attach().encode_utf16().collect();
        Editor { query, text }
    }
}

// An app's editor, as far as the core sees it.
struct Editor {
    query: LiveQuery,
    text: Vec<u16>,
}

fn apply(text: &mut Vec<u16>, edits: &[Edit]) {
    for edit in edits.iter().rev() {
        let at = edit.at as usize;
        text.splice(at..at + edit.delete as usize, edit.insert.iter().copied());
    }
}

impl Editor {
    fn text(&self) -> String {
        String::from_utf16(&self.text).unwrap()
    }

    fn type_at(&mut self, at: u32, text: &str) {
        let edits = [Edit::new(at, 0, text)];
        apply(&mut self.text, &edits);
        assert!(!self.query.edited(&edits, UndoStep::New));
    }

    fn take(&mut self) -> LiveTaken {
        let taken = self.query.take(None);
        for step in &taken.steps {
            apply(&mut self.text, step);
        }
        let session = self.query.inner.lock().session.text().text();
        assert_eq!(self.text(), session, "the editor and the session");
        taken
    }

    fn phase(&self) -> LivePhase {
        self.query.state().phase
    }
}

// In real time, since the drafts are in a file.
async fn until(mut what: impl FnMut() -> bool) {
    for _ in 0..600 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("it never came");
}

struct World {
    server: Arc<Server>,
    folder: tempfile::TempDir,
    items: Arc<Items>,
}

impl World {
    fn new() -> Self {
        Self {
            server: Server::new(),
            folder: tempfile::tempdir().unwrap(),
            items: Arc::default(),
        }
    }

    fn device(&self, id: u128) -> Device {
        Device::new(&self.server, id, self.folder.path(), &self.items)
    }

    async fn pair(&self) -> (Device, Editor, Device, Editor) {
        let (ana, bo) = (self.device(1), self.device(2));
        let mine = ana.open(&self.server, SAVED).await;
        until(|| {
            self.server
                .log
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|log| log.snapshot.is_some())
        })
        .await;
        let theirs = bo.open(&self.server, SAVED).await;
        (ana, mine, bo, theirs)
    }
}

async fn same(one: &mut Editor, other: &mut Editor, text: &str) {
    until(|| {
        one.take();
        other.take();
        one.text() == text && other.text() == text
    })
    .await;
}

#[tokio::test]
async fn two_people_type_in_one_query_and_an_app_that_never_opens_one_makes_nothing() {
    let world = World::new();
    let idle = world.device(3);
    assert!(idle.editing.unsent().await.unwrap().is_empty());
    idle.editing.erase().await.unwrap();
    idle.editing.close().await;
    assert!(!idle.folder.exists() && world.items.0.lock().unwrap().is_empty());
    assert!(world.server.calls.lock().unwrap().is_empty() && idle.feed.followed().borrow().is_empty());

    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    theirs.type_at(0, "-- b\n");
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;

    until(|| mine.query.state().people.len() == 1 && theirs.query.state().people.len() == 1).await;
    assert_eq!(mine.query.state().people[0].account, AccountId(Uuid::from_u128(2)));
    assert_ne!(mine.query.state().people[0].color, theirs.query.state().people[0].color);

    let undone = mine.query.undo().unwrap();
    apply(&mut mine.text, &undone);
    same(&mut mine, &mut theirs, "-- b\nSELECT 1").await;
}

#[tokio::test]
async fn a_new_log_starts_from_the_saved_text_and_the_tab_s_own_text_is_the_first_edit() {
    let world = World::new();
    let (ana, bo) = (world.device(1), world.device(2));
    let mut mine = ana.open(&world.server, "SELECT 1\r\nFROM t").await;
    assert_eq!(mine.text(), "SELECT 1\nFROM t");
    until(|| world.server.batches() == 1).await;

    // What Bo has in the tab is not poured into the draft.
    let mut theirs = bo.open(&world.server, "SELECT 2").await;
    assert_eq!(theirs.text(), "SELECT 1\nFROM t");
    let undone = mine.query.undo().unwrap();
    apply(&mut mine.text, &undone);
    same(&mut mine, &mut theirs, SAVED).await;
}

#[tokio::test]
async fn typing_offline_goes_out_after_the_log_was_read_to_its_end() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    world.server.goes_offline(&ana, true);
    until(|| mine.phase() == LivePhase::Offline).await;
    mine.type_at(8, ", 2");
    theirs.type_at(0, "-- b\n");
    until(|| world.server.batches() == 1).await;

    world.server.goes_offline(&ana, false);
    let mut changed = false;
    until(|| {
        changed |= mine.take().changed_while_away;
        theirs.take();
        mine.text() == "-- b\nSELECT 1, 2" && theirs.text() == mine.text()
    })
    .await;
    assert!(changed);
    assert_eq!(mine.phase(), LivePhase::Together);
}

#[tokio::test]
async fn without_a_stream_it_reads_the_log_every_few_seconds() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    world.server.stream(&ana, false);
    theirs.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
}

#[tokio::test]
async fn a_query_the_stream_leaves_out_stops_with_the_log_s_answer_or_goes_on_reading() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    world.server.leaves_out(&ana);
    theirs.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    theirs.type_at(11, ", 3");
    same(&mut mine, &mut theirs, "SELECT 1, 2, 3").await;

    *world.server.refuses.lock().unwrap() = Some(refused(Refused::Over(Over::Person)));
    world.server.stream(&ana, true);
    world.server.leaves_out(&ana);
    let stopped = LivePhase::Stopped {
        code: "sync.not_found",
        again: true,
    };
    until(|| mine.phase() == stopped).await;
    assert!(ana.feed.followed().borrow().is_empty());
}

#[tokio::test]
async fn a_session_the_server_ended_goes_on_as_a_new_one_with_its_typing_in_once() {
    let world = World::new();
    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    world.server.end_sessions();
    mine.type_at(8, ", 2");
    theirs.type_at(0, "-- b\n");
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;
}

#[tokio::test]
async fn after_a_log_ended_everyone_goes_on_in_the_next_one() {
    let world = World::new();
    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    world.server.end_log();
    mine.type_at(11, ", 3");
    same(&mut mine, &mut theirs, "SELECT 1, 2, 3").await;
    assert!(mine.take().mine.is_none() && theirs.take().mine.is_none());
}

// Ana has typed `, 2` offline, and the log that is there when she comes back never had her text.
async fn apart(world: &World) -> (Device, Editor, Device, Editor) {
    let (ana, mut mine, bo, mut theirs) = world.pair().await;
    world.server.goes_offline(&ana, true);
    until(|| mine.phase() == LivePhase::Offline).await;
    mine.type_at(8, ", 2");
    // Bo's next log starts from a text Ana never had.
    theirs.type_at(0, "-- b\n");
    until(|| {
        theirs.take();
        !theirs.query.state().unsent
    })
    .await;
    world.server.end_log();
    until(|| {
        theirs.take();
        let log = world.server.log.lock().unwrap();
        log.as_ref().is_some_and(|log| log.snapshot.is_some())
    })
    .await;
    world.server.goes_offline(&ana, false);

    let mut kept = None;
    until(|| {
        kept = mine.take().mine;
        kept.is_some()
    })
    .await;
    assert_eq!(kept.as_deref(), Some("SELECT 1, 2"));
    assert_eq!(mine.text(), "-- b\nSELECT 1");
    (ana, mine, bo, theirs)
}

#[tokio::test]
async fn another_text_in_the_log_is_shown_and_nothing_goes_out_before_the_person_s_own_is_kept() {
    let world = World::new();
    let (ana, mut mine, bo, mut theirs) = apart(&world).await;
    let before = world.server.count(&ana, "send");
    mine.type_at(0, "x");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(world.server.count(&ana, "send"), before);
    mine.query.kept();
    same(&mut mine, &mut theirs, "x-- b\nSELECT 1").await;
    drop(bo);
}

#[tokio::test]
async fn what_never_went_out_is_there_after_a_restart_and_goes_out_then() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    world.server.goes_offline(&ana, true);
    mine.type_at(8, ", 2");
    ana.editing.close().await;
    until(|| matches!(mine.phase(), LivePhase::Stopped { again: false, .. })).await;
    drop(mine);
    drop(ana);

    let ana = world.device(1);
    let unsent = ana.editing.unsent().await.unwrap();
    let text = Some("SELECT 1, 2".to_owned());
    assert_eq!(unsent, [UnsentText { place: place(), text }]);
    // Still offline: the text is there, and nothing is asked of the person.
    let query = ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await.unwrap();
    let text = query.attach().encode_utf16().collect();
    let mut mine = Editor { query, text };
    assert_eq!(mine.text(), "SELECT 1, 2");
    world.server.goes_offline(&ana, false);
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
}

#[tokio::test]
async fn leaving_sends_the_last_typing_and_then_nothing_is_left_on_the_device() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    mine.query.leave().await;
    until(|| {
        theirs.take();
        theirs.text() == "SELECT 1, 2" && theirs.query.state().people.is_empty()
    })
    .await;
    assert!(ana.editing.parts.drafts.held().await.unwrap().is_empty());
    assert!(ana.feed.followed().borrow().is_empty());
}

#[tokio::test]
async fn an_open_word_of_an_input_method_holds_back_only_what_touches_it() {
    let world = World::new();
    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    theirs.type_at(8, "!");
    theirs.type_at(0, "-");
    until(|| world.server.batches() >= 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(mine.query.take(Some(8..=8)).steps.is_empty());
    assert_eq!(mine.text(), SAVED);
    same(&mut mine, &mut theirs, "-SELECT 1!").await;
}

#[tokio::test]
async fn a_person_who_may_not_edit_any_more_keeps_the_text() {
    let world = World::new();
    let (ana, mut mine, _bo, _theirs) = world.pair().await;
    until(|| mine.query.state().people.len() == 1).await;
    *world.server.refuses.lock().unwrap() = Some(refused(Refused::Over(Over::Person)));
    mine.type_at(8, ", 2");
    let stopped = LivePhase::Stopped {
        code: "sync.not_found",
        again: true,
    };
    until(|| mine.phase() == stopped).await;
    assert!(mine.query.state().people.is_empty());
    // The server refuses the one stream of the sign-in for this query.
    assert!(ana.feed.followed().borrow().is_empty());
    mine.take();
    assert_eq!(mine.text(), "SELECT 1, 2");

    *world.server.refuses.lock().unwrap() = None;
    mine.query.join_again();
    until(|| {
        mine.take();
        mine.phase() == LivePhase::Together
    })
    .await;
    assert_eq!(*ana.feed.followed().borrow(), [place()]);
}

#[tokio::test]
async fn a_batch_under_a_key_this_device_has_not_yet_waits_for_it() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    let second = Version::new(2).unwrap();
    *ana.keys.misses.lock().unwrap() = Some(second);
    world.server.new_key(2);
    theirs.type_at(8, ", 2");
    until(|| {
        mine.take();
        theirs.take();
        // The mark under the new key, and the typing.
        mine.phase() == LivePhase::WaitingForKey && world.server.batches() == 2
    })
    .await;
    assert_eq!(mine.text(), SAVED);
    // No event comes from here on, and it is looked for all the same.
    world.server.ears.lock().unwrap().retain(|(id, _)| *id != ana.id);
    *ana.keys.misses.lock().unwrap() = None;
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
}

#[tokio::test]
async fn formatting_a_query_keeps_what_someone_else_types_in_it() {
    let world = World::new();
    let ana = world.device(1);
    let mut mine = ana
        .open(
            &world.server,
            "select a, b, c from orders where id = 1 order by created_at",
        )
        .await;
    until(|| {
        mine.take();
        !mine.query.state().unsent
    })
    .await;
    let bo = world.device(2);
    let mut theirs = bo.open(&world.server, SAVED).await;
    // In the middle of a number: what goes on right behind a person's own text stays with it.
    theirs.type_at(39, "0");
    let long = "select a, b, c from orders where id = 10 order by created_at";
    same(&mut mine, &mut theirs, long).await;

    let formatted = "SELECT a, b, c\nFROM orders\nWHERE id = 10\nORDER BY created_at";
    let all = [Edit::new(0, long.encode_utf16().count() as u32, formatted)];
    apply(&mut mine.text, &all);
    mine.query.edited(&all, UndoStep::New);
    theirs.type_at(40, "0");
    let both = "SELECT a, b, c\nFROM orders\nWHERE id = 100\nORDER BY created_at";
    same(&mut mine, &mut theirs, both).await;
}

// A query that is only open, with the stream up: the time goes by without a clock.
#[tokio::test]
async fn an_idle_query_asks_the_server_180_times_an_hour() {
    let world = World::new();
    let ana = world.device(1);
    let mine = ana.open(&world.server, SAVED).await;
    until(|| world.server.count(&ana, "show") == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = world.server.calls.lock().unwrap().len();
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    let after = world.server.calls.lock().unwrap().len() - before;
    assert!((178..=182).contains(&after), "{after}");
    drop(mine);
}

const MINA: &str = "SELECT 9";

fn saved_by_mina(tab: &str) -> OpenTexts<'_> {
    OpenTexts {
        saved: MINA,
        change_tag: "mina's",
        waiting: None,
        tab,
    }
}

async fn asked(mine: &mut Editor, text: &str) {
    until(|| {
        mine.take();
        mine.query.state().conflict
    })
    .await;
    assert_eq!(mine.query.conflict().as_deref(), Some(MINA));
    assert_eq!(mine.text(), text);
}

#[tokio::test]
async fn a_text_saved_while_nobody_was_there_is_shown_to_whoever_opens_the_query() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    mine.query.leave().await;
    theirs.query.leave().await;

    let mut mine = ana.open_with(&world.server, saved_by_mina(MINA)).await;
    asked(&mut mine, "SELECT 1, 2").await;

    let edits = mine.query.settle_conflict(MINA, true).unwrap();
    apply(&mut mine.text, &edits);
    let cleo = world.device(3);
    let sent = |query: &Editor| !query.query.state().unsent && !query.query.state().conflict;
    until(|| {
        mine.take();
        sent(&mine) && world.server.batches() == 2
    })
    .await;
    let mut hers = cleo.open_with(&world.server, saved_by_mina(MINA)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    hers.take();
    assert_eq!((hers.text().as_str(), hers.query.state().conflict), (MINA, false));
}

#[tokio::test]
async fn a_text_saved_outside_is_not_forgotten_over_a_restart_or_another_session() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    mine.query.saved_copy("mina's".to_owned(), MINA);
    asked(&mut mine, "SELECT 1, 2").await;

    world.server.end_session(&ana);
    mine.type_at(11, ", 3");
    same(&mut mine, &mut theirs, "SELECT 1, 2, 3").await;
    asked(&mut mine, "SELECT 1, 2, 3").await;

    world.server.goes_offline(&ana, true);
    mine.type_at(14, ", 4");
    ana.editing.close().await;
    drop(mine);
    drop(ana);
    let ana = world.device(1);
    world.server.goes_offline(&ana, false);
    let mut mine = ana.open_with(&world.server, saved_by_mina(MINA)).await;
    asked(&mut mine, "SELECT 1, 2, 3, 4").await;
}

#[tokio::test]
async fn the_answer_to_one_saved_text_settles_no_other() {
    let world = World::new();
    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    mine.query.saved_copy("mina's".to_owned(), MINA);
    asked(&mut mine, "SELECT 1, 2").await;
    mine.query.saved_copy("mina's second".to_owned(), "SELECT 10");

    for takes in [true, false] {
        assert_eq!(mine.query.settle_conflict(MINA, takes), None);
        assert_eq!(mine.query.conflict().as_deref(), Some("SELECT 10"));
    }

    let edits = mine.query.settle_conflict("SELECT 10", true).unwrap();
    apply(&mut mine.text, &edits);
    mine.take();
    assert_eq!((mine.text().as_str(), mine.query.conflict()), ("SELECT 10", None));
}

fn code<T>(opened: Result<T, LiveError>) -> Option<&'static str> {
    opened.err().map(|error| error.code())
}

#[tokio::test]
async fn a_query_has_one_session_here_and_the_next_waits_for_one_that_leaves() {
    let world = World::new();
    let ana = world.device(1);
    let again = || ana.editing.open(place(), texts(SAVED), Arc::new(Silent));
    let (first, second) = tokio::join!(again(), again());
    assert_eq!(code(second), Some("sync.live.open_here"));
    let first = first.unwrap();
    assert_eq!(code(again().await), Some("sync.live.open_here"));
    let elsewhere = QueryPlace {
        record_id: "another query".to_owned(),
        ..place()
    };
    let alone = ana.editing.alone(&elsewhere).await;
    assert!(alone.is_ok(), "only this query");

    // Its last typing gets no answer.
    world.server.stream(&ana, true);
    until(|| world.server.log.lock().unwrap().as_ref().unwrap().snapshot.is_some()).await;
    world.server.hangs.lock().unwrap().insert(ana.id);
    first.attach();
    first.edited(&[Edit::new(8, 0, ", 2")], UndoStep::New);
    until(|| world.server.count(&ana, "send") == 1).await;
    let inner = Arc::clone(&first.inner);
    let ((), next) = tokio::join!(first.leave(), async {
        until(|| inner.lock().leaving).await;
        world.server.hangs.lock().unwrap().clear();
        let next = again().await.unwrap();
        world.server.stream(&ana, true);
        assert!(*inner.done.borrow(), "the one before is over");
        next
    });
    assert_eq!(next.attach(), "SELECT 1, 2");
    until(|| {
        next.take(None);
        world.server.batches() == 1 && !next.state().unsent
    })
    .await;

    drop(next);
    assert_eq!(code(again().await), None);
}

// The app has the person's sign-in out while the join still waits for its answer.
#[tokio::test]
async fn no_query_opens_past_sign_out() {
    let world = World::new();
    let ana = world.device(1);
    let holds = world.server.joins.lock().await;
    let (opened, ()) = tokio::join!(ana.editing.open(place(), texts(SAVED), Arc::new(Silent)), async {
        until(|| world.server.count(&ana, "join") == 1).await;
        ana.editing.close().await;
        ana.editing.erase().await.unwrap();
        drop(holds);
    });
    assert_eq!(code(opened), Some("sync.cancelled"));
    assert!(ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await.is_err());
    assert!(world.items.0.lock().unwrap().is_empty());

    // It failed, and the person is still signed in.
    ana.editing.open_again().await;
    *world.server.log.lock().unwrap() = None;
    let opened = ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await;
    assert_eq!(code(opened), None);
}

#[tokio::test]
async fn a_log_that_doesn_t_end_is_not_read_into_memory() {
    let world = World::new();
    let (_ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    *world.server.runs_on_to.lock().unwrap() = 128;
    let cleo = world.device(3);
    let opened = cleo.editing.open(place(), texts(SAVED), Arc::new(Silent)).await;
    assert_eq!(code(opened), Some("sync.live.snapshot"));
    assert!(world.server.count(&cleo, "read") <= 64);
}

fn hers() -> UnsentText {
    UnsentText {
        place: place(),
        text: Some("SELECT 1, 2".to_owned()),
    }
}

// Until `kept`, the file has the only copy that outlives the app.
#[tokio::test]
async fn the_person_s_own_text_stays_on_the_disk_until_it_is_in_a_tab() {
    let world = World::new();
    let (ana, mine, _bo, _theirs) = apart(&world).await;
    until(|| mine.query.inner.lock().is_stored()).await;
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);

    // Nobody says `kept` any more.
    let left = tokio::time::timeout(Duration::from_secs(1), mine.query.leave()).await;
    assert!(left.is_ok(), "leaving waits for nothing here");
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);
    drop(mine);
    ana.editing.close().await;
    drop(ana);
    assert_eq!(world.device(1).editing.unsent().await.unwrap(), [hers()]);
}

#[tokio::test]
async fn closing_keeps_the_person_s_own_text_too_and_once_it_is_kept_it_goes() {
    let world = World::new();
    let (ana, mine, _bo, _theirs) = apart(&world).await;
    ana.editing.close().await;
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);
    drop((mine, ana));

    let world = World::new();
    let (ana, mine, _bo, _theirs) = apart(&world).await;
    mine.query.kept();
    until(|| mine.query.inner.lock().is_stored()).await;
    assert!(ana.editing.unsent().await.unwrap().is_empty());
}

#[tokio::test]
async fn leaving_ends_also_when_the_server_never_answers() {
    let world = World::new();
    let (ana, mut mine, _bo, _theirs) = world.pair().await;
    world.server.hangs.lock().unwrap().insert(ana.id);
    mine.type_at(8, ", 2");
    until(|| world.server.count(&ana, "send") == 1).await;
    let left = tokio::time::timeout(Duration::from_secs(10), mine.query.leave()).await;
    assert!(left.is_ok());
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);
}

// Ana's typing that never went out, in a draft this build can't go on from.
async fn with_draft(world: &World, change: impl FnOnce(&mut Draft)) -> Device {
    let (ana, mut mine, _bo, _theirs) = world.pair().await;
    world.server.goes_offline(&ana, true);
    mine.type_at(8, ", 2");
    ana.editing.close().await;
    drop((mine, ana));
    let ana = world.device(1);
    let drafts = &ana.editing.parts.drafts;
    let Stored::Draft(mut draft) = drafts.load(&place()).await.unwrap() else {
        panic!("a draft");
    };
    change(&mut draft);
    drafts.save(&place(), &draft).await.unwrap();
    world.server.goes_offline(&ana, false);
    ana
}

#[tokio::test]
async fn a_draft_whose_session_doesn_t_go_on_gives_its_text_to_the_person() {
    let world = World::new();
    let ana = with_draft(&world, |draft| draft.chain.clear()).await;
    let mut mine = ana.open(&world.server, SAVED).await;
    assert_eq!(mine.text(), SAVED);
    assert_eq!(mine.take().mine, hers().text);
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);
    mine.query.kept();
    until(|| mine.query.inner.lock().is_stored()).await;
    assert!(ana.editing.unsent().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_draft_of_a_later_version_is_left_as_it_is() {
    let world = World::new();
    let ana = with_draft(&world, |draft| draft.state[0] += 1).await;
    let refused = ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await;
    let code = refused.err().map(|error| error.code());
    assert_eq!(code, Some(SyncError::from(StateError::NewerFormat).code()));
    let text = None;
    assert_eq!(
        ana.editing.unsent().await.unwrap(),
        [UnsentText { place: place(), text }]
    );
}

// Someone typed between the join and the read of the log.
#[tokio::test]
async fn typing_goes_on_in_the_next_session_whatever_came_right_after_the_join() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    until(|| world.server.count(&ana, "show") > 0).await;
    world.server.stream(&ana, false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    theirs.type_at(0, "-- b\n");
    until(|| world.server.batches() == 1).await;
    *world.server.joins_at.lock().unwrap() = Some(0);
    world.server.end_session(&ana);
    mine.type_at(8, ", 2");
    let mut kept = None;
    until(|| {
        kept = kept.take().or(mine.take().mine);
        theirs.take();
        kept.is_some() || theirs.text() == "-- b\nSELECT 1, 2"
    })
    .await;
    assert_eq!(kept, None);
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;
}

#[tokio::test]
async fn nothing_writes_a_draft_after_sign_out() {
    let world = World::new();
    let (ana, mut mine, _bo, _theirs) = world.pair().await;
    ana.editing.close().await;
    ana.editing.erase().await.unwrap();

    mine.query.join_again();
    mine.type_at(8, ", 2");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        mine.phase(),
        LivePhase::Stopped {
            code: CLOSED,
            again: false
        }
    );
    assert!(!ana.editing.parts.drafts.path().exists());
    let item = DeviceItem::LiveDraftKey {
        origin: origin(),
        account: AccountId(Uuid::from_u128(ana.id)),
    };
    assert!(!world.items.0.lock().unwrap().contains_key(&item));
}

#[tokio::test]
async fn a_text_the_person_was_offered_goes_when_they_discard_it() {
    let world = World::new();
    let ana = with_draft(&world, |_| {}).await;
    let elsewhere = QueryPlace {
        record_id: "another query".to_owned(),
        ..place()
    };
    ana.editing.discard(&elsewhere).await.unwrap();
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);

    ana.editing.discard(&place()).await.unwrap();
    assert!(ana.editing.unsent().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lost_vault_s_draft_goes_by_itself_only_when_the_others_have_all_of_it() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    until(|| !mine.query.state().unsent).await;
    ana.editing.close().await;
    drop((mine, ana));

    let ana = world.device(1);
    let held = async || ana.editing.parts.drafts.held().await.unwrap().len();
    ana.editing.forget_sent(|_| false).await.unwrap();
    assert_eq!(held().await, 1);
    ana.editing.forget_sent(|vault| vault == place().vault).await.unwrap();
    assert_eq!(held().await, 0);

    let world = World::new();
    let ana = with_draft(&world, |_| {}).await;
    ana.editing.forget_sent(|_| true).await.unwrap();
    assert_eq!(ana.editing.unsent().await.unwrap(), [hers()]);
}

// The person's last save is still on its way, and they typed on.
#[tokio::test]
async fn a_save_that_waits_starts_the_text_and_is_no_conflict_once_it_is_up() {
    let world = World::new();
    let ana = world.device(1);
    let waiting = OpenTexts {
        waiting: Some("SELECT 1, 2"),
        ..texts("SELECT 1, 2, 3")
    };
    let mut mine = ana.open_with(&world.server, waiting).await;
    assert_eq!(mine.text(), "SELECT 1, 2, 3");

    mine.query.saved_copy("second".to_owned(), "SELECT 1, 2");
    tokio::time::sleep(Duration::from_millis(800)).await;
    mine.take();
    assert_eq!(mine.text(), "SELECT 1, 2, 3");
    assert!(!mine.query.state().conflict);
}

#[tokio::test]
async fn starting_over_ends_the_log_and_everyone_goes_on_from_their_own_text() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    mine.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
    let log = || world.server.log.lock().unwrap().as_ref().map(|log| log.name.log);
    let before = log();

    ana.editing.start_over(&place()).await.unwrap();

    until(|| log().is_some_and(|now| Some(now) != before)).await;
    theirs.type_at(0, "-- b\n");
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;
    assert!(mine.take().mine.is_none() && theirs.take().mine.is_none());
}

// As the sign-in's one stream does: another query to follow takes a new stream, and every query hears the old one end.
fn streams(device: &Device) {
    let (feed, mut followed) = (device.feed.clone(), device.feed.followed());
    tokio::spawn(async move {
        while followed.changed().await.is_ok() {
            let queries = followed.borrow_and_update().clone();
            feed.lost();
            tokio::time::sleep(Duration::from_millis(20)).await;
            feed.opened(&queries);
        }
    });
}

async fn together(editor: &mut Editor) {
    until(|| {
        editor.take();
        editor.phase() == LivePhase::Together
    })
    .await;
}

#[tokio::test]
async fn a_second_query_starts_although_the_stream_opens_anew_and_the_log_is_read_before() {
    let world = World::new();
    let ana = world.device(1);
    streams(&ana);
    let first = QueryPlace {
        record_id: "another query".to_owned(),
        ..place()
    };
    let _first = ana.feed.follow(&first);
    let query = ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await.unwrap();
    {
        let _seals = ana.keys.seals.try_lock().unwrap();
        // The old stream ends, the new one opens, and what reads the log does.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(query.state().phase, LivePhase::CatchingUp);
        assert_eq!(world.server.count(&ana, "read"), 0);
    }
    let text = query.attach().encode_utf16().collect();
    together(&mut Editor { query, text }).await;
}

#[tokio::test]
async fn a_start_without_an_answer_goes_again_also_in_the_log_after_it() {
    let world = World::new();
    let ana = world.device(1);
    *world.server.drops.lock().unwrap() = 1;
    let mut mine = ana.open(&world.server, SAVED).await;
    ana.feed.lost();
    together(&mut mine).await;
    assert_eq!(world.server.count(&ana, "snapshot"), 2);

    *world.server.drops.lock().unwrap() = 1;
    world.server.end_log();
    until(|| {
        mine.take();
        ana.feed.lost();
        world.server.count(&ana, "snapshot") > 2
    })
    .await;
    together(&mut mine).await;
    mine.type_at(8, ", 2");
    until(|| world.server.batches() == 1).await;
}

#[tokio::test]
async fn of_two_who_start_at_the_same_moment_one_waits_for_the_other() {
    let world = World::new();
    let (ana, bo) = (world.device(1), world.device(2));
    world.server.collides.lock().unwrap().insert(2);
    let starts = world.server.snapshots.lock().await;
    let mut mine = ana.open(&world.server, SAVED).await;
    ana.feed.lost();
    let joins = async {
        until(|| world.server.count(&bo, "join") == 2).await;
        drop(starts);
    };
    let (mut theirs, ()) = tokio::join!(bo.open(&world.server, SAVED), joins);
    mine.type_at(8, ", 2");
    theirs.type_at(0, "-- b\n");
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;
}

#[tokio::test]
async fn whoever_went_before_the_start_was_there_sends_it_when_they_are_back() {
    let world = World::new();
    let ana = world.device(1);
    *world.server.drops.lock().unwrap() = usize::MAX;
    let mut mine = ana.open(&world.server, SAVED).await;
    mine.type_at(8, ", 2");
    until(|| mine.query.inner.lock().session.is_stored()).await;
    ana.editing.close().await;
    drop((mine, ana));

    *world.server.drops.lock().unwrap() = 0;
    let ana = world.device(1);
    let mut mine = ana.open(&world.server, SAVED).await;
    together(&mut mine).await;
    until(|| world.server.batches() == 1).await;
    assert_eq!(mine.text(), "SELECT 1, 2");
}

#[tokio::test]
async fn a_start_nobody_sends_leaves_the_next_one_waiting_only_until_the_server_gives_up() {
    let world = World::new();
    let (ana, bo) = (world.device(1), world.device(2));
    *world.server.drops.lock().unwrap() = usize::MAX;
    drop(ana.open(&world.server, SAVED).await);
    streams(&bo);
    let gives_up = async {
        until(|| world.server.count(&bo, "join") == 2).await;
        *world.server.drops.lock().unwrap() = 0;
        *world.server.log.lock().unwrap() = None;
    };
    let (mut theirs, ()) = tokio::join!(bo.open(&world.server, SAVED), gives_up);
    together(&mut theirs).await;
    assert!(world.server.log.lock().unwrap().as_ref().unwrap().snapshot.is_some());
}

// The end that only the person can go on from is said, and no session takes the place of this one by itself.
async fn says_that_it_split(editor: &mut Editor) {
    // This split is only said, so a cursor message still needs a text that is all numbered.
    until(|| !editor.take().state.unsent).await;
    let inner = &editor.query.inner;
    inner.lock().session.ends(Over::Split);
    inner.kick.notify_one();
    let split = LivePhase::Stopped {
        code: "sync.live.split",
        again: true,
    };
    until(|| editor.phase() == split).await;
}

#[tokio::test]
async fn joining_that_takes_too_long_says_why_and_goes_on_when_the_person_tries_again() {
    let world = World::new();
    let ana = world.device(1);
    let query = ana.editing.open(place(), texts(SAVED), Arc::new(Silent)).await.unwrap();
    *world.server.refuses.lock().unwrap() = Some(NotTaken {
        why: Refused::Later(Some(60_000)),
        error: TransportError::Server {
            status: 500,
            code: "internal".to_owned(),
            retry_after_ms: None,
        },
        format: None,
    });
    let text = query.attach().encode_utf16().collect();
    let mut mine = Editor { query, text };
    until(|| mine.query.state().phase != LivePhase::CatchingUp).await;
    let late = LivePhase::Stopped {
        code: "sync.server",
        again: true,
    };
    assert_eq!(mine.phase(), late);

    *world.server.refuses.lock().unwrap() = None;
    mine.type_at(8, ", 2");
    mine.query.join_again();
    together(&mut mine).await;
    until(|| world.server.batches() == 1).await;
    says_that_it_split(&mut mine).await;
}

#[tokio::test]
async fn trying_again_while_the_next_session_is_on_its_way_hides_no_later_end() {
    let world = World::new();
    let ana = world.device(1);
    let mut mine = ana.open(&world.server, SAVED).await;
    together(&mut mine).await;
    let holds = world.server.joins.lock().await;
    world.server.end_log();
    until(|| {
        mine.take();
        world.server.count(&ana, "join") == 2
    })
    .await;
    mine.query.join_again();
    drop(holds);
    together(&mut mine).await;
    says_that_it_split(&mut mine).await;
}

#[tokio::test]
async fn trying_again_while_the_old_session_is_read_hides_no_later_end() {
    let world = World::new();
    let (ana, mut mine, _bo, mut theirs) = world.pair().await;
    until(|| world.server.count(&ana, "show") > 0).await;
    world.server.stream(&ana, false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    theirs.type_at(0, "-- b\n");
    until(|| world.server.batches() == 1).await;
    let holds = world.server.reads.lock().await;
    world.server.end_session(&ana);
    mine.type_at(8, ", 2");
    until(|| !mine.query.inner.lock().rejoined.is_empty()).await;
    mine.query.join_again();
    assert!(mine.query.inner.lock().asked_again);
    drop(holds);
    same(&mut mine, &mut theirs, "-- b\nSELECT 1, 2").await;
    says_that_it_split(&mut mine).await;
}

#[tokio::test]
async fn the_text_the_tab_showed_before_needs_nobody_to_confirm_it() {
    let world = World::new();
    let ana = world.device(1);
    let mut mine = ana.open(&world.server, SAVED).await;
    together(&mut mine).await;
    mine.query.leave().await;
    drop(mine);

    for (tab, unconfirmed) in [(SAVED, false), ("SELECT 2", true)] {
        let mut mine = ana.open(&world.server, tab).await;
        together(&mut mine).await;
        assert_eq!(mine.query.state().unconfirmed, unconfirmed, "{tab}");
        mine.query.leave().await;
    }

    let mut mine = ana.open(&world.server, SAVED).await;
    together(&mut mine).await;
    let bo = world.device(2);
    let mut theirs = bo.open(&world.server, SAVED).await;
    theirs.type_at(8, ", 2");
    same(&mut mine, &mut theirs, "SELECT 1, 2").await;
}
