// The iCloud pass (0054, The CloudKit transport; Scheduling): the account signed in now, its state file, the zone, the
// fetch and then the push. Another iCloud account deletes the last account's state file and starts its own from a full
// fetch, and nothing goes up until the person picks Move my data or Start empty (0066, Rules). A call that finds the
// account changed ends the pass with nothing of its results kept and drops the state file, so the next pass reads the
// account again. A removed zone clears the state and nothing goes up until the person asks to upload again, even once
// another device made the zone again. On the Mac, the Swift engine's metadata is imported at the first pass over a
// state file and written back after every pass while the previous stable runs that engine (0054, Downgrade mirror).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_records::cloudkit::record_type_of;

use super::{PushReport, Pusher, Waits, zone};
use crate::adapters::approval::{self, Earlier, Queue, Tally};
use crate::adapters::categories::DeviceCategories;
use crate::api::adapter::LocalChange;
use crate::api::adapter::RecordAdapter;
use crate::api::cloudkit::{CloudKitFailure, CloudKitTransport};
use crate::api::control::{
    HeldRecord, HeldRecordReason, NewIdentityChoice, NewIdentityPlan, PassReason, RecordApproval, SyncCategories,
    SyncControl, SyncPhase, SyncStatus, Unsynced,
};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey};
use crate::api::legacy::LegacyMirror;
use crate::api::state::{
    BaseRow, HeldReason, MovePhase, MoveRow, Provider, PushWait, Row, RowKey, RowRange, Standing, StateFiles,
    StateIdentity, StateStore, StateTxn, SyncTrust, Table,
};
use crate::cloudkit::fetch::{Categories, FetchReport, Fetcher, SCOPE, listed_key, read_everything_again};
use crate::cloudkit::legacy::{Context, LegacyLink};
use crate::engine::{
    Adapters, Clock, EngineEvents, Journal, JournalEntry, JournalIds, MY_QUERIES, Pass, QueryCarrier, StopSignal,
    Waiting, Word, of_mine,
};
use crate::moves::MoveFence;

const MOVED: &str = "sync with iCloud once this device's data moved to TablePro Sync";
const CLOSED: &str = "use an iCloud engine the app closed";

// The Swift engine's fallback timer, for changes no CloudKit push announced.
const FALLBACK: Duration = Duration::from_secs(15 * 60);

// The iCloud side of a move: the account, this device's CloudKit bases and, from a full fetch, every record the zone
// lists, by the ids the zone names them with.
#[derive(Debug, Clone, PartialEq)]
pub struct IcloudCopy {
    pub account: Option<String>,
    pub bases: Vec<BaseRow>,
    pub listed: Option<BTreeSet<RecordKey>>,
    // The connections the file recorded kept off sync: what was theirs never reads as this device's deletion.
    pub kept_off: BTreeSet<uuid::Uuid>,
    // The deletions the zone sent this device's passes, which a move with no listing reads (0086).
    pub deleted: BTreeSet<RecordKey>,
}

pub struct CloudKitParts {
    pub transport: Arc<dyn CloudKitTransport>,
    pub files: Arc<dyn StateFiles>,
    pub adapters: Vec<Arc<dyn RecordAdapter>>,
    pub categories: Categories,
    pub clock: Arc<dyn Clock>,
    pub stop: StopSignal,
    pub journal: Journal,
    pub events: Option<Arc<dyn EngineEvents>>,
    // The iCloud account whose state file this device used last, which the host keeps as the Swift engine kept its
    // account; None on first use. `CloudKitSync::account` says what to keep. The state files cannot be listed, so this
    // is how a switch made while the app was closed deletes the old account's file.
    pub last_account: Option<String>,
    // Hears after each pass what iCloud has of My Queries.
    pub carrier: QueryCarrier,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudKitReport {
    pub account: String,
    // The account this device synced with before, whose state file the pass deleted.
    pub switched_from: Option<String>,
    // This device made the zone: it had never seen it, or the person asked to upload again.
    pub zone_made: bool,
    pub fetch: FetchReport,
    pub push: PushReport,
    // How long until the first record CloudKit asked to wait may go again, while one waits.
    pub waiting_ms: Option<u64>,
    // What held the push back: the fetch ran, and nothing went up.
    pub push_wait: Option<PushWait>,
}

impl CloudKitReport {
    // CloudKit asked a record to wait, or to be tried again later: the scheduler waits it out as a throttle, so the
    // pass after it sends what waited (0054, Scheduling).
    pub fn throttle(&self) -> Option<CloudKitFailure> {
        let retry_after_ms = self
            .fetch
            .retry_after_ms
            .max(self.push.retry_after_ms)
            .or(self.waiting_ms);
        (retry_after_ms.is_some() || self.push.throttled || self.fetch.throttled)
            .then_some(CloudKitFailure::Throttled { retry_after_ms })
    }
}

#[derive(Default)]
struct Session {
    // The account whose state file this device uses; it outlives a dropped file.
    account: Option<String>,
    state: Option<Arc<dyn StateStore>>,
    // The last pass found the zone removed.
    zone_removed: bool,
    waits: Waits,
    // What the open found of the state file's sync tables was acted on, once per open, as the service's pass does.
    stale_handled: bool,
    // The Swift engine's metadata was read for this state file.
    legacy_checked: bool,
    // This account's file came from a switch, and its zone row does not hold the wait for the person's choice yet:
    // the count of changes the last account's file held unsent.
    choice_owed: Option<u64>,
}

pub struct CloudKitSync {
    transport: Arc<dyn CloudKitTransport>,
    files: Arc<dyn StateFiles>,
    adapters: Vec<Arc<dyn RecordAdapter>>,
    // Set by the person at any time, outside the pass, which reads them before each modify call.
    categories: Mutex<Categories>,
    // A category turned on: the next pass reads the zone whole.
    read_again: AtomicBool,
    clock: Arc<dyn Clock>,
    stop: StopSignal,
    journal: Journal,
    events: Option<Arc<dyn EngineEvents>>,
    // One pass at a time per state file (0054, Scheduling).
    session: tokio::sync::Mutex<Session>,
    // The session's account, readable while a pass runs.
    account: Mutex<Option<String>>,
    status: Mutex<SyncStatus>,
    // The values waiting as the app was last told of them, and what the log last said was held or waiting.
    approvals_mark: Mutex<[u8; 32]>,
    waiting_logged: Mutex<Waiting>,
    legacy: Option<LegacyLink>,
    carrier: QueryCarrier,
    stale_move_dropped: AtomicBool,
    // The app is done with the engine: no state file opens for it again.
    closed: AtomicBool,
}

// What a move meets the service with from the state file: the bases, the connections the file recorded kept off sync
// and the deletions the zone sent. The account and the listing are the caller's. `refill_begun`: the engine's pass
// already started the refill a restored or replaced file owes, which the scope row then tracks.
pub async fn copy_rows(state: &dyn StateStore, refill_begun: bool) -> Result<IcloudCopy, SyncError> {
    let mut txn = state.begin().await?;
    let bases = bases_in(txn.as_mut()).await?;
    let kept_off = txn
        .scan(&RowRange::ScopeKind(
            Table::Standing,
            SCOPE,
            crate::api::ids::KindName::of(tablepro_records::Kind::Connection),
        ))
        .await?
        .into_iter()
        .filter_map(|row| match row {
            Row::Standing(row) if row.standing != Standing::Syncs => uuid::Uuid::parse_str(&row.key.record_id).ok(),
            _ => None,
        })
        .collect();
    let deleted = if refills(state, txn.as_mut(), refill_begun).await? {
        BTreeSet::new()
    } else {
        deletions_in(txn.as_mut()).await?
    };
    Ok(IcloudCopy {
        account: None,
        bases,
        listed: None,
        kept_off,
        deleted,
    })
}

async fn bases_in(txn: &mut dyn StateTxn) -> Result<Vec<BaseRow>, SyncError> {
    let rows = txn.scan(&RowRange::Scope(Table::Bases, SCOPE)).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| match row {
            Row::Base(base) => Some(base),
            _ => None,
        })
        .collect())
}

