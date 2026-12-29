// A scope's pull (0051, Pull; 0054, A pass): pages from the cursor, each written to the stores, then the bases, then
// the cursor with the key version in force at it, so a crash replays a page with no effect. A snapshot's key objects,
// envelopes and sealed personal records wait until it is caught up; it commits its cursor only then.

mod commit;
mod newer_suite;
mod opened;
mod settle;
mod snapshot;
mod team;
mod waiting;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_keys::encoding::Version;
use tablepro_records::Kind;
use tablepro_records::move_marker;
use tablepro_records::schema::readable;

use super::keys::{Family, HistoryOpens, Opens, family, key_mark};
use super::library_seal::{is_marker, is_sealed_body, is_team_data};
use super::refill::Cut;
use super::scopes::{kind_off, refresh};
use super::sealed::{Place, Sealing, is_sealed};
use super::{PassCtx, ServiceSync, Session};
use crate::adapters::categories::DeviceCategories;
use crate::api::adapter::RecordAdapter;
use crate::api::error::SyncError;
use crate::api::ids::{Cursor, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{ArrivalOrder, CaughtUp};
use crate::api::scopes::{Role, ScopeInfo};
use crate::api::state::{BaseRow, HeldReason, HeldRow, ScopeRow, SealedFloorRow};
use crate::api::transport::{Proof, PullRequest, PulledPage, PulledRecord, TransportError};
use crate::engine::{Judgement, base_of};
use crate::moves::Arrival;
use commit::PageWrites;
pub(super) use newer_suite::Look;
use newer_suite::ends_holds;
use waiting::held;

struct Pull {
    scope: ScopeName,
    snapshot: bool,
    // A new epoch: each base is judged against the cut that ended its history.
    cut: Option<Cut>,
    // Kinds whose store was restored, replaced or never seen: the pull wins.
    pull_wins: HashSet<Kind>,
    // Records a refill's store refused: the pull wins on whatever page brings them, as the refill would have.
    held_refills: HashSet<RecordKey>,
    cursor: Option<Cursor>,
    older_cursor: Option<Cursor>,
    in_force: Option<Version>,
    held_keys: Vec<PulledRecord>,
    held_envelopes: Vec<PulledRecord>,
    seen: HashSet<(String, String)>,
    // A locked or unapproved device holds no key to check an envelope with: it keeps each one until it can.
    can_open: bool,
    // Such a device reads only the personal scope's key objects, whatever the server serves it: it takes no record, no
    // refill and no held record again, counts no kind as read and settles no base, store or epoch, so the first pull
    // once it can open reads the records again (0056, A locked device; 0051, Before approval).
    keys_only: bool,
    // The bytes of key objects and envelopes a snapshot keeps until it is caught up.
    buffered: usize,
    // The kinds this build reads in the scope, which the row keeps once a snapshot read them all.
    reading: Vec<KindName>,
    // An envelope in order waited for the keys: a snapshot reads it again on the next pass.
    new_waits: bool,
    // History entries a snapshot still takes, newest first, before it follows the changes; None takes them all.
    window: Option<usize>,
    // A history snapshot still reads older pages, and has left them, so `older_cursor` is where paging back starts.
    older: bool,
    older_read: bool,
    // The categories as the pass began, so one pass never reads a kind it then skips.
    categories: DeviceCategories,
    // Whether the personal scope's secrets sync this pass. While they do not, each is the device's own and follows its
    // record to a pulled destination, as on 0.88 (0114, A pulled destination does not take a stored secret).
    passwords: bool,
    // Personal data arriving this pass, in the personal scope only.
    arrival: Option<Arc<Arrival>>,
    // The sealed copy of each history entry and personal record this pull opened, which a hold keeps instead of the
    // plaintext.
    sealed: HashMap<RecordKey, PulledRecord>,
    // How the personal scope's records open this pull; None leaves them unread (0114).
    sealing: Option<Arc<Sealing>>,
    // A snapshot's sealed personal records, opened once its key objects applied.
    held_sealed: Vec<PulledRecord>,
    // Each personal record taken this pull, merged against its floor's copy rather than its base (0114, Reading).
    sealed_settle: HashMap<RecordKey, Option<BaseRow>>,
    // The floor each copy taken moves to, written only with the base its settle writes.
    sealed_floors: HashMap<RecordKey, SealedFloorRow>,
    team: TeamPull,
    // Key objects this build now reads that an earlier one held (0051, Key suites): a snapshot judges them with what the
    // server serves, and lets go of the rows.
    read_now: Vec<HeldRow>,
    // Whether a key object held for an update that this snapshot leaves out is let go.
    ends_holds: bool,
}

// What a team scope's pull knows of its sealed library (0152, Reading).
#[derive(Debug, Clone, Copy, Default)]
struct TeamPull {
    role: Option<Role>,
    // This device keeps a Team Library. An app with none reads a team's marker and key objects alone.
    library: bool,
    // The device saw the team sealed, so it takes no unsealed item.
    pinned: bool,
    pinned_now: bool,
    // The server says the team is encrypted, so an unsealed item it serves is one this device had already or none.
    sealed: bool,
    // A snapshot keeps its items until it is caught up, since a marker anywhere in it holds back each unsealed one.
    waits_for_marker: bool,
    // The rows a store refused, offered again out of the server's order.
    again: bool,
}

impl TeamPull {
    fn pin(&mut self) {
        self.pinned_now |= !self.pinned;
        self.pinned = true;
    }
}

// A server that never lets a pull catch up, or a snapshot too large to keep, ends the pass instead of the device.
const MAX_PAGES: usize = 100_000;

const MAX_BUFFERED: usize = 256 << 20;

fn buffered_bytes(record: &PulledRecord) -> usize {
    record.fields_json.as_ref().map_or(0, String::len) + record.record_id.len() + 128
}

impl Pull {
    // A snapshot's key objects and envelopes wait until it is caught up.
    fn keep(&mut self, record: PulledRecord) -> Result<(), SyncError> {
        self.buffered += buffered_bytes(&record);
        if self.buffered > MAX_BUFFERED {
            return Err(SyncError::Malformed {
                what: "snapshot larger than a device keeps",
            });
        }
        if family(self.scope, &record.kind).is_some() {
            self.held_keys.push(record);
        } else if is_sealed(self.scope, &record.kind) || is_team_data(self.scope, &record.kind) {
            self.held_sealed.push(record);
        } else {
            self.held_envelopes.push(record);
        }
        Ok(())
    }

    fn judge(&self, kind: Kind, key: &RecordKey, base: Option<&BaseRow>, record: &PulledRecord) -> Judgement {
        if self.pull_wins.contains(&kind) || self.held_refills.contains(key) {
            return Judgement::PullWins;
        }
        match (&self.cut, base) {
            (Some(cut), Some(base)) if base.tag != record.tag && cut.lost(base) && !cut.written_after(base, record) => {
                Judgement::LocalWins
            }
            (_, Some(_)) if self.arrival.as_deref().is_some_and(Arrival::contests) => Judgement::Contest,
            _ => Judgement::Merge,
        }
    }
}

impl ServiceSync {
    // Read for each call, since an approval or a recovery in this pass changes which DSK proves (0051, DPoP).
    async fn scope_proof(&self, scope: ScopeName) -> Result<Proof, SyncError> {
        Ok(match scope {
            ScopeName::Team(_) => Proof::None,
            ScopeName::Personal | ScopeName::History => self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop),
        })
    }

    #[expect(clippy::too_many_lines, reason = "one scope's pull, from its row to its snapshot")]
    pub(super) async fn pull_scope(
        &self,
        ctx: &mut PassCtx,
        session: &mut Session,
        info: &ScopeInfo,
    ) -> Result<(), SyncError> {
        let scope = info.scope;
        if scope == ScopeName::Personal {
            self.start_over_if_due(ctx).await?;
        }
        self.read_rejoined(scope).await?;
        let adapters = self.adapters.in_scope(scope);
        let stored = self.scope_row(scope).await?;
        let mut row = stored.clone().unwrap_or_else(|| ScopeRow::new(scope));
        if row.epoch.is_some_and(|held| held != ctx.body.epoch) {
            row.refill = true;
        }
        ctx.new_epoch |= row.refill;
        let arrival = ctx.arrival.clone().filter(|_| scope == ScopeName::Personal);
        // A first upload from no provider refills the kinds only the personal scope holds, by the marks it wrote: the
        // server's copy wins, and what the server lacks goes up as a create. A move from iCloud merges against the copy
        // both providers last shared instead, whatever the service file saw of the stores. The kinds whose category is
        // on take the refill they owe. One that is off is read only by the pass that marked its store, for the copies the store
        // holds then, which it merges against once it is on; a later refill of others never takes them again. It keeps
        // its mark (0066, Per-kind refills; `deferred`).
        let categories = ctx.categories_in(scope);
        let moving = arrival.as_deref().is_some_and(Arrival::meets_its_own_bases);
        let pull_wins: HashSet<Kind> = adapters
            .iter()
            .filter(|adapter| {
                !moving
                    && ctx.owes(adapter.store(), adapter.kind())
                    && (categories.syncs(adapter.kind()) || ctx.marked(adapter.store()))
            })
            .map(|adapter| adapter.kind())
            .collect();
        let can_open = ctx.keys_ready;
        let rebuilding = self.keys.rebuilding();
        let sealing = ctx.sealing.clone().filter(|_| scope == ScopeName::Personal);
        // Envelopes and sealed records kept while the device could not check them are read again in a snapshot once it
        // can, which serves each one's current copy after the key objects (0051, Pull). Once a snapshot judged them,
        // only a change of the keys reads them again, so one under a key this account was never given refills nothing.
        // While their kind is off nothing reads them, and turning it on reads them again. A team's version in force that
        // a pull could not place is read again the same way, or every envelope the team serves after it in order is held
        // as unreadable (0119).
        let waiting = can_open
            && self.holds_scope_key(scope).await?
            && (!self
                .waiting_envelopes(scope, &categories, sealing.is_some())
                .await?
                .is_empty()
                || self.in_force_short(scope, row.key_version).await?)
            && session.waited.get(&scope) != Some(&key_mark(&self.state, scope, can_open, rebuilding).await?);
        // A build that reads a kind the last pull did not fetches again what it held for it (0054, Rules).
        // A kind this device turned off is not read, so turning it on reads it again the same way.
        let keys_only = scope == ScopeName::Personal && !can_open;
        let mut reading: Vec<KindName> = adapters
            .iter()
            .map(|adapter| adapter.kind())
            .filter(|kind| categories.syncs(*kind) && !keys_only)
            .map(KindName::of)
            .collect();
        reading.sort();
        let reads_more = reading.iter().any(|kind| !row.read_kinds.contains(kind));
        let read_now = self.key_objects_read_now(scope).await?;
        let looked = session.looked.get(&scope).copied();
        let look = Look {
            at: self.clock.now_ms(),
            epoch: ctx.body.epoch,
        };
        let snapshot = row.cursor.is_none()
            || row.refill
            || !pull_wins.is_empty()
            || waiting
            || reads_more
            || !read_now.is_empty()
            || self.held_keys_due(scope, looked, look, ctx.person).await?;
        let team = self.team_pull(ctx, info, &adapters).await?;
        let mut pull = Pull {
            scope,
            snapshot,
            cut: row.refill.then(|| Cut::new(&row.lineage, &info.epochs)),
            pull_wins,
            held_refills: self.held_refills(scope).await?,
            cursor: if snapshot { None } else { row.cursor.clone() },
            older_cursor: None,
            in_force: if snapshot { None } else { row.key_version },
            held_keys: Vec::new(),
            held_envelopes: Vec::new(),
            seen: HashSet::new(),
            can_open,
            keys_only,
            buffered: 0,
            reading,
            new_waits: false,
            window: (scope == ScopeName::History && snapshot)
                .then(|| self.history_window().map(|entries| entries as usize))
                .flatten(),
            older: scope == ScopeName::History && snapshot,
            older_read: false,
            categories,
            passwords: false,
            arrival,
            sealed: HashMap::new(),
            sealing,
            held_sealed: Vec::new(),
            sealed_settle: HashMap::new(),
            sealed_floors: HashMap::new(),
            team,
            read_now,
            ends_holds: ends_holds(row.refill, looked, look, ctx.person),
        };
        refresh(&mut row, info);
        pull.passwords = scope == ScopeName::Personal
            && pull.categories.syncs(Kind::SecretEnvelope)
            && !kind_off(row.policies, scope, Kind::SecretEnvelope);
        if row.epoch.is_none() {
            row.epoch = Some(ctx.body.epoch);
            row.lineage.clone_from(&info.epochs);
        }
        // A refill is kept before the first page, so a crash goes on refilling.
        if stored.as_ref() != Some(&row) {
            self.commit_page(PageWrites::default(), Some(&row)).await?;
        }
        if !pull.snapshot && !pull.keys_only {
            self.retry_held(ctx, &mut pull, &adapters).await?;
        }
        let caught_up = self.pull_pages(ctx, &mut pull, &adapters, &mut row).await?;
        if pull.snapshot {
            self.finish_snapshot(ctx, &mut pull, &adapters, &mut row, info).await?;
            if self
                .waiting_envelopes(scope, &pull.categories, pull.sealing.is_some())
                .await?
                .is_empty()
                && !self.in_force_short(scope, row.key_version).await?
            {
                session.waited.remove(&scope);
            } else {
                session
                    .waited
                    .insert(scope, key_mark(&self.state, scope, can_open, rebuilding).await?);
            }
        } else if pull.new_waits {
            session.waited.remove(&scope);
        }
        // The scope's first pull held nothing to look for unless it was a snapshot. One that ended nothing leaves the
        // time of the look before it, or a refill that stays open would never end one.
        if looked.is_none_or(|before| before.epoch != look.epoch) || (pull.snapshot && pull.ends_holds) {
            session.looked.insert(scope, look);
        }
        if pull.team.pinned_now {
            ctx.newly_pinned.insert(scope);
        }
        ctx.awaiting_copies.retain(|key| {
            key.scope != scope
                || !pull
                    .seen
                    .contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
        });
        self.read_roster(info, caught_up).await;
        if !pull.keys_only {
            ctx.read_to_end.insert(scope);
        }
        Ok(())
    }

    async fn pull_pages(
        &self,
        ctx: &mut PassCtx,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        row: &mut ScopeRow,
    ) -> Result<Option<CaughtUp>, SyncError> {
        for _ in 0..MAX_PAGES {
            self.check_stop()?;
            // A history snapshot asks for no more than its window still takes, and never for more than a page holds:
            // a window of 10,000 entries is many pages, and the server refuses a larger `limit` (0051, Limits).
            let page = ctx.body.limits.page_records.max(1);
            let window = pull
                .window
                .filter(|_| pull.older)
                .map(|left| u32::try_from(left.max(1)).unwrap_or(u32::MAX).min(page));
            let link = self.transfers.page_limit().map(|link| link.min(page));
            let limit = match (window, link) {
                (Some(window), Some(link)) => Some(window.min(link)),
                (window, link) => window.or(link),
            };
            let request = PullRequest {
                scope: pull.scope,
                cursor: pull.cursor.clone(),
                limit,
                proof: self.scope_proof(pull.scope).await?,
            };
            let page = match self.transport.pull(request).await {
                // The next pull takes a snapshot; the caller reads the scopes body first (0051, `cursor_expired`).
                Err(TransportError::CursorExpired) => {
                    row.cursor = None;
                    self.commit_page(PageWrites::default(), Some(row)).await?;
                    return Err(TransportError::CursorExpired.into());
                }
                Err(error @ TransportError::Network { .. }) => {
                    self.transfers.pull_cut(&ctx.body.limits);
                    return Err(error.into());
                }
                other => other?,
            };
            let caught_up = page.caught_up || page.records.is_empty();
            // Only an empty page that says so lets the roster read before this pull be decided on (0051, `members`).
            let roster_ready = CaughtUp::from_page(pull.scope, &page);
            let next = next_cursor(pull, &page);
            if !caught_up && (next.is_none() || next == pull.cursor) {
                return Err(SyncError::Malformed {
                    what: "pull page that does not move its cursor",
                });
            }
            ctx.report.pulled += page.records.len();
            let mut writes = self.take_page(pull, adapters, page.records).await?;
            ctx.report.store_refused.extend(writes.refused.iter().cloned());
            pull.cursor = next;
            if caught_up && !pull.snapshot {
                writes.cut_short = self.removals_read_again(pull).await?;
            }
            if pull.snapshot {
                if !writes.is_empty() {
                    self.commit_page(writes, None).await?;
                }
            } else {
                let before = row.clone();
                row.cursor.clone_from(&pull.cursor);
                row.key_version = pull.in_force;
                row.caught_up = caught_up;
                row.read_kinds.retain(|kind| pull.reading.contains(kind));
                // An idle pass commits nothing, so it writes no anchor.
                if !writes.is_empty() || *row != before {
                    self.commit_page(writes, Some(row)).await?;
                }
            }
            if caught_up {
                return Ok(roster_ready);
            }
        }
        Err(SyncError::Malformed {
            what: "pull that never catches up",
        })
    }

    // A history entry settles in the clear once it opens; one that cannot open yet is held.
    async fn open_history_entry(
        &self,
        pull: &mut Pull,
        writes: &mut PageWrites,
        key: RecordKey,
        mut record: PulledRecord,
    ) -> Result<Option<PulledRecord>, SyncError> {
        if !pull.can_open {
            writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
            return Ok(None);
        }
        match self.history_opens(&record).await? {
            HistoryOpens::Plain(fields) => {
                pull.sealed.insert(key, record.clone());
                record.fields = Some(fields);
                record.fields_json = None;
                Ok(Some(record))
            }
            HistoryOpens::Refused => {
                writes.held.push(held(HeldReason::Unreadable, key, record));
                Ok(None)
            }
            HistoryOpens::Waits => {
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                Ok(None)
            }
        }
    }

    // In revision order on a delta page: runs of key objects go to their flow, each envelope is checked under the
    // version in force at its place, and every other record settles against its base.
    #[expect(
        clippy::too_many_lines,
        reason = "each kind of record a page holds, in the server's order"
    )]
    async fn take_page(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        records: Vec<PulledRecord>,
    ) -> Result<PageWrites, SyncError> {
        let mut writes = PageWrites::default();
        let mut run: Option<(Family, Vec<PulledRecord>)> = None;
        let mut to_settle = Vec::new();
        // Sealed personal records in order since the last run of key objects, each judged at its place.
        let mut sealed: Vec<(PulledRecord, Place)> = Vec::new();
        for mut record in records {
            if pull.keys_only && family(pull.scope, &record.kind).is_none() {
                continue;
            }
            pull.seen
                .insert((record.kind.as_str().to_owned(), record.record_id.clone()));
            // A personal record is read only sealed, and only by a pull that can open it (0114). A kind turned off is read
            // only by a refill, as any kind is.
            if is_sealed(pull.scope, &record.kind) {
                let off = record.kind.known().filter(|kind| !pull.categories.syncs(*kind));
                if pull.sealing.is_none()
                    || off.is_some_and(|kind| pull.cut.is_none() && !pull.pull_wins.contains(&kind))
                    || (record.kind.known().is_none() && !pull.categories.keeps_unknown(&record.kind))
                {
                    continue;
                }
                self.flush_run(pull, run.take()).await?;
                if pull.snapshot {
                    pull.keep(record)?;
                } else {
                    sealed.push((record, Place::Delta(pull.in_force)));
                }
                continue;
            }
            let key = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
            // No store, base or patch ever holds a move marker; only an arriving move reads it (0051, Move markers).
            let marker = record.fields.as_mut().and_then(move_marker::strip);
            if let (Some(marker), Some(arrival)) = (marker, &pull.arrival) {
                arrival.marked(&key, marker);
            }
            // A kind this device turned off takes nothing of its store, so the snapshot that follows turning it on
            // settles what came meanwhile, deletions included (0054, Rules for both providers). An envelope goes with its
            // record's kind, which reads it again the same way (0114). Only a refill reads it now, for what the refill
            // decides that the store need not take yet.
            if let Some(kind) = record
                .kind
                .known()
                .filter(|kind| !pull.categories.syncs_record(*kind, &record.record_id))
            {
                if pull.cut.is_some() || pull.pull_wins.contains(&kind) {
                    to_settle.push(record);
                }
                continue;
            }
            if record.kind.known().is_none() && !pull.categories.keeps_unknown(&record.kind) {
                continue;
            }
            // A live record always carries its fields; one without them is no deletion this device would sign.
            if record.deleted.is_none() && record.fields.is_none() {
                writes.held.push(held(HeldReason::Unreadable, key, record));
                continue;
            }
            if is_team_data(pull.scope, &record.kind) {
                let marker = is_marker(pull.scope, &record.kind);
                let sealed_body = record.fields.as_ref().is_some_and(is_sealed_body);
                let judged = marker
                    || sealed_body
                    || (record.deleted.is_none() && pull.team.sealed)
                    || (record.deleted.is_some() && (!pull.snapshot || pull.team.waits_for_marker));
                if pull.snapshot && (judged || pull.team.waits_for_marker) {
                    pull.keep(record)?;
                    continue;
                }
                if judged {
                    self.flush_run(pull, run.take()).await?;
                    let place = if pull.team.again {
                        Place::Snapshot
                    } else {
                        Place::Delta(pull.in_force)
                    };
                    sealed.push((record, place));
                    // What follows the marker is judged by it.
                    if marker {
                        self.take_sealed(pull, adapters, std::mem::take(&mut sealed), &mut writes, &mut to_settle)
                            .await?;
                    }
                    continue;
                }
                if pull.team.pinned {
                    if pull.team.library {
                        writes.held.push(held(HeldReason::Unreadable, key, record));
                    }
                    continue;
                }
            }
            // A copy without what a store needs to hold it is one this build cannot read: held by id, never applied,
            // so no pass reads its absence from the store as a deletion (0054, Rules for both providers).
            if let (Some(kind), Some(fields), None) = (record.kind.known(), record.fields.as_ref(), record.deleted)
                && !readable(kind, &record.record_id, fields)
            {
                writes.held.push(held(HeldReason::Unreadable, key, record));
                continue;
            }
            if let Some(next) = family(pull.scope, &record.kind) {
                // The records before a run of key objects are judged under the keys held at their place.
                if !sealed.is_empty() {
                    self.take_sealed(pull, adapters, std::mem::take(&mut sealed), &mut writes, &mut to_settle)
                        .await?;
                }
                // What the server holds now, which a push-back after a restore judges by (0051, After a restore).
                // With its fields, so a different record at the id never reads as this device's copy.
                writes.bases.push(base_of(&key, false, &record));
                let Some(record) = self.hold_newer_suite(&mut writes, key, record).await? else {
                    continue;
                };
                if pull.snapshot {
                    pull.keep(record)?;
                } else {
                    match run.as_mut() {
                        Some((held, records)) if *held == next => records.push(record),
                        _ => {
                            self.flush_run(pull, run.take()).await?;
                            run = Some((next, vec![record]));
                        }
                    }
                }
                continue;
            }
            self.flush_run(pull, run.take()).await?;
            if record.kind.known() == Some(Kind::SecretEnvelope) {
                if pull.snapshot {
                    pull.keep(record)?;
                    continue;
                }
                if !pull.can_open {
                    writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                    continue;
                }
                // In revision order an envelope is only ever checked under a version, never under a snapshot's rule.
                let opens = match pull.in_force {
                    Some(in_force) => self.envelope_opens(pull.scope, &record, Some(in_force)).await?,
                    None if record.deleted.is_some() => Opens::Taken,
                    None => Opens::Refused,
                };
                match opens {
                    Opens::Taken => {}
                    Opens::Refused => {
                        writes.held.push(held(HeldReason::Unreadable, key, record));
                        continue;
                    }
                    Opens::Waits => {
                        pull.new_waits = true;
                        writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                        continue;
                    }
                }
            }
            if pull.scope == ScopeName::History
                && record.kind.known() == Some(Kind::HistoryEntry)
                && record.deleted.is_none()
            {
                if let Some(opened) = self.open_history_entry(pull, &mut writes, key, record).await? {
                    to_settle.push(opened);
                }
                continue;
            }
            to_settle.push(record);
        }
        // The sealed records left came after the last run of key objects, which already applied.
        self.take_sealed(pull, adapters, sealed, &mut writes, &mut to_settle)
            .await?;
        self.flush_run(pull, run.take()).await?;
        self.settle_all(pull, adapters, to_settle, &mut writes).await?;
        Ok(writes)
    }

    async fn flush_run(&self, pull: &mut Pull, run: Option<(Family, Vec<PulledRecord>)>) -> Result<(), SyncError> {
        let Some((family, records)) = run else {
            return Ok(());
        };
        self.check_stop()?;
        // Each run starts from the position the page reached so far, which the state file holds only once the page
        // commits, so a second run of versions goes on from the first's; the position only moves forward (0056,
        // Rollback, In order).
        let applied = self
            .arrive(pull.scope, family, records, ArrivalOrder::InOrder, pull.in_force)
            .await?;
        pull.in_force = pull.in_force.max(applied.in_force);
        Ok(())
    }

    // The history view asks for entries older than the window: one older page, settled as a snapshot's, and the
    // cursor it leaves for the next. True while older entries remain (0051, Pull; F18).
    pub(super) async fn load_older(&self) -> Result<bool, SyncError> {
        let scope = ScopeName::History;
        let Some(mut row) = self.scope_row(scope).await? else {
            return Ok(false);
        };
        let Some(cursor) = row.older_cursor.clone() else {
            return Ok(false);
        };
        self.check_stop()?;
        let request = PullRequest {
            scope,
            cursor: Some(cursor),
            limit: None,
            proof: self.scope_proof(scope).await?,
        };
        let page = match self.transport.pull(request).await {
            // Another epoch: the next pass refills the history, and paging back starts again from it.
            Err(TransportError::CursorExpired) => {
                row.older_cursor = None;
                self.commit_page(PageWrites::default(), Some(&row)).await?;
                return Ok(false);
            }
            other => other?,
        };
        let adapters = self.adapters.in_scope(scope);
        let mut pull = Pull {
            scope,
            snapshot: true,
            cut: None,
            pull_wins: HashSet::new(),
            held_refills: self.held_refills(scope).await?,
            cursor: None,
            older_cursor: None,
            in_force: None,
            held_keys: Vec::new(),
            held_envelopes: Vec::new(),
            seen: HashSet::new(),
            can_open: self.history_opens_now().await,
            keys_only: false,
            buffered: 0,
            reading: Vec::new(),
            new_waits: false,
            window: None,
            older: false,
            older_read: false,
            categories: self.categories(),
            passwords: false,
            arrival: None,
            sealed: HashMap::new(),
            sealing: None,
            held_sealed: Vec::new(),
            sealed_settle: HashMap::new(),
            sealed_floors: HashMap::new(),
            team: TeamPull::default(),
            read_now: Vec::new(),
            ends_holds: true,
        };
        row.older_cursor = page.cursor.clone().filter(|_| !page.records.is_empty());
        let writes = self.take_page(&mut pull, &adapters, page.records).await?;
        self.commit_page(writes, Some(&row)).await?;
        Ok(row.older_cursor.is_some())
    }
}

// The history scope's snapshot pages newest first: the pull follows each page's `cursor` to older entries until its
// window holds what the device keeps, then follows `changes_cursor`, and keeps the last `cursor` to page back on
// demand (0051, Pull; F18).
fn next_cursor(pull: &mut Pull, page: &PulledPage) -> Option<Cursor> {
    if pull.older && page.changes_cursor.is_some() {
        if let Some(left) = pull.window.as_mut() {
            *left = left.saturating_sub(page.records.len());
        }
        let older = page.cursor.clone().filter(|_| !page.records.is_empty());
        if older.is_some() && pull.window != Some(0) {
            return older;
        }
        pull.older = false;
        pull.older_read = true;
        pull.older_cursor = older;
        return page.changes_cursor.clone();
    }
    // A page with no records moved nothing: the cursor held resumes at the same place, and keeping it spares a commit.
    if page.records.is_empty() && pull.cursor.is_some() {
        return pull.cursor.clone();
    }
    page.cursor.clone().or_else(|| pull.cursor.clone())
}