async fn deletions_in(txn: &mut dyn StateTxn) -> Result<BTreeSet<RecordKey>, SyncError> {
    let rows = txn.scan(&RowRange::Scope(Table::ZoneDeletions, SCOPE)).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| match row {
            Row::ZoneDeletion(row) => Some(row.key),
            _ => None,
        })
        .collect())
}

// A restored or replaced file's rows may be older than a record saved again since, until a refill read the zone.
async fn refills(state: &dyn StateStore, txn: &mut dyn StateTxn, begun: bool) -> Result<bool, SyncError> {
    Ok((state.opened().sync_tables == SyncTrust::Refill && !begun)
        || matches!(txn.get(&RowKey::Scope(SCOPE)).await?, Some(Row::Scope(scope)) if scope.refill))
}

// What an iCloud file from before sync was turned off still says of My Queries. One that waits for a refill says
// nothing, so what relies on it waits too. Nor does one a pass left between a store write and its commit: its base would
// read a query the pass removed as one the person deleted.
pub async fn tell_last_file(state: &dyn StateStore, carrier: &QueryCarrier) -> Result<(), SyncError> {
    let mut txn = state.begin().await?;
    let cut_short = txn
        .scan(&RowRange::Scope(Table::PendingBases, SCOPE))
        .await?
        .iter()
        .any(|row| matches!(row, Row::PendingBase(base) if of_mine(&base.key)));
    if !cut_short && !refills(state, txn.as_mut(), false).await? {
        carrier.last_file(bases_in(txn.as_mut()).await?, deletions_in(txn.as_mut()).await?);
    }
    Ok(())
}

fn identity(account: &str) -> StateIdentity {
    StateIdentity::ICloud {
        user_record_name: account.to_owned(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CloudKitSync {
    pub fn new(parts: CloudKitParts) -> Self {
        parts.carrier.icloud_wakes(&parts.journal);
        Self {
            transport: parts.transport,
            files: parts.files,
            adapters: parts.adapters,
            categories: Mutex::new(parts.categories),
            read_again: AtomicBool::new(false),
            clock: parts.clock,
            stop: parts.stop,
            journal: parts.journal,
            events: parts.events,
            account: Mutex::new(parts.last_account.clone()),
            session: tokio::sync::Mutex::new(Session {
                account: parts.last_account,
                ..Session::default()
            }),
            status: Mutex::new(SyncStatus {
                provider: Some(Provider::ICloud),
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
            legacy: None,
            carrier: parts.carrier,
            stale_move_dropped: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        }
    }

    // The Mac's Swift sync metadata, while the previous stable runs the Swift engine. Called on the runtime: the
    // journal's marks reach the host from a task of their own.
    #[must_use]
    pub fn with_legacy_mirror(mut self, mirror: Arc<dyn LegacyMirror>) -> Self {
        let (link, marks) = LegacyLink::new(mirror, Arc::clone(&self.clock));
        // With no account synced before there is no state file whose bases name an owner.
        if lock(&self.account).is_none() {
            link.no_owners();
        }
        self.journal.observe(marks);
        self.legacy = Some(link);
        self
    }

    // Returns once the journal signals so far have marked the Swift metadata, for the app to await as it quits; fails
    // while the host refuses a mark.
    pub async fn flush_legacy_marks(&self) -> Result<(), SyncError> {
        match &self.legacy {
            Some(legacy) => legacy.flush().await,
            None => Ok(()),
        }
    }

    pub const fn journal(&self) -> &Journal {
        &self.journal
    }

    pub const fn stop_signal(&self) -> &StopSignal {
        &self.stop
    }

    // The account whose state file the device uses now, for the host to keep and hand back at the next launch.
    pub fn account(&self) -> Option<String> {
        lock(&self.account).clone()
    }

    // A category turned off sends nothing from the running pass's next call on. One turned on is read whole on the next
    // fetch: a delta never sends again what earlier fetches passed over, and the deletions that waited for it apply
    // once a full fetch read it.
    pub fn set_categories(&self, categories: Categories) {
        let mut held = lock(&self.categories);
        let turned_on = self
            .adapters
            .iter()
            .any(|adapter| categories.syncs(adapter.kind()) && !held.syncs(adapter.kind()));
        *held = categories;
        if turned_on {
            self.read_again.store(true, Ordering::SeqCst);
        }
    }

    fn set_phase(&self, phase: SyncPhase) {
        lock(&self.status).phase = phase;
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }

    pub async fn run_pass(&self, why: PassReason) -> Result<CloudKitReport, SyncError> {
        let mut session = self.session.lock().await;
        self.run_locked(&mut session, why).await
    }

    // The app is done with the engine: it stops, the pass in flight ends, and the state file goes, opened for it no
    // more, once what the pass left of a change to it landed.
    pub async fn close(&self) {
        self.stop.stop();
        self.closed.store(true, Ordering::SeqCst);
        self.session.lock().await.state = None;
        self.files.settled().await;
    }

    // The state file of the account this engine syncs, opened if no pass opened it yet: a move reads and marks it
    // whether or not iCloud ran in this process.
    async fn move_file(&self, session: &Session) -> Result<Option<Arc<dyn StateStore>>, SyncError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(SyncError::NotAllowed { what: CLOSED });
        }
        let state = match (&session.state, &session.account) {
            (Some(state), _) => Arc::clone(state),
            (None, Some(account)) => self.files.open(identity(account)).await?,
            (None, None) => return Ok(None),
        };
        // A restored or replaced file's move row is no move of today's: it goes before anything reads it.
        if state.opened().sync_tables == SyncTrust::Refill && !self.stale_move_dropped.swap(true, Ordering::SeqCst) {
            let mut txn = state.begin().await?;
            txn.delete(&RowKey::Move).await?;
            txn.commit().await?;
        }
        Ok(Some(state))
    }

    async fn mark_move(
        &self,
        state: &dyn StateStore,
        phase: MovePhase,
        fence: &MoveFence<'_>,
    ) -> Result<(), SyncError> {
        let mut txn = state.begin().await?;
        txn.put(Row::Move(MoveRow {
            from: Some(Provider::ICloud),
            target: Provider::Service,
            phase,
        }))
        .await?;
        txn.commit_holding(Box::new(fence.hold().await?)).await?;
        Ok(())
    }

    // The move to TablePro Sync this file holds, if this device started one.
    pub async fn open_move(&self) -> Result<Option<MoveRow>, SyncError> {
        let session = self.session.lock().await;
        let Some(state) = self.move_file(&session).await? else {
            return Ok(None);
        };
        Ok(match state.begin().await?.get(&RowKey::Move).await? {
            Some(Row::Move(row)) if row.target == Provider::Service => Some(row),
            _ => None,
        })
    }

    // Everything arrived on TablePro Sync: the file stays moved, and iCloud never syncs it again until a move back.
    pub(crate) async fn finish_move(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        if let Some(state) = self.move_file(&session).await? {
            self.mark_move(state.as_ref(), MovePhase::Done, fence).await?;
        }
        Ok(())
    }

    // The move to TablePro Sync this file holds ends without a move back, since the person chose another provider
    // (`Mover::end_moves`).
    pub(crate) async fn end_move(
        &self,
        held: &std::collections::HashSet<RecordKey>,
        ending: crate::moves::Ending,
    ) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        let Some(state) = self.move_file(&session).await? else {
            return Ok(());
        };
        let mut txn = state.begin().await?;
        if let Some(Row::Move(MoveRow {
            target: Provider::Service,
            phase,
            ..
        })) = txn.get(&RowKey::Move).await?
            && ending.ends(phase)
        {
            crate::moves::reopen_for_icloud(txn.as_mut(), held).await?;
            txn.commit().await?;
        }
        Ok(())
    }

    // A file this device moved to TablePro Sync never syncs on iCloud again, after a restart too, so nothing the move
    // brought into the stores goes to iCloud (0054, Moving between providers). No CloudKit call runs for it.
    async fn moved_out(&self, session: &Session) -> Result<bool, SyncError> {
        let Some(state) = self.move_file(session).await? else {
            return Ok(false);
        };
        Ok(matches!(
            state.begin().await?.get(&RowKey::Move).await?,
            Some(Row::Move(MoveRow {
                target: Provider::Service,
                ..
            }))
        ))
    }

    // A move to TablePro Sync begins (0054, Moving between providers, step 1): a last pass sends what waited, then the
    // engine stops for good and the file is marked moved, so nothing of what the move then brings into the stores goes
    // to iCloud, after a restart too. A move called again after it stopped short finds the engine stopped and runs no
    // pass.
    pub(crate) async fn stop_for_move(&self, fence: &MoveFence<'_>) -> Result<(), SyncError> {
        let mut session = self.session.lock().await;
        if !self.stop.is_stopped() {
            match self.run_locked(&mut session, PassReason::Person).await {
                Ok(_) => {}
                // A zone that is gone has nothing to send to; the move goes on without it.
                Err(SyncError::CloudKit(CloudKitFailure::ZoneNotFound | CloudKitFailure::ZoneDeletedByUser))
                    if session.zone_removed => {}
                // A file that moved already runs no pass.
                Err(SyncError::NotAllowed { what }) if what == MOVED => {}
                Err(error) => return Err(error),
            }
            self.stop.stop();
        }
        if let Some(state) = self.move_file(&session).await? {
            let held = state.begin().await?.get(&RowKey::Move).await?;
            if !matches!(
                held,
                Some(Row::Move(MoveRow {
                    target: Provider::Service,
                    ..
                }))
            ) {
                self.mark_move(state.as_ref(), MovePhase::Open, fence).await?;
            }
        }
        Ok(())
    }

    async fn rows_of(state: Option<Arc<dyn StateStore>>, session: &Session) -> Result<IcloudCopy, SyncError> {
        // While the session holds a file, `move_file` hands back that one, and `stale_handled` says a pass began the
        // refill it owed.
        let refill_begun = session.state.is_some() && session.stale_handled;
        let copy = match state {
            Some(state) => copy_rows(state.as_ref(), refill_begun).await?,
            None => IcloudCopy {
                account: None,
                bases: Vec::new(),
                listed: None,
                kept_off: BTreeSet::new(),
                deleted: BTreeSet::new(),
            },
        };
        Ok(IcloudCopy {
            account: session.account.clone(),
            ..copy
        })
    }

    // What the move meets the service's copies with, once the engine stopped: this device's CloudKit bases, and every
    // record the zone lists now, read from a full fetch that writes nothing, so a deletion made on iCloud after another
    // device moved still shows. A zone that is gone, or another account signed in, lists nothing the move can trust:
    // the deletions the zone sent this device's passes stand in for the listing.
    pub async fn copy_for_move(&self) -> Result<IcloudCopy, SyncError> {
        let session = self.session.lock().await;
        let copy = Self::rows_of(self.move_file(&session).await?, &session).await?;
        let signed_in = self.transport.account_status().await?.user_record_name;
        let listed = match &session.account {
            Some(account) if *account == signed_in && !session.zone_removed => self.listing(account).await?,
            _ => None,
        };
        Ok(IcloudCopy { listed, ..copy })
    }

    // The move's copy with no iCloud call, while iCloud traffic is forbidden (0055: TablePro Sync forced with iCloud
    // not allowed) or once the last pass cannot run and the person goes ahead: the engine stops with no last pass and
    // the file is marked moved, and the move meets the service with the state file's CloudKit bases and the deletions
    // the zone sent its earlier passes. No zone is read, so a deletion made on iCloud since this device's last pass is
    // not known.
    pub(crate) async fn copy_without_icloud(&self, fence: &MoveFence<'_>) -> Result<IcloudCopy, SyncError> {
        self.stop.stop();
        let session = self.session.lock().await;
        let state = self.move_file(&session).await?;
        if let Some(state) = &state {
            let held = state.begin().await?.get(&RowKey::Move).await?;
            if !matches!(
                held,
                Some(Row::Move(MoveRow {
                    target: Provider::Service,
                    ..
                }))
            ) {
                self.mark_move(state.as_ref(), MovePhase::Open, fence).await?;
            }
        }
        Self::rows_of(state, &session).await
    }

    async fn listing(&self, account: &str) -> Result<Option<BTreeSet<RecordKey>>, SyncError> {
        let mut listed = BTreeSet::new();
        let mut token = None;
        let mut seen = BTreeSet::new();
        loop {
            let changes = match self.transport.fetch_changes(account.to_owned(), token).await {
                Ok(changes) => changes,
                Err(CloudKitFailure::ZoneNotFound | CloudKitFailure::ZoneDeletedByUser) => return Ok(None),
                Err(failure) => return Err(failure.into()),
            };
            listed.extend(
                changes
                    .changed
                    .iter()
                    .map(|record| record.name.as_str())
                    .chain(changes.unfetched.iter().map(String::as_str))
                    .filter_map(listed_key),
            );
            if !changes.more {
                return Ok(Some(listed));
            }
            if !seen.insert(changes.token.clone()) {
                return Err(SyncError::Malformed { what: "change token" });
            }
            token = Some(changes.token);
        }
    }

    // After a removed zone, the person's answer: the zone is made again and everything this device holds goes up.
    // Refused unless a pass found the zone removed, whether or not another device made it again since.
    pub async fn run_upload_again(&self) -> Result<CloudKitReport, SyncError> {
        let mut session = self.session.lock().await;
        let state = match &session.state {
            Some(state)
                if session.zone_removed || zone::push_wait(state.as_ref()).await? == Some(PushWait::UploadAgain) =>
            {
                Arc::clone(state)
            }
            _ => return Err(SyncError::NotAllowed { what: "upload again" }),
        };
        self.stop.check()?;
        zone::upload_again(state.as_ref()).await?;
        session.zone_removed = false;
        self.run_locked(&mut session, PassReason::Person).await
    }

    async fn run_locked(&self, session: &mut Session, why: PassReason) -> Result<CloudKitReport, SyncError> {
        tracing::debug!(?why, "icloud pass");
        self.carrier.begins();
        self.set_phase(SyncPhase::Syncing);
        let taken = self.journal.take();
        let named = (why == PassReason::Journal).then(|| taken.clone());
        // A pass that stops drops the call in flight, which cancels the Swift task and its CloudKit operation.
        let outcome = tokio::select! {
            outcome = self.run(session, named.as_ref()) => outcome,
            () = self.stop.stopped() => Err(SyncError::Cancelled),
        };
        // What a pass left for later is named again, so the journal pass that follows a wait sends it.
        let left = match &outcome {
            Ok(report) => !report.push.failed.is_empty() || report.throttle().is_some(),
            Err(_) => true,
        };
        if left {
            self.journal.give_back(taken);
        }
        self.finish(session, &outcome, named.is_some()).await;
        if let Ok(report) = &outcome
            && let Err(error) = self.say_what_icloud_has(session, report).await
        {
            tracing::warn!(code = error.code(), "what iCloud has of My Queries was not read");
        }
        outcome
    }

    // Nothing is said while the person has yet to choose what goes up, since Start empty takes the queries off this
    // device, nor after a fetch that left out a change.
    async fn say_what_icloud_has(&self, session: &Session, report: &CloudKitReport) -> Result<(), SyncError> {
        let Some(state) = session
            .state
            .as_ref()
            .filter(|_| report.push_wait.is_none() && !report.fetch.throttled)
        else {
            return Ok(());
        };
        let mut txn = state.begin().await?;
        let mut unsure: BTreeSet<RecordKey> = report.push.failed.iter().map(|(key, _)| key.clone()).collect();
        for table in [Table::Held, Table::PendingBases] {
            for row in txn.scan(&RowRange::Scope(table, SCOPE)).await? {
                match row {
                    Row::Held(row) => unsure.insert(row.key),
                    Row::PendingBase(row) => unsure.insert(row.key),
                    _ => false,
                };
            }
        }
        let bases = bases_in(txn.as_mut()).await?;
        let deleted = deletions_in(txn.as_mut()).await?;
        drop(txn);
        unsure.extend(report.fetch.waits.iter().map(|(key, _)| key.clone()));
        let categories = lock(&self.categories).clone();
        let kinds = MY_QUERIES.into_iter().filter(|kind| categories.syncs(*kind)).collect();
        let word = Word {
            kinds,
            bases,
            deleted,
            unsure,
            ..Word::default()
        };
        self.carrier.says(word, &report.push.gone);
        Ok(())
    }

    async fn run(&self, session: &mut Session, named: Option<&JournalIds>) -> Result<CloudKitReport, SyncError> {
        self.stop.check()?;
        // Before any CloudKit call, so a deletion of an owned record made offline still names its owner for the
        // previous stable (0054, Downgrade mirror).
        if let Some(legacy) = self.legacy.as_ref().filter(|legacy| !legacy.owners_read()) {
            let state = self.move_file(session).await?;
            legacy.owners_from(state.as_deref()).await?;
        }
        if self.moved_out(session).await? {
            self.stop.stop();
            return Err(SyncError::NotAllowed { what: MOVED });
        }
        let account = match self.transport.account_status().await {
            Ok(status) => status.user_record_name,
            Err(failure) => return Err(self.ended(session, failure)),
        };
        let (state, switched_from) = self.open(session, &account).await?;
        self.check_legacy(session, state.as_ref(), &account).await?;
        // What an earlier build kept waiting lands before anything reads the stores (0114, Approvals).
        self.stop.check()?;
        let adapters = Adapters::new(self.adapters.clone());
        self.queue(&state, &adapters).settle_personal(Earlier::Land).await?;
        let mut report = CloudKitReport {
            account: account.clone(),
            switched_from,
            ..CloudKitReport::default()
        };
        let synced = self.sync(session, state.as_ref(), named, &mut report).await;
        let outcome = self.settle(session, state.as_ref(), synced, report).await;
        self.mirror(session, state.as_ref(), &account, named, &outcome).await;
        outcome
    }

    async fn settle(
        &self,
        session: &mut Session,
        state: &dyn StateStore,
        synced: Result<(), SyncError>,
        report: CloudKitReport,
    ) -> Result<CloudKitReport, SyncError> {
        match synced {
            Ok(()) => {
                session.zone_removed = false;
                Ok(report)
            }
            Err(SyncError::CloudKit(failure)) => {
                let gone = matches!(
                    failure,
                    CloudKitFailure::ZoneNotFound | CloudKitFailure::ZoneDeletedByUser
                );
                if gone && zone::seen(state).await? {
                    self.stop.check()?;
                    zone::removed(state).await?;
                    session.zone_removed = true;
                    session.waits = Waits::default();
                    return Err(failure.into());
                }
                Err(self.ended(session, failure))
            }
            Err(error) => Err(error),
        }
    }

    // Once per state file, before anything is fetched.
    async fn check_legacy(
        &self,
        session: &mut Session,
        state: &dyn StateStore,
        account: &str,
    ) -> Result<(), SyncError> {
        let Some(legacy) = &self.legacy else {
            return Ok(());
        };
        if session.legacy_checked {
            return Ok(());
        }
        self.stop.check()?;
        let categories = lock(&self.categories).clone();
        legacy
            .check(state, self.transport.as_ref(), account, &self.adapters, &categories)
            .await?;
        session.legacy_checked = true;
        Ok(())
    }

    // After a pass that kept its state file, whatever the pass committed. A mirror that fails leaves the pass's own
    // outcome as it was: the next pass writes again.
    async fn mirror(
        &self,
        session: &Session,
        state: &dyn StateStore,
        account: &str,
        named: Option<&JournalIds>,
        outcome: &Result<CloudKitReport, SyncError>,
    ) {
        let Some(legacy) = &self.legacy else {
            return;
        };
        let cancelled = matches!(outcome, Err(SyncError::Cancelled)) || self.stop.is_stopped();
        if !session.legacy_checked || session.state.is_none() || cancelled {
            return;
        }
        let categories = lock(&self.categories).clone();
        let written = legacy
            .write(Context {
                state,
                adapters: &self.adapters,
                categories: &categories,
                account,
                zone_removed: session.zone_removed,
                named,
                now_ms: self.clock.now_ms(),
            })
            .await;
        if let Err(error) = written {
            tracing::warn!(code = error.code(), "the downgrade mirror was not written");
        }
    }

    // A call that found another account keeps nothing of its results, and the state file goes with the pass.
    fn ended(&self, session: &mut Session, failure: CloudKitFailure) -> SyncError {
        if failure == CloudKitFailure::AccountChanged {
            session.state = None;
        }
        failure.into()
    }

    // The state file of the account signed in now (0054, Every call is bound to one account). Another account than the
    // one this device synced with deletes that account's file, and any file this account kept from an earlier session,
    // so it starts from a full fetch with nothing an earlier session knew.
    async fn open(
        &self,
        session: &mut Session,
        account: &str,
    ) -> Result<(Arc<dyn StateStore>, Option<String>), SyncError> {
        let switched_from = session.account.clone().filter(|last| last != account);
        if switched_from.is_none()
            && let Some(state) = &session.state
        {
            return Ok((Arc::clone(state), None));
        }
        session.state = None;
        if let Some(last) = &switched_from {
            self.stop.check()?;
            let unsent = self.unsent_in(last).await?;
            self.stop.check()?;
            self.files.delete(identity(last)).await?;
            self.files.delete(identity(account)).await?;
            session.zone_removed = false;
            session.waits = Waits::default();
            session.choice_owed = Some(unsent);
        }
        let state = self.files.open(identity(account)).await?;
        // Another account's file holds another account's last sync.
        let kept = state.last_synced_ms().await.unwrap_or_else(|error| {
            tracing::warn!(code = error.code(), "the last sync time was not read");
            None
        });
        lock(&self.status).last_synced_ms = kept;
        session.stale_handled = false;
        session.legacy_checked = false;
        if let Some(legacy) = &self.legacy {
            legacy.forget();
        }
        session.account = Some(account.to_owned());
        // After a switch the host learns the new account only once its file holds the wait for the person's choice,
        // so a crash before that switches again at the next launch rather than pushing unasked.
        if session.choice_owed.is_none() {
            *lock(&self.account) = Some(account.to_owned());
        }
        session.state = Some(Arc::clone(&state));
        Ok((state, switched_from))
    }

    async fn sync(
        &self,
        session: &mut Session,
        state: &dyn StateStore,
        named: Option<&JournalIds>,
        report: &mut CloudKitReport,
    ) -> Result<(), SyncError> {
        if !zone::seen(state).await? {
            self.stop.check()?;
            self.transport.ensure_zone(report.account.clone()).await?;
            zone::saw(state).await?;
            report.zone_made = true;
        }
        if let Some(unsent) = session.choice_owed {
            self.stop.check()?;
            zone::wait(state, Some(PushWait::AccountChoice { unsent })).await?;
            session.choice_owed = None;
            *lock(&self.account) = Some(report.account.clone());
        }
        // After the zone's row exists, so a file that lost it to the restore refills too.
        if !session.stale_handled {
            if state.opened().sync_tables == SyncTrust::Refill {
                self.stop.check()?;
                zone::refill(state).await?;
            }
            session.stale_handled = true;
        }
        self.count_recovery_wait(state).await?;
        // Taken together under the lock `set_categories` holds as it sets the flag, so a kind turned on is read whole by
        // the pass that has it on.
        let (categories, read_again) = {
            let held = lock(&self.categories);
            (held.clone(), self.read_again.swap(false, Ordering::SeqCst))
        };
        if read_again && let Err(error) = read_everything_again(state).await {
            self.read_again.store(true, Ordering::SeqCst);
            return Err(error);
        }
        let now_ms = self.clock.now_ms();
        let fetcher = Fetcher::new(self.transport.as_ref(), state, &self.adapters, categories)?
            .stopped_by(self.stop.clone())
            .waiting(session.waits.keys(now_ms));
        report.fetch = fetcher.fetch().await?;
        for (key, wait) in &report.fetch.waits {
            session.waits.hold(key.clone(), now_ms, *wait);
        }
        // Download only while the push waits for the person (0066, Rules).
        report.push_wait = zone::push_wait(state).await?;
        if report.push_wait.is_some() {
            return Ok(());
        }
        self.stop.check()?;
        let pusher = Pusher::new(&fetcher, &self.stop, self.clock.now_ms()).following(&self.categories);
        report.push = pusher.push(&mut session.waits, named).await?;
        report.waiting_ms = session.waits.next_in(self.clock.now_ms());
        Ok(())
    }

    // The wait an integrity recovery wrote counts what this device would send before a host reads it
    // (`integrity::ask_again`).
    async fn count_recovery_wait(&self, state: &dyn StateStore) -> Result<(), SyncError> {
        let uncounted = Some(PushWait::AccountChoice {
            unsent: PushWait::UNCOUNTED,
        });
        if zone::push_wait(state).await? != uncounted {
            return Ok(());
        }
        let categories = lock(&self.categories).clone();
        let fetcher = Fetcher::new(self.transport.as_ref(), state, &self.adapters, categories)?;
        let unsent = Pusher::new(&fetcher, &self.stop, self.clock.now_ms()).unsent().await?;
        drop(fetcher);
        self.stop.check()?;
        zone::wait(state, Some(PushWait::AccountChoice { unsent })).await
    }

    // The changes the last account's file holds that never went up, counted before it goes. A file that never saw its
    // zone holds no account's changes.
    async fn unsent_in(&self, account: &str) -> Result<u64, SyncError> {
        let state = self.files.open(identity(account)).await?;
        if !zone::seen(state.as_ref()).await? {
            return Ok(0);
        }
        let categories = lock(&self.categories).clone();
        let fetcher = Fetcher::new(self.transport.as_ref(), state.as_ref(), &self.adapters, categories)?;
        Pusher::new(&fetcher, &self.stop, self.clock.now_ms()).unsent().await
    }

    // The account choice the session's file waits for: its file, the count and the account it is for.
    async fn account_choice(&self, session: &Session) -> Result<(Arc<dyn StateStore>, u64, String), SyncError> {
        if let (Some(state), Some(account)) = (&session.state, &session.account)
            && let Some(PushWait::AccountChoice { unsent }) = zone::push_wait(state.as_ref()).await?
        {
            return Ok((Arc::clone(state), unsent, account.clone()));
        }
        Err(SyncError::NotAllowed {
            what: "choose for a new account",
        })
    }

    // Move my data clears the wait an account switch left, and the next pass sends what this device holds. Start empty
    // first takes the synced records off this device, where the last account's zone keeps them, keeps the Local only
    // ones, and forgets what the new account's file knew of its zone, so the pass fills the device from a full fetch.
    // The wait clears last, so a crash before asks again. Refused unless the zone's push waits for that choice, and
    // an answer shown for another account than the one signed in now changes nothing.
    pub async fn run_new_identity_choice(
        &self,
        choice: NewIdentityChoice,
        shown_for: &str,
    ) -> Result<CloudKitReport, SyncError> {
        let mut session = self.session.lock().await;
        let (state, _, waiting_for) = self.account_choice(&session).await?;
        self.stop.check()?;
        let signed_in = match self.transport.account_status().await {
            Ok(status) => status.user_record_name,
            Err(failure) => return Err(self.ended(&mut session, failure)),
        };
        if shown_for != waiting_for || signed_in != waiting_for {
            return Err(SyncError::Changed { what: "account" });
        }
        if choice == NewIdentityChoice::StartEmpty {
            self.stop.check()?;
            self.carrier.unsay();
            zone::forget(state.as_ref()).await?;
            let categories = lock(&self.categories).clone();
            let fetcher = Fetcher::new(self.transport.as_ref(), state.as_ref(), &self.adapters, categories)?;
            let kept = Pusher::new(&fetcher, &self.stop, self.clock.now_ms())
                .leave_settings_behind()
                .await?;
            drop(fetcher);
            self.stop.check()?;
            let mut txn = state.begin().await?;
            for row in kept {
                txn.put(row).await?;
            }
            txn.commit().await?;
            self.leave_synced_records().await?;
        }
        self.stop.check()?;
        zone::wait(state.as_ref(), None).await?;
        self.run_locked(&mut session, PassReason::Person).await
    }

    // Every record that syncs leaves its store, settings aside (`Pusher::leave_settings_behind`). Local only records
    // stay, and so does what a store cannot read, whose standing it cannot tell; the connections go last, so no record
    // of one reads as unknown and stays.
    async fn leave_synced_records(&self) -> Result<(), SyncError> {
        let mut adapters: Vec<&Arc<dyn RecordAdapter>> = self
            .adapters
            .iter()
            .filter(|adapter| record_type_of(adapter.kind()).is_some() && !adapter.kind().is_settings())
            .collect();
        adapters.sort_by_key(|adapter| adapter.kind() == tablepro_records::Kind::Connection);
        for adapter in adapters {
            let held = adapter.records(SCOPE).await?;
            let leaving: Vec<LocalChange> = held
                .records
                .into_iter()
                .filter(|record| record.standing == Standing::Syncs)
                .map(|record| LocalChange::Delete {
                    record_id: record.record_id,
                })
                .collect();
            if !leaving.is_empty() {
                self.stop.check()?;
                adapter.apply(SCOPE, leaving).await?;
            }
        }
        Ok(())
    }

    // The approval queue over this session's state file and the stores (0054, Rules for both providers).
    fn queue<'q>(&'q self, state: &'q Arc<dyn StateStore>, adapters: &'q Adapters) -> Queue<'q> {
        Queue {
            state,
            adapters,
            fence: &self.stop,
        }
    }

    // The records held by id and the values waiting for the person.
    async fn counts(&self, session: &Session) -> Option<(u32, Tally, Waiting, Unsynced)> {
        let state = session.state.as_ref()?;
        let mut txn = state.begin().await.ok()?;
        let held = txn.scan(&RowRange::Scope(Table::Held, SCOPE)).await.ok()?;
        let approvals = txn.scan(&RowRange::Scope(Table::Approvals, SCOPE)).await.ok()?;
        drop(txn);
        let tally = approval::tally(approvals.iter().filter_map(|row| match row {
            Row::Approval(row) => Some(row),
            _ => None,
        }));
        let waiting = Waiting::of(held.iter().chain(&approvals));
        Some((
            u32::try_from(held.len()).unwrap_or(u32::MAX),
            tally,
            waiting,
            unsynced(&held),
        ))
    }

    // A decision may write My Queries outside a pass.
    fn deciding(&self, key: &RecordKey) {
        if key.kind.known().is_some_and(|kind| MY_QUERIES.contains(&kind)) {
            self.carrier.unsay();
            self.journal.pass_soon(PassReason::Person);
        }
    }

    // A decision changed the values waiting and maybe a store: the counts and the app follow.
    async fn decided(&self, session: &Session) {
        if let Some((_, tally, _, _)) = self.counts(session).await {
            self.take_tally(tally);
        }
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }

    // Into the status; the app hears of a change to the values waiting, whatever their count.
    fn take_tally(&self, tally: Tally) {
        lock(&self.status).waiting_approvals = tally.records;
        let changed = std::mem::replace(&mut *lock(&self.approvals_mark), tally.mark) != tally.mark;
        if let (true, Some(events)) = (changed, &self.events) {
            events.approvals_changed();
        }
    }

    // A journal pass diffs only what it was told of, so the count it saw is not what waits.
    async fn finish(&self, session: &Session, outcome: &Result<CloudKitReport, SyncError>, journal_only: bool) {
        let held = self.counts(session).await;
        let now = self.clock.now_ms();
        // A throttled pass is the scheduler's failure, which backs off from it.
        let synced = matches!(outcome, Ok(report) if report.throttle().is_none());
        if synced
            && let Some(state) = &session.state
            && let Err(error) = state.set_last_synced_ms(now).await
        {
            tracing::warn!(code = error.code(), "the last sync time was not kept");
        }
        let mut status = lock(&self.status);
        status.last_pass_ms = Some(now);
        match outcome {
            Ok(report) => {
                if synced {
                    status.last_synced_ms = Some(now);
                }
                // A record the store refused is held, never dropped silently: the pass that held it says so.
                status.problem = (report.fetch.counts.refused > 0).then_some(crate::api::error::UNREADABLE);
                if !journal_only {
                    status.queued_changes = u32::try_from(report.push.queued).unwrap_or(u32::MAX);
                }
                status.phase = match report.push_wait {
                    None => SyncPhase::Idle,
                    Some(PushWait::AccountChoice { .. }) => SyncPhase::NewIdentity,
                    Some(PushWait::UploadAgain) => SyncPhase::ZoneRemoved,
                };
            }
            Err(error) => {
                status.problem = Some(error.code());
                status.phase = if self.stop.is_stopped() {
                    SyncPhase::Off
                } else if session.zone_removed {
                    SyncPhase::ZoneRemoved
                } else {
                    SyncPhase::Idle
                };
            }
        }
        if let Some((held, _, _, unsynced)) = &held {
            status.held = *held;
            status.unsynced = *unsynced;
        }
        drop(status);
        if let Some((_, tally, waiting, _)) = held {
            let mut logged = lock(&self.waiting_logged);
            waiting.log(&logged);
            *logged = waiting;
            drop(logged);
            self.take_tally(tally);
        }
        if let Some(events) = &self.events {
            events.status_changed();
        }
    }
}

// A wait, as a value for the person or a kind this build does not know, is not counted.
fn unsynced(held: &[Row]) -> Unsynced {
    let mut unsynced = Unsynced::NONE;
    for row in held {
        if let Row::Held(row) = row {
            match row.reason {
                HeldReason::Unreadable | HeldReason::RefusedInRefill => unsynced.unreadable += 1,
                HeldReason::Collides => unsynced.other += 1,
                HeldReason::UnknownKind
                | HeldReason::AwaitingApproval
                | HeldReason::AwaitingDeviceApproval
                | HeldReason::AwaitingStore => {}
            }
        }
    }
    unsynced
}

#[async_trait]
impl Pass for CloudKitSync {
    async fn pass(&self, why: PassReason) -> Result<(), SyncError> {
        let report = self.run_pass(why).await?;
        report.throttle().map_or(Ok(()), |throttle| Err(throttle.into()))
    }

    fn poll_interval(&self) -> Duration {
        FALLBACK
    }

    fn waiting(&self, retry_in_ms: Option<u64>) {
        let phase = lock(&self.status).phase;
        match retry_in_ms {
            Some(retry_in_ms) => self.set_phase(SyncPhase::Waiting { retry_in_ms }),
            None if matches!(phase, SyncPhase::Waiting { .. }) => self.set_phase(SyncPhase::Idle),
            None => {}
        }
    }
}

#[async_trait]
impl SyncControl for CloudKitSync {
    fn status(&self) -> SyncStatus {
        lock(&self.status).clone().shown()
    }

    async fn sync_now(&self, why: PassReason) -> Result<(), SyncError> {
        self.run_pass(why).await.map(|_| ())
    }

    // An off kind sends nothing and takes nothing; one turned on is read whole by the pass this asks for (0054, Rules
    // for both providers). The password switch is the Keychain's on iCloud, which syncs secrets itself.
    async fn set_categories(&self, categories: SyncCategories) -> Result<(), SyncError> {
        let on = Categories::new(DeviceCategories::from(&categories).on());
        let changed = *lock(&self.categories) != on;
        CloudKitSync::set_categories(self, on);
        if changed {
            self.journal.pass_soon(PassReason::Person);
        }
        Ok(())
    }

    // A store the app still keeps tells what its write changed, as a core store's journal does (0060).
    async fn host_changed(&self, kind: KindName, written: Vec<String>, deleted: Vec<String>) -> Result<(), SyncError> {
        let Some(kind) = kind.known() else {
            return Err(SyncError::Unknown { what: "kind" });
        };
        self.journal.changed(&[JournalEntry { kind, written, deleted }]);
        Ok(())
    }

    async fn upload_again(&self) -> Result<(), SyncError> {
        self.run_upload_again().await.map(|_| ())
    }

    async fn plan_new_identity(&self) -> Result<NewIdentityPlan, SyncError> {
        let session = self.session.lock().await;
        let (state, _, _) = self.account_choice(&session).await?;
        self.count_recovery_wait(state.as_ref()).await?;
        let (_, unsent, account) = self.account_choice(&session).await?;
        Ok(NewIdentityPlan { unsent, account })
    }

    async fn choose_for_new_identity(&self, choice: NewIdentityChoice, account: String) -> Result<(), SyncError> {
        self.run_new_identity_choice(choice, &account).await.map(|_| ())
    }

    async fn approvals(&self) -> Result<Vec<RecordApproval>, SyncError> {
        let session = self.session.lock().await;
        let Some(state) = &session.state else {
            return Ok(Vec::new());
        };
        let adapters = Adapters::new(self.adapters.clone());
        self.queue(state, &adapters).waiting().await
    }

    // The records held by id in this account's zone, as the service lists its own (0054, Rules for both providers).
    async fn held_records(&self) -> Result<Vec<HeldRecord>, SyncError> {
        let session = self.session.lock().await;
        let Some(state) = &session.state else {
            return Ok(Vec::new());
        };
        let mut txn = state.begin().await?;
        let rows = txn.scan(&RowRange::Scope(Table::Held, SCOPE)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) => Some(HeldRecord {
                    key: row.key,
                    reason: HeldRecordReason::Held(row.reason),
                }),
                _ => None,
            })
            .collect())
    }

    async fn decide_approval(
        &self,
        key: RecordKey,
        field: String,
        seen: [u8; 32],
        approve: bool,
    ) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        let state = session.state.as_ref().ok_or(SyncError::Unknown { what: "approval" })?;
        let adapters = Adapters::new(self.adapters.clone());
        self.deciding(&key);
        self.queue(state, &adapters).decide(&key, &field, seen, approve).await?;
        self.decided(&session).await;
        Ok(())
    }

    async fn decide_record_approval(&self, key: RecordKey, seen: [u8; 32], approve: bool) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        let state = session.state.as_ref().ok_or(SyncError::Unknown { what: "approval" })?;
        let adapters = Adapters::new(self.adapters.clone());
        self.deciding(&key);
        self.queue(state, &adapters).decide_record(&key, seen, approve).await?;
        self.decided(&session).await;
        Ok(())
    }
}
