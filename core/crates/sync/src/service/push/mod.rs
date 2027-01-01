// A scope's push (0051, Push; Idempotency; 0054, The offline queue is on disk): the diff, split to the server's limits,
// each batch's key kept in the outbox before it is sent so a retry after a lost answer is the same request, and each
// answer written to the bases in one commit with the outbox cleared.

mod seal;
mod team;

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_keys::encoding::HistoryId;
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, parse_envelope_id, parse_uuid};
use uuid::Uuid;

use super::library_seal::{self, TeamPush, is_marker, is_team_data};
use super::scopes::kind_off;
use super::sealed::{Sealing, SentPlain};
use super::team_library::{colliding_ids, library_kind, writes};
use super::{PassCtx, ServiceSync, begin};
use crate::adapters::categories::DeviceCategories;
use crate::adapters::{approval, envelopes, local_view};
use crate::api::adapter::LocalRecords;
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, EpochId, IdempotencyKey, KindName, RecordKey, ScopeName};
use crate::api::key_flows::RecordBody;
use crate::api::scopes::ScopeInfo;
use crate::api::state::{
    BaseRow, DeletedHistoryRow, OutboxRow, RefusedRow, Row, RowKey, RowRange, ScopeRow, Standing, StandingRow, Table,
};
use crate::api::team_library::TeamLibraryError;
use crate::api::transport::{
    Change, ChangeOp, ChangeOutcome, DeletedReason, Proof, PushBatch, RejectedCode, TransportError,
};
use crate::engine::{
    Diffed, JournalIds, KeptOff, Pending, PendingOp, change_bytes, diff, forget_kept_off, hold_kept_off,
    hold_left_behind, kept_off_connections, last_fields, split,
};

pub(super) use seal::{next_rv, sent_floor};
pub(super) use team::{asks_again, waits_since};

enum Sent {
    // `again` when a change was refused for what the team or its keys were as the push was built.
    Answered { conflicts: bool, again: bool },
    EpochChanged,
}

// One push answer's writes, committed with the outbox cleared.
struct Answer {
    puts: Vec<BaseRow>,
    drops: Vec<RecordKey>,
    deleted_history: Vec<String>,
    gone: Vec<RecordKey>,
    // Each write taken, with the base it was diffed against.
    written: Vec<(RecordKey, Value, Option<Value>)>,
    refusals: Refusals,
    // Each sealed write applied, whose floor moves to it in the same commit.
    sealed: Vec<(RecordKey, SentPlain)>,
}

// The `refused` rows a diff or an answer writes and removes.
#[derive(Default)]
struct Refusals {
    puts: Vec<RefusedRow>,
    drops: Vec<RecordKey>,
}

impl Refusals {
    fn forgetting(drops: Vec<RecordKey>) -> Self {
        Self {
            puts: Vec::new(),
            drops,
        }
    }

    fn is_empty(&self) -> bool {
        self.puts.is_empty() && self.drops.is_empty()
    }

    fn keep(&mut self, held: &HashMap<RecordKey, RefusedRow>, key: RecordKey, digest: [u8; 32], code: &str) {
        let row = RefusedRow {
            key,
            digest,
            code: code.to_owned(),
        };
        if held.get(&row.key) != Some(&row) {
            self.puts.push(row);
        }
    }

    // A refusal of a record of `kind` the diff read and no longer stands by: the change it refused went, or what the
    // pass would send of it is new. A journal pass read only what it was told of.
    fn drop_unless(
        &mut self,
        held: &HashMap<RecordKey, RefusedRow>,
        scope: ScopeName,
        kind: Kind,
        named: Option<&HashSet<String>>,
        standing: &HashSet<RecordKey>,
    ) {
        let name = KindName::of(kind);
        self.drops.extend(
            held.keys()
                .filter(|key| key.scope == scope && key.kind == name)
                .filter(|key| named.is_none_or(|ids| ids.contains(&key.record_id)))
                .filter(|key| !standing.contains(*key))
                .cloned(),
        );
    }
}

// What a scope needs after its push: nothing, a pull for the stored copies of its conflicts, a new scopes body and a
// pull since a team's encryption or keys moved on, or a new scopes body and a refill, since the server is in another
// epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AfterPush {
    Done,
    Pull,
    Scopes,
    NewEpoch,
}

// A `policy` refusal stands only while the switch that refused it is off: once the scopes body says it is on again,
// the change goes up again, as a device pushes its copies back when an admin turns a switch on (0051, Policies). A
// `rotation_due` refusal stands only while the team is due a rotation, so a team envelope held meanwhile goes up once
// the next team version applies (0056, Teams). One that only says a team's item waits never stands. The refusals that lapsed come back apart, for the pass to forget.
fn standing_refusals(
    refused: HashMap<RecordKey, RefusedRow>,
    row: &ScopeRow,
) -> (HashMap<RecordKey, RefusedRow>, Vec<RecordKey>) {
    let (standing, lapsed): (HashMap<RecordKey, RefusedRow>, HashMap<RecordKey, RefusedRow>) =
        refused.into_iter().partition(|(key, refusal)| {
            if waits_since(refusal) {
                false
            } else if refusal.code == RejectedCode::Policy.as_str() {
                key.kind
                    .known()
                    .is_none_or(|kind| kind_off(row.policies, row.scope, kind))
            } else if refusal.code == RejectedCode::RotationDue.as_str() {
                row.rotation_due
            } else {
                true
            }
        });
    (standing, lapsed.into_keys().collect())
}

// The ids a journal pass reads of `kind`; None when it named nothing of it. An envelope counts as named with its record.
fn named_of(named: &JournalIds, kind: Kind) -> Option<HashSet<String>> {
    if kind == Kind::SecretEnvelope {
        return Some(envelopes::named(named)).filter(|ids| !ids.is_empty());
    }
    named.get(&kind).cloned()
}

fn framed(hasher: &mut Sha256, part: &[u8]) {
    hasher.update(u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
    hasher.update(part);
}

fn hash_change(hasher: &mut Sha256, change: &Change) {
    framed(hasher, change.kind.as_str().as_bytes());
    framed(hasher, change.record_id.as_bytes());
    // Tagged, so a create and a change on an empty tag never hash alike.
    match &change.base {
        Some(ChangeTag::Service(tag)) => framed(hasher, &[&[1][..], tag.as_bytes()].concat()),
        Some(ChangeTag::CloudKit(bytes)) => framed(hasher, &[&[2][..], bytes].concat()),
        None => framed(hasher, &[0]),
    }
    match &change.op {
        ChangeOp::Write { patch, .. } => {
            framed(hasher, b"patch");
            framed(hasher, patch.to_string().as_bytes());
        }
        ChangeOp::Convert { fields } => {
            framed(hasher, b"convert");
            framed(hasher, fields.to_string().as_bytes());
        }
        ChangeOp::Delete => framed(hasher, b"delete"),
    }
    if change.keep_replaced {
        framed(hasher, b"keep_replaced");
    }
}

// The request a batch sends: the epoch and each change. A rebuilt batch reuses its key only when this matches.
fn request_digest(epoch: EpochId, changes: &[Change]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    framed(&mut hasher, epoch.0.as_bytes());
    for change in changes {
        hash_change(&mut hasher, change);
    }
    hasher.finalize().into()
}

// What a store's copy sends: with the members the store cannot hold from the base, and at the base's value each
// member the device keeps to itself or that waits for the person while the store keeps the value its row held back
// (0054, Dirty state is a diff; 0085).
pub(super) fn going_up(
    kind: Kind,
    scope: ScopeName,
    mut local: LocalRecords,
    bases: &[BaseRow],
    held: &approval::Held,
) -> LocalRecords {
    let by_id: HashMap<&str, &BaseRow> = bases.iter().map(|base| (base.key.record_id.as_str(), base)).collect();
    let name = KindName::of(kind);
    for record in &mut local.records {
        let base = by_id
            .get(record.record_id.as_str())
            .filter(|base| base.deleted.is_none())
            .and_then(|base| base.fields.as_ref());
        let members = held.members(&name, &record.record_id, Some(&record.fields));
        record.fields = local_view(kind, scope, &record.fields, base, &members);
    }
    local
}

// Each write the server took, with the base it was diffed against.
fn taken_writes(batch: &[Pending], applied: &[bool]) -> Vec<(RecordKey, Value, Option<Value>)> {
    batch
        .iter()
        .zip(applied)
        .filter(|(_, applied)| **applied)
        .filter_map(|(pending, _)| match &pending.op {
            PendingOp::Write { fields, .. } => {
                let base = pending
                    .base
                    .as_ref()
                    .filter(|base| base.deleted.is_none())
                    .and_then(|base| base.fields.clone());
                Some((pending.key.clone(), fields.clone(), base))
            }
            PendingOp::Delete => None,
        })
        .collect()
}

// The move marker is left out, so a refused create stands for the same create sent later without it, and goes again
// only once the record itself changed.
pub(super) fn fingerprint(change: &Change) -> [u8; 32] {
    let mut hasher = Sha256::new();
    match &change.op {
        ChangeOp::Write { fields, patch } if patch.get(tablepro_records::move_marker::MEMBER).is_some() => {
            let mut patch = patch.clone();
            crate::adapters::fields::set(&mut patch, &format!("/{}", tablepro_records::move_marker::MEMBER), None);
            hash_change(
                &mut hasher,
                &Change {
                    op: ChangeOp::Write {
                        fields: fields.clone(),
                        patch,
                    },
                    ..change.clone()
                },
            );
        }
        _ => hash_change(&mut hasher, change),
    }
    hasher.finalize().into()
}

// A team library record whose id another of its kind holds in other case goes nowhere, whichever spelling changed:
// the pull holds the one it brought with its base, and the publish plan leaves both out (0052, Team scope; K8t).
fn hold_colliding(diffed: &mut Diffed, kind: Kind, local: &LocalRecords, bases: &[BaseRow]) {
    let Some(library) = library_kind(kind) else {
        return;
    };
    let collided = colliding_ids(
        local
            .records
            .iter()
            .map(|record| (library, record.record_id.as_str()))
            .chain(
                bases
                    .iter()
                    .filter(|base| base.deleted.is_none())
                    .map(|base| (library, base.key.record_id.as_str())),
            ),
    );
    if !collided.is_empty() {
        diffed
            .pending
            .retain(|pending| !collided.contains(&(library, pending.key.record_id.to_lowercase())));
    }
}

// A record whose category is off stays on the device: the diff reads neither its copy nor its base, so it is neither sent
// nor deleted, and a refusal of it stands. That is an envelope whose record's kind the person turned off, while its
// own kind is on (0114, An envelope follows its record's category). Returns the ids set aside.
fn set_aside_off(
    categories: &DeviceCategories,
    kind: Kind,
    records: &mut LocalRecords,
    bases: &mut Vec<BaseRow>,
) -> HashSet<String> {
    let aside: HashSet<String> = records
        .records
        .iter()
        .map(|record| &record.record_id)
        .chain(&records.unreadable)
        .chain(&records.tombstones)
        .chain(bases.iter().map(|base| &base.key.record_id))
        .filter(|id| !categories.syncs_record(kind, id))
        .cloned()
        .collect();
    if !aside.is_empty() {
        records.records.retain(|record| !aside.contains(&record.record_id));
        records.unreadable.retain(|id| !aside.contains(id));
        records.tombstones.retain(|id| !aside.contains(id));
        bases.retain(|base| !aside.contains(&base.key.record_id));
    }
    aside
}

fn pending_bytes(pending: &Pending) -> usize {
    change_bytes(&pending.change())
}

fn batch_bytes(batch: &[Pending]) -> u64 {
    batch
        .iter()
        .map(|pending| u64::try_from(pending_bytes(pending)).unwrap_or(u64::MAX))
        .fold(0, u64::saturating_add)
}

fn refused_as_too_large(error: &SyncError) -> bool {
    matches!(error, SyncError::Transport(TransportError::Server { status: 413, .. }))
}

// A team scope's deletions go after its writes, the parts before the whole: a query moved out of a folder lands
// before the folder goes, so the server never deletes it with the folder, a folder before the connection its queries
// named (0052, Team scope).
fn deletes_last(pending: &mut [Pending]) {
    let rank = |pending: &Pending| match (&pending.op, pending.key.kind.known()) {
        (PendingOp::Write { .. }, _) => 0,
        (PendingOp::Delete, Some(Kind::LibraryQuery)) => 1,
        (PendingOp::Delete, Some(Kind::LibraryFolder)) => 2,
        (PendingOp::Delete, Some(Kind::SecretEnvelope)) => 3,
        (PendingOp::Delete, _) => 4,
    };
    pending.sort_by_key(rank);
}

// A team connection's envelopes go after the connection's own write is taken: the server answers each change on its
// own, so one sent beside a write the team turns down as a conflict would leave this device's secret over the team's
// before the person chose (0080). Returns whether any waits.
fn envelopes_after_connections(pending: &mut Vec<Pending>) -> bool {
    let written: Vec<String> = pending
        .iter()
        .filter(|pending| {
            matches!(pending.op, PendingOp::Write { .. }) && pending.key.kind.known() == Some(Kind::LibraryConnection)
        })
        .map(|pending| pending.key.record_id.clone())
        .collect();
    if written.is_empty() {
        return false;
    }
    let before = pending.len();
    pending.retain(|pending| {
        pending.key.kind.known() != Some(Kind::SecretEnvelope)
            || !parse_envelope_id(&pending.key.record_id).is_some_and(|(parent, connection, _)| {
                parent == Kind::LibraryConnection && written.iter().any(|id| library_ids_match(id, connection))
            })
    });
    pending.len() != before
}

impl ServiceSync {
    pub(super) async fn push_scope(&self, ctx: &mut PassCtx, info: &ScopeInfo) -> Result<AfterPush, SyncError> {
        let scope = info.scope;
        // Nothing of the person's own goes up before they chose for a new account or server (0054, Another account or
        // server).
        if !matches!(scope, ScopeName::Team(_)) {
            let wait = self.own_push_wait().await?;
            if wait.is_some() {
                ctx.report.push_wait = wait;
                return Ok(AfterPush::Done);
            }
        }
        let Some(row) = self.scope_row(scope).await? else {
            return Ok(AfterPush::Done);
        };
        let Some(epoch) = row.epoch else {
            return Ok(AfterPush::Done);
        };
        if row.refill || !row.caught_up {
            return Ok(AfterPush::Done);
        }
        ctx.report.team_problems.remove(&scope);
        let mode = self.team_push(ctx, info).await?;
        match mode {
            // The body this pass polled can be older than the marker it pulled.
            TeamPush::Undone(_) if ctx.newly_pinned.remove(&scope) && ctx.asked_again.insert(scope) => {
                return Ok(AfterPush::Scopes);
            }
            TeamPush::Undone(code) => return self.team_waits(ctx, scope, code, true).await,
            // What is left of a connection the team removed waits for nothing its items wait for.
            TeamPush::Waits(code) => {
                self.team_waits(ctx, scope, code, false).await?;
                if !writes(info.role) {
                    return Ok(AfterPush::Done);
                }
            }
            // The scopes read again still say the team is not encrypted, so the same items would be refused again.
            TeamPush::Plain if ctx.refused_plain.contains(&scope) => {
                let code = team::asks_again_problem(&RejectedCode::SealedRequired).to_owned();
                ctx.report.team_problems.insert(scope, code);
                return Ok(AfterPush::Done);
            }
            TeamPush::Plain | TeamPush::Sealed(_) => self.tell_unreadable(ctx, scope, mode).await?,
        }
        // Past grace or after a lapse only key-object writes are taken (0051, Gates).
        if !info.writable {
            ctx.report.pull_only = true;
            return Ok(AfterPush::Done);
        }
        // Personal and history data go up only from an approved device, and not once a key flow locked it in this pass.
        if !matches!(scope, ScopeName::Team(_)) && (info.approved != Some(true) || self.hooks.locked().is_some()) {
            return Ok(AfterPush::Done);
        }
        if self.team_envelopes_go_up(ctx, &row) {
            self.drop_removed_envelopes(scope).await?;
            self.reseal_unsent_envelopes(scope).await?;
        }
        let Some((pending, waiting)) = self.ordered(ctx, &row, info, mode).await? else {
            return self
                .team_waits(ctx, scope, TeamLibraryError::NotConfirmed.code(), false)
                .await;
        };
        ctx.report.queued += pending.len();
        *ctx.report.queued_in.entry(scope).or_default() += pending.len();
        // A push from before the team waited may still be open.
        if pending.is_empty() && !waiting && !matches!(mode, TeamPush::Waits(_)) {
            self.clear_outbox(scope).await?;
        }
        // The pull after this push shows whether the team took each connection, and holds a conflicted one's envelopes
        // with it; the next round sends the rest.
        let mut after = if waiting { AfterPush::Pull } else { AfterPush::Done };
        let mut batches: VecDeque<Vec<Pending>> =
            split(pending, &self.transfers.push_limits(&ctx.body.limits), pending_bytes).into();
        while let Some(batch) = batches.pop_front() {
            let sent = match self.send(ctx, scope, epoch, &batch).await {
                Ok(sent) => sent,
                // A proxy in front of the server takes less than the server's limit: the batch goes again in halves,
                // and a change too large alone is refused as the server refuses a record over its limit (0105).
                Err(error) if refused_as_too_large(&error) && batch.len() > 1 => {
                    self.transfers.push_refused(batch_bytes(&batch));
                    let halves = split(batch, &self.transfers.push_limits(&ctx.body.limits), pending_bytes);
                    for half in halves.into_iter().rev() {
                        batches.push_front(half);
                    }
                    continue;
                }
                Err(error) if refused_as_too_large(&error) => {
                    let refused = vec![ChangeOutcome::Rejected {
                        code: RejectedCode::TooLarge,
                    }];
                    self.answered(ctx, scope, epoch, &batch, refused).await?
                }
                Err(error) => {
                    if super::transfers::cut_off(&error) {
                        self.transfers.push_cut(batch_bytes(&batch));
                    }
                    return Err(error);
                }
            };
            match sent {
                Sent::Answered { again: true, .. } if ctx.asked_again.insert(scope) => {
                    if mode == TeamPush::Plain {
                        ctx.refused_plain.insert(scope);
                    }
                    after = AfterPush::Scopes;
                }
                Sent::Answered { conflicts: true, .. } if after == AfterPush::Done => after = AfterPush::Pull,
                Sent::Answered { .. } => {}
                Sent::EpochChanged => return Ok(AfterPush::NewEpoch),
            }
        }
        Ok(after)
    }

    // The scope's changes in the order they go up, sealed where they go sealed, and whether a team connection's envelopes
    // wait for it. None when the keys cannot seal a team's items.
    async fn ordered(
        &self,
        ctx: &mut PassCtx,
        row: &ScopeRow,
        info: &ScopeInfo,
        mode: TeamPush,
    ) -> Result<Option<(Vec<Pending>, bool)>, SyncError> {
        let ScopeName::Team(team) = row.scope else {
            return Ok(Some((self.pending(ctx, row, mode, Vec::new()).await?, false)));
        };
        let connections = self.team_connections(row.scope).await?;
        let mut removed = Vec::new();
        if writes(info.role) {
            removed = self.envelopes_of_removed(row.scope, &connections).await?;
        }
        let mut pending = self.pending(ctx, row, mode, removed).await?;
        if matches!(mode, TeamPush::Waits(_)) {
            pending.retain(|pending| pending.op == PendingOp::Delete && connections.lets(pending));
            return Ok(Some((pending, false)));
        }
        let mut marker = None;
        if let TeamPush::Sealed(kv) = mode {
            let (due, items) = self.team_pending(ctx, row, info, kv).await?;
            marker = due;
            pending.extend(items);
        }
        let waiting = envelopes_after_connections(&mut pending) | self.leaves_envelopes(row.scope, &pending).await?;
        pending.retain(|pending| connections.lets(pending));
        self.drop_strays(row.scope, &mut pending).await?;
        deletes_last(&mut pending);
        // Ordered as plaintext, since a sealed deletion is a write on the wire.
        if let TeamPush::Sealed(kv) = mode {
            pending.splice(0..0, marker);
            let Some(sealed) = self.seal_items(ctx, team, kv, pending).await? else {
                return Ok(None);
            };
            pending = sealed;
        }
        Ok(Some((pending, waiting)))
    }

    // What the held, contested and refused records leave of each kind's diff.
    #[expect(
        clippy::too_many_lines,
        reason = "each kind's diff with the rules that leave changes out, in one pass"
    )]
    async fn pending(
        &self,
        ctx: &mut PassCtx,
        row: &ScopeRow,
        mode: TeamPush,
        mut removed: Vec<Pending>,
    ) -> Result<Vec<Pending>, SyncError> {
        let scope = row.scope;
        let mut skip = self.skipped(scope).await?;
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let (refused, lapsed) = standing_refusals(self.refused_in(scope).await?, row);
        let categories = ctx.categories_in(scope);
        let none = HashSet::new();
        let mut out = Vec::new();
        let mut pruned = Vec::new();
        let mut refusals = Refusals::forgetting(lapsed);
        // The version personal records are written under now; none goes up from a device that cannot seal (0114).
        let writing = match &ctx.sealing {
            Some(_) if scope == ScopeName::Personal => self.keys.personal_envelope_version().await?,
            _ => None,
        };
        let held_stale = match &ctx.sealing {
            Some(_) if scope == ScopeName::Personal => {
                super::sealed::held_stale(begin(&self.state).await?.as_mut(), scope).await?
            }
            _ => HashSet::new(),
        };
        let kept_off = self.kept_off(scope).await?;
        let left = self.left_behind(scope).await?;
        let mut left_drops = Vec::new();
        // A team this device can't rotate yet is as due as one the server says is (0108).
        let unrotated = self.waits_for_rotation(scope).await?;
        // A next version that waits for the person to compare words ends this one just the same (0064).
        let words_wait = self.waits_for_words(scope).await?;
        let passwords_wait = unrotated || words_wait || self.hooks.holds_secrets(scope);
        for adapter in self.adapters.in_scope(scope) {
            let kind = adapter.kind();
            let sealed = super::sealed::is_sealed(scope, &KindName::of(kind));
            if kind_off(row.policies, scope, kind)
                || !categories.syncs(kind)
                || (kind == Kind::SecretEnvelope && (unrotated || !self.seals(ctx, row)))
                || (sealed && (ctx.sealing.is_none() || writing.is_none()))
                // `team_pending` reads an encrypted team's items, and one that waits sends none.
                || (matches!(mode, TeamPush::Sealed(_) | TeamPush::Waits(_)) && library_kind(kind).is_some())
            {
                continue;
            }
            if kind == Kind::SecretEnvelope {
                let out_of_place = self.envelopes_out_of_place(scope).await?;
                skip.entry(KindName::of(kind)).or_default().extend(out_of_place);
            }
            // A journal pass diffs only what the journal named, and a kind it named nothing of not at all (0060).
            let named = match &ctx.named {
                Some(named) => match named_of(named, kind) {
                    Some(ids) => Some(ids),
                    None => continue,
                },
                None => None,
            };
            // A journal pass reads only what it named, as the history is too large to read whole on every run; a team
            // library kind still reads every id, which a collision is judged against (0105).
            let (mut records, mut bases) = match named.as_ref().filter(|_| library_kind(kind).is_none()) {
                Some(ids) => (
                    adapter.records_named(scope, ids).await?,
                    self.bases_named(scope, kind, ids).await?,
                ),
                None => (adapter.records(scope).await?, self.bases_in(scope, kind).await?),
            };
            let aside = set_aside_off(&categories, kind, &mut records, &mut bases);
            let floors = match (&ctx.sealing, sealed) {
                (Some(_), true) => {
                    super::sealed::floors(begin(&self.state).await?.as_mut(), scope, &KindName::of(kind)).await?
                }
                _ => HashMap::new(),
            };
            let local = going_up(kind, scope, seal::carry_floors(kind, records, &floors), &bases, &held);
            let skipped = skip.get(&KindName::of(kind)).unwrap_or(&none);
            let mut diffed = diff(scope, kind, &local, &bases, skipped);
            if let (Some(sealing), Some(kv), true) = (&ctx.sealing, writing, sealed) {
                seal::drop_unvouched(&mut diffed.pending, &floors, kv);
                let reseals = seal::reseals(
                    sealing,
                    &diffed.pending,
                    &local,
                    &bases,
                    &floors,
                    &held_stale,
                    skipped,
                    kv,
                )?;
                diffed.pending.extend(reseals);
            }
            forget_kept_off(&mut diffed, kind, &kept_off);
            let kept_back = hold_kept_off(&mut diffed, kind, &kept_off);
            left_drops.extend(hold_left_behind(&mut diffed, &bases, &left));
            hold_colliding(&mut diffed, kind, &local, &bases);
            if kind == Kind::SecretEnvelope {
                diffed
                    .pending
                    .retain(|pending| !removed.iter().any(|removed| removed.key == pending.key));
                diffed.pending.append(&mut removed);
            }
            // The marker goes on before a refusal is looked up, so the change a refusal names is the one sent.
            if let Some(arrival) = ctx.arrival.as_deref().filter(|_| scope == ScopeName::Personal) {
                arrival.mark(&mut diffed.pending);
            }
            if let Some(ids) = &named {
                diffed.pending.retain(|pending| ids.contains(&pending.key.record_id));
                diffed.pruned.retain(|key| ids.contains(&key.record_id));
                diffed.refused.retain(|(key, _)| ids.contains(&key.record_id));
            }
            pruned.extend(diffed.pruned);
            // Each refusal this diff still stands by: a change it would send as it was refused, or one it refuses
            // itself, which no digest stands for. Any other refusal of what it read is gone with the change.
            // A change kept back while its connection stays on the device was not sent either.
            let mut standing: HashSet<RecordKey> = kept_back.into_iter().collect();
            for (key, code) in diffed.refused {
                ctx.report.refused.push((key.clone(), code.to_owned()));
                standing.insert(key.clone());
                refusals.keep(&refused, key, [0; 32], code);
            }
            let mut pending: Vec<Pending> = diffed
                .pending
                .into_iter()
                .filter(|pending| {
                    let print = match writing.filter(|_| sealed) {
                        Some(kv) => seal::sealed_print(pending, kv),
                        None => fingerprint(&pending.change()),
                    };
                    let held = refused.get(&pending.key).filter(|held| held.digest == print);
                    if held.is_some() {
                        standing.insert(pending.key.clone());
                    }
                    held.is_none()
                })
                .collect();
            // A record a conflict, a hold or its store's failure to read it keeps out of the diff keeps its refusal
            // for when it comes back: nothing different was seen of it.
            standing.extend(
                skip.get(&KindName::of(kind))
                    .into_iter()
                    .flatten()
                    .chain(&local.unreadable)
                    .chain(&aside)
                    .map(|id| RecordKey::new(scope, kind, id.clone())),
            );
            refusals.drop_unless(&refused, scope, kind, named.as_ref(), &standing);
            if passwords_wait && kind == Kind::LibraryConnection {
                self.hold_for_passwords(ctx, row, &mut pending).await?;
            }
            // A deletion has nothing sealed in it.
            if words_wait && kind == Kind::SecretEnvelope {
                pending.retain(|pending| pending.op == PendingOp::Delete);
            }
            if kind == Kind::HistoryEntry {
                out.extend(self.sealed(ctx, pending).await?);
            } else if let (Some(kv), true) = (writing, sealed) {
                out.extend(self.seal_records(ctx, pending, &floors, kv).await?);
            } else {
                out.extend(pending);
            }
            if !diffed.acknowledged.is_empty() {
                self.check_stop()?;
                adapter
                    .tombstones_pushed(
                        scope,
                        diffed.acknowledged.into_iter().map(|key| key.record_id).collect(),
                    )
                    .await?;
            }
        }
        self.forget_pruned(pruned, refusals, left_drops).await?;
        Ok(out)
    }

    // The settings records Start empty left on the device in `scope`, by record.
    async fn left_behind(&self, scope: ScopeName) -> Result<HashMap<RecordKey, [u8; 32]>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::LeftBehind, scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::LeftBehind(row) => Some((row.key, row.digest)),
                _ => None,
            })
            .collect())
    }

    // The bases a diff let go of, the refusals it no longer stands by or newly found, and the settings left behind that
    // were edited or met on the provider, in one commit.
    async fn forget_pruned(
        &self,
        pruned: Vec<RecordKey>,
        refusals: Refusals,
        left_drops: Vec<RecordKey>,
    ) -> Result<(), SyncError> {
        if pruned.is_empty() && refusals.is_empty() && left_drops.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        for key in pruned {
            txn.delete(&RowKey::Base(key)).await?;
        }
        for key in left_drops {
            txn.delete(&RowKey::LeftBehind(key)).await?;
        }
        for row in refusals.puts {
            txn.put(Row::Refused(row)).await?;
        }
        for key in refusals.drops {
            txn.delete(&RowKey::Refused(key)).await?;
        }
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    // What the diff would still send of a scope, refused and kept-back records aside: a move is done only once this
    // is nothing, so no record goes up later without the marker its move owes it.
    pub(super) async fn unsent(&self, scope: ScopeName) -> Result<usize, SyncError> {
        let Some(row) = self.scope_row(scope).await? else {
            return Ok(0);
        };
        let skip = self.skipped(scope).await?;
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let (refused, _) = standing_refusals(self.refused_in(scope).await?, &row);
        let kept_off = self.kept_off(scope).await?;
        let left = self.left_behind(scope).await?;
        let categories = self.categories();
        let none = HashSet::new();
        let mut unsent = 0;
        for adapter in self.adapters.in_scope(scope) {
            let kind = adapter.kind();
            if kind_off(row.policies, scope, kind) || !categories.syncs(kind) {
                continue;
            }
            let mut bases = self.bases_in(scope, kind).await?;
            let mut floors = HashMap::new();
            if super::sealed::is_sealed(scope, &KindName::of(kind)) {
                floors = super::sealed::floors(begin(&self.state).await?.as_mut(), scope, &KindName::of(kind)).await?;
            }
            let mut records = adapter.records(scope).await?;
            set_aside_off(&categories, kind, &mut records, &mut bases);
            let records = seal::carry_floors(kind, records, &floors);
            let local = going_up(kind, scope, records, &bases, &held);
            let mut diffed = diff(
                scope,
                kind,
                &local,
                &bases,
                skip.get(&KindName::of(kind)).unwrap_or(&none),
            );
            // A copy the floor already holds is no change of the person's: it goes up only as a write-back.
            seal::drop_floor_copies(&mut diffed.pending, &floors);
            forget_kept_off(&mut diffed, kind, &kept_off);
            hold_kept_off(&mut diffed, kind, &kept_off);
            hold_left_behind(&mut diffed, &bases, &left);
            // A record the server refused waits for the person whatever the marker made of its change.
            unsent += diffed
                .pending
                .iter()
                .filter(|pending| !refused.contains_key(&pending.key))
                .count();
        }
        Ok(unsent)
    }

    // The changes the server refused in `scope`, by record (0066, `refused`).
    pub(super) async fn refused_in(&self, scope: ScopeName) -> Result<HashMap<RecordKey, RefusedRow>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Refused, scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Refused(row) => Some((row.key.clone(), row)),
                _ => None,
            })
            .collect())
    }

    // History entries go up sealed under the newest history key, at push time (0056, Envelopes and history). A refusal
    // is remembered by the plaintext it sealed, so the same entry is not sealed and sent again each pass. Entries wait
    // for a pass whose keys can seal them; a deletion carries no fields and goes as it is.
    async fn sealed(&self, ctx: &mut PassCtx, pending: Vec<Pending>) -> Result<Vec<Pending>, SyncError> {
        let mut out = Vec::with_capacity(pending.len());
        let mut sealing = true;
        for mut pending in pending {
            let PendingOp::Write { fields, .. } = &pending.op else {
                out.push(pending);
                continue;
            };
            let Some(id) = parse_uuid(&pending.key.record_id).filter(|_| sealing) else {
                continue;
            };
            let print = fingerprint(&pending.change());
            self.check_stop()?;
            let sealed = match self.keys.seal_history_entry(HistoryId(id), fields.clone()).await {
                Ok(sealed) => sealed,
                Err(error @ (SyncError::Keys(_) | SyncError::NotAllowed { .. } | SyncError::Locked { .. })) => {
                    tracing::debug!(code = error.code(), "history entries wait for keys that seal them");
                    sealing = false;
                    continue;
                }
                Err(error) => return Err(error),
            };
            pending.op = PendingOp::Write {
                fields: sealed.clone(),
                patch: sealed,
            };
            ctx.sealed_prints.insert(pending.key.clone(), print);
            out.push(pending);
        }
        Ok(out)
    }

    // A team this device can't rotate can wait for days, and a connection sent ahead of its password would have every
    // teammate asked for one (0079).
    async fn hold_for_passwords(
        &self,
        ctx: &PassCtx,
        row: &ScopeRow,
        pending: &mut Vec<Pending>,
    ) -> Result<(), SyncError> {
        if pending.is_empty()
            || kind_off(row.policies, row.scope, Kind::SecretEnvelope)
            || !ctx.categories_in(row.scope).syncs(Kind::SecretEnvelope)
        {
            return Ok(());
        }
        let waiting = self.connections_with_waiting_passwords(row.scope).await?;
        pending.retain(|pending| {
            pending.op == PendingOp::Delete || !waiting.contains(&pending.key.record_id.to_lowercase())
        });
        Ok(())
    }

    // Whether the scope's envelopes go up now: never from a locked or unapproved device, nor under a key version that
    // stopped or ended, nor in a team due a rotation (0051, Teams; 0056).
    fn seals(&self, ctx: &PassCtx, row: &ScopeRow) -> bool {
        let scope = row.scope;
        let rotation_due = matches!(scope, ScopeName::Team(_)) && row.rotation_due;
        !ctx.locked
            && self.hooks.locked().is_none()
            && ctx.approved
            && ctx.keys_ready
            && !rotation_due
            && !self.hooks.holds_secrets(scope)
    }

    fn team_envelopes_go_up(&self, ctx: &PassCtx, row: &ScopeRow) -> bool {
        matches!(row.scope, ScopeName::Team(_))
            && self.seals(ctx, row)
            && !kind_off(row.policies, row.scope, Kind::SecretEnvelope)
    }

    // The personal scope's connections that keep their records on the device; a store that cannot be read keeps all.
    // The state file records each one a base names, so once the store no longer holds it, its deletion and its
    // records' stay here too (0054, Rules for both providers). One that syncs again loses its row.
    async fn kept_off(&self, scope: ScopeName) -> Result<KeptOff, SyncError> {
        if scope != ScopeName::Personal {
            return Ok(KeptOff::default());
        }
        let Some(adapter) = self
            .adapters
            .in_scope(scope)
            .into_iter()
            .find(|adapter| adapter.kind() == Kind::Connection)
        else {
            return Ok(KeptOff::none());
        };
        let connections = adapter.records(scope).await.ok();
        let name = KindName::of(Kind::Connection);
        let mut recorded: HashMap<String, Standing> = HashMap::new();
        for row in begin(&self.state)
            .await?
            .scan(&RowRange::ScopeKind(Table::Standing, scope, name.clone()))
            .await?
        {
            if let Row::Standing(row) = row {
                recorded.insert(row.key.record_id, row.standing);
            }
        }
        if let Some(local) = &connections {
            let bases = self.bases_in(scope, Kind::Connection).await?;
            let kept: HashSet<String> = kept_off_connections(local, &bases)
                .into_iter()
                .map(tablepro_records::record_id::uuid_id)
                .collect();
            let mut puts = Vec::new();
            let mut drops = Vec::new();
            // A connection kept on the device that syncs again, which the pull this pass ran before missed (0105).
            let mut rejoined = false;
            for record in &local.records {
                let held = recorded.get(&record.record_id);
                if kept.contains(&record.record_id) {
                    if held != Some(&record.standing) {
                        puts.push(StandingRow {
                            key: RecordKey::new(scope, name.clone(), record.record_id.clone()),
                            standing: record.standing,
                        });
                    }
                } else if held.is_some() {
                    rejoined |= held == Some(&Standing::LocalOnly) && record.standing == Standing::Syncs;
                    drops.push(RecordKey::new(scope, name.clone(), record.record_id.clone()));
                }
            }
            if !puts.is_empty() || !drops.is_empty() {
                self.check_stop()?;
                let mut txn = begin(&self.state).await?;
                for row in &puts {
                    txn.put(Row::Standing(row.clone())).await?;
                }
                for key in &drops {
                    txn.delete(&RowKey::Standing(key.clone())).await?;
                }
                if rejoined {
                    super::reread::read_personal_again(txn.as_mut()).await?;
                }
                self.check_stop()?;
                txn.commit().await?;
            }
            for row in puts {
                recorded.insert(row.key.record_id, row.standing);
            }
            for key in drops {
                recorded.remove(&key.record_id);
            }
        }
        let kept = recorded
            .into_iter()
            .filter(|(_, standing)| *standing != Standing::Syncs)
            .filter_map(|(id, _)| Uuid::parse_str(&id).ok());
        Ok(KeptOff::of(connections.as_ref()).recorded(kept))
    }

    pub(super) async fn skipped(&self, scope: ScopeName) -> Result<HashMap<KindName, HashSet<String>>, SyncError> {
        let mut skip: HashMap<KindName, HashSet<String>> = HashMap::new();
        let mut contested = Vec::new();
        let mut owners: Vec<(Kind, String)> = Vec::new();
        {
            let mut txn = begin(&self.state).await?;
            for table in [Table::Held, Table::Conflicts] {
                for row in txn.scan(&RowRange::Scope(table, scope)).await? {
                    let key = match row {
                        Row::Held(row) if !library_seal::holds_back(txn.as_mut(), &row).await? => continue,
                        Row::Held(row) => row.key,
                        Row::Conflict(row) => row.key,
                        _ => continue,
                    };
                    if table == Table::Conflicts && key.kind == KindName::of(Kind::LibraryConnection) {
                        contested.push(key.record_id.clone());
                    } else if let (Table::Conflicts, ScopeName::Personal, Some(kind)) = (table, scope, key.kind.known())
                    {
                        owners.push((kind, key.record_id.clone()));
                    }
                    skip.entry(key.kind).or_default().insert(key.record_id);
                }
            }
        }
        if !contested.is_empty() {
            let envelopes = self.contested_envelopes(scope, &contested).await?;
            skip.entry(KindName::of(Kind::SecretEnvelope))
                .or_default()
                .extend(envelopes);
        }
        if !owners.is_empty() {
            let envelopes = self.envelopes_of(scope, &owners).await?;
            skip.entry(KindName::of(Kind::SecretEnvelope))
                .or_default()
                .extend(envelopes);
        }
        Ok(skip)
    }

    // A personal record a return after Off left contested keeps its secrets' envelopes back too, the ones it held and
    // any made since, so none sealed for a side the person may not keep goes up before they decide (0104).
    async fn envelopes_of(&self, scope: ScopeName, owners: &[(Kind, String)]) -> Result<Vec<String>, SyncError> {
        let mut ids: Vec<String> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .map(|base| base.key.record_id)
            .collect();
        for adapter in self.adapters.in_scope(scope) {
            if adapter.kind() == Kind::SecretEnvelope {
                let local = adapter.records(scope).await?;
                ids.extend(local.records.into_iter().map(|record| record.record_id));
                ids.extend(local.unreadable);
            }
        }
        let owned = |id: &String| {
            parse_envelope_id(id).is_some_and(|(kind, parent, _)| {
                owners
                    .iter()
                    .any(|(owner, owner_id)| *owner == kind && parent.eq_ignore_ascii_case(owner_id))
            })
        };
        Ok(ids.into_iter().filter(owned).collect())
    }

    pub(super) async fn bases_in(&self, scope: ScopeName, kind: Kind) -> Result<Vec<BaseRow>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let rows = txn
            .scan(&RowRange::ScopeKind(Table::Bases, scope, KindName::of(kind)))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Base(base) => Some(base),
                _ => None,
            })
            .collect())
    }

    // In the bases' key order, as `bases_in` reads them.
    async fn bases_named(
        &self,
        scope: ScopeName,
        kind: Kind,
        ids: &HashSet<String>,
    ) -> Result<Vec<BaseRow>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut bases = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(Row::Base(base)) = txn.get(&RowKey::Base(RecordKey::new(scope, kind, id.clone()))).await? {
                bases.push(base);
            }
        }
        bases.sort_by_cached_key(|base| RowKey::Base(base.key.clone()).encoded());
        Ok(bases)
    }

    // Every call carries one when the device holds a key (0051, DPoP), a team's plaintext too: the server judges a push
    // that meets the start of the team's encryption by it (0152). The key is read for each push, since an approval or a
    // recovery in this pass changes which DSK proves.
    async fn push_proof(&self) -> Result<Proof, SyncError> {
        Ok(self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop))
    }

    async fn send(
        &self,
        ctx: &mut PassCtx,
        scope: ScopeName,
        epoch: EpochId,
        batch: &[Pending],
    ) -> Result<Sent, SyncError> {
        let changes: Vec<Change> = batch
            .iter()
            .map(|pending| Change {
                keep_replaced: ctx.keep_replaced.contains(&pending.key),
                ..pending.change()
            })
            .collect();
        let proof = self.push_proof().await?;
        let digest = request_digest(epoch, &changes);
        let retention_ms = i64::try_from(ctx.body.idempotency_retention_secs.saturating_mul(1_000)).unwrap_or(i64::MAX);
        let sent: Vec<(RecordKey, SentPlain)> = batch
            .iter()
            .filter_map(|pending| {
                ctx.sealed_sent
                    .get(&pending.key)
                    .map(|sent| (pending.key.clone(), sent.clone()))
            })
            .collect();
        for fresh in [false, true] {
            let key = self
                .outbox_key(scope, digest, retention_ms, fresh, ctx.sealing.as_deref(), &sent)
                .await?;
            self.check_stop()?;
            // A team's edits go out only under the sign-in they were made in, and none once a delete of them began.
            if let Some(refused) = matches!(scope, ScopeName::Team(_))
                .then(|| self.team_send_refused())
                .flatten()
            {
                return Err(refused);
            }
            let request = PushBatch {
                scope,
                epoch: Some(epoch),
                idempotency_key: Some(key),
                changes: changes.clone(),
                proof: proof.clone(),
            };
            match self.transport.push(request).await {
                Ok(answer) => return self.answered(ctx, scope, epoch, batch, answer.outcomes).await,
                // Refill before any write of this device applies (0051, Push).
                Err(TransportError::EpochChanged) => {
                    self.epoch_changed(scope).await?;
                    return Ok(Sent::EpochChanged);
                }
                Err(TransportError::IdempotencyMismatch) if !fresh => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(TransportError::IdempotencyMismatch.into())
    }

    // The batch in flight keeps its key until answered: the same request within the server's retention reuses it, and
    // anything else, or an older batch, takes a new one (0051, Idempotency).
    async fn outbox_key(
        &self,
        scope: ScopeName,
        digest: [u8; 32],
        retention_ms: i64,
        fresh: bool,
        sealing: Option<&Sealing>,
        sent: &[(RecordKey, SentPlain)],
    ) -> Result<IdempotencyKey, SyncError> {
        let now = self.clock.now_ms();
        let mut txn = begin(&self.state).await?;
        let held = match txn.get(&RowKey::Outbox(scope)).await? {
            Some(Row::Outbox(row))
                if !fresh && row.request_digest == digest && now.saturating_sub(row.created_at_ms) < retention_ms =>
            {
                Some(row)
            }
            _ => None,
        };
        let row = held.unwrap_or_else(|| OutboxRow {
            scope,
            idempotency_key: IdempotencyKey(Uuid::new_v4().to_string()),
            request_digest: digest,
            created_at_ms: now,
        });
        let key = row.idempotency_key.clone();
        txn.put(Row::Outbox(row)).await?;
        // Each sealed write's floor records it as sent, with its wire id, in the commit that writes the outbox row, so a
        // pull after a lost answer knows the copy for this device's own (0114, Writing).
        for (record, plain) in sent {
            let held = super::sealed::floor(txn.as_mut(), record).await?;
            txn.put(Row::SealedFloor(seal::sent_floor(record, held, plain))).await?;
            if let Some(sealing) = sealing.filter(|_| scope == ScopeName::Personal) {
                txn.put(Row::SealedId(sealing.id_row(record, &plain.wire_id))).await?;
            }
        }
        self.check_stop()?;
        txn.commit().await?;
        Ok(key)
    }

    // A batch in flight that the pull showed applied, or that the diff no longer holds, is no longer in flight.
    async fn clear_outbox(&self, scope: ScopeName) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        if txn.get(&RowKey::Outbox(scope)).await?.is_none() {
            return Ok(());
        }
        txn.delete(&RowKey::Outbox(scope)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    pub(super) async fn epoch_changed(&self, scope: ScopeName) -> Result<(), SyncError> {
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        if let Some(Row::Scope(mut row)) = txn.get(&RowKey::Scope(scope)).await? {
            row.refill = true;
            txn.put(Row::Scope(row)).await?;
        }
        txn.delete(&RowKey::Outbox(scope)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    #[expect(clippy::too_many_lines, reason = "each outcome of a batch, written in one commit")]
    async fn answered(
        &self,
        ctx: &mut PassCtx,
        scope: ScopeName,
        epoch: EpochId,
        batch: &[Pending],
        outcomes: Vec<ChangeOutcome>,
    ) -> Result<Sent, SyncError> {
        if outcomes.len() != batch.len() {
            return Err(SyncError::Malformed { what: "push answer" });
        }
        let mut puts = Vec::new();
        let mut drops = Vec::new();
        let mut refusals = Refusals::default();
        let (mut conflicts, mut again) = (false, false);
        let mut tombstones: HashMap<Kind, Vec<String>> = HashMap::new();
        let mut sealed = Vec::new();
        let applied: Vec<bool> = outcomes
            .iter()
            .map(|outcome| matches!(outcome, ChangeOutcome::Applied { .. }))
            .collect();
        for (pending, outcome) in batch.iter().zip(outcomes) {
            let kind = pending.key.kind.known();
            match outcome {
                ChangeOutcome::Applied { tag, service } => {
                    ctx.report.pushed += 1;
                    refusals.drops.push(pending.key.clone());
                    self.restore_landed(&pending.key);
                    let create_once = kind.is_some_and(Kind::is_create_once);
                    match (&pending.op, tag) {
                        (PendingOp::Write { fields, .. }, Some(tag)) => puts.push(BaseRow {
                            key: pending.key.clone(),
                            tag,
                            version: service.map(|stamp| stamp.version),
                            revision: service.map(|stamp| stamp.revision),
                            epoch: Some(epoch),
                            deleted: None,
                            fields: (!create_once).then(|| fields.clone()),
                            created_ms: None,
                        }),
                        (PendingOp::Write { .. }, None) => {}
                        (PendingOp::Delete, Some(tag)) => puts.push(BaseRow {
                            key: pending.key.clone(),
                            tag,
                            version: service.map(|stamp| stamp.version),
                            revision: service.map(|stamp| stamp.revision),
                            epoch: Some(epoch),
                            deleted: Some(DeletedReason::User),
                            fields: kind.and_then(|kind| last_fields(kind, pending.base.as_ref())),
                            created_ms: None,
                        }),
                        (PendingOp::Delete, None) => drops.push(pending.key.clone()),
                    }
                    // A sealed write's base holds its plaintext, never the sealed body, and a sealed deletion's base is
                    // a tombstone, as the diff reads one (0114, Writing).
                    if let Some(sent) = ctx.sealed_sent.get(&pending.key) {
                        if let Some(base) = puts.last_mut().filter(|base| base.key == pending.key) {
                            seal::applied_base(base, sent);
                        }
                        sealed.push((pending.key.clone(), sent.clone()));
                    }
                    if let (Some(kind), PendingOp::Delete) = (kind.filter(|kind| kind.is_create_once()), &pending.op) {
                        tombstones.entry(kind).or_default().push(pending.key.record_id.clone());
                    }
                }
                // The service names the stored tag and no fields, so the device pulls it and merges (0054, A push).
                ChangeOutcome::Conflict { stored } => {
                    ctx.report.conflicts += 1;
                    conflicts = true;
                    if stored.is_none() {
                        if pending.base.is_some() {
                            drops.push(pending.key.clone());
                        }
                    } else {
                        ctx.awaiting_copies.insert(pending.key.clone());
                    }
                }
                // Another device's marker landed first, which the next pull brings.
                ChangeOutcome::Rejected {
                    code: RejectedCode::Role,
                } if is_marker(scope, &pending.key.kind) => again = true,
                ChangeOutcome::Rejected { code }
                    if is_team_data(scope, &pending.key.kind) && team::asks_again(&code) =>
                {
                    again = true;
                    let code = team::asks_again_problem(&code).to_owned();
                    ctx.report.team_problems.insert(scope, code);
                }
                ChangeOutcome::Rejected { code } => {
                    let code = code.as_str().to_owned();
                    ctx.report.refused.push((pending.key.clone(), code.clone()));
                    let print = ctx
                        .sealed_prints
                        .get(&pending.key)
                        .copied()
                        .unwrap_or_else(|| fingerprint(&pending.change()));
                    refusals.puts.push(RefusedRow {
                        key: pending.key.clone(),
                        digest: print,
                        code,
                    });
                }
                ChangeOutcome::Gone | ChangeOutcome::Failed { .. } => {}
            }
        }
        let deleted_history = tombstones.get(&Kind::HistoryEntry).cloned().unwrap_or_default();
        let sealed_deletion = |key: &RecordKey| {
            ctx.sealed_sent
                .get(key)
                .is_some_and(|sent| sent.body == RecordBody::Deleted)
        };
        let gone: Vec<RecordKey> = batch
            .iter()
            .zip(&applied)
            .filter(|(pending, applied)| {
                **applied && (pending.op == PendingOp::Delete || sealed_deletion(&pending.key))
            })
            .map(|(pending, _)| pending.key.clone())
            .collect();
        // What the person set went up as plaintext sealed whole; a sealed deletion set no value.
        let written = taken_writes(batch, &applied)
            .into_iter()
            .filter_map(|(key, fields, base)| match ctx.sealed_sent.get(&key) {
                Some(SentPlain {
                    body: RecordBody::Fields(plain),
                    ..
                }) => Some((key, super::sealed::store_fields(plain), base)),
                Some(_) => None,
                None => Some((key, fields, base)),
            })
            .collect();
        self.commit_answer(
            scope,
            Answer {
                puts,
                drops,
                deleted_history,
                gone,
                written,
                refusals,
                sealed,
            },
        )
        .await?;
        self.tombstones_pushed(scope, tombstones).await?;
        if matches!(scope, ScopeName::Team(_))
            && batch
                .iter()
                .any(|pending| pending.key.kind.known() == Some(Kind::SecretEnvelope))
        {
            self.drop_removed_envelopes(scope).await?;
            self.drop_agreed(scope, batch).await?;
        }
        Ok(Sent::Answered { conflicts, again })
    }

    async fn commit_answer(&self, scope: ScopeName, answer: Answer) -> Result<(), SyncError> {
        let Answer {
            puts,
            drops,
            deleted_history,
            gone,
            written,
            refusals,
            sealed,
        } = answer;
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        // A record the person deleted here has nothing left to approve.
        for key in &gone {
            for row in approval::rows_of(txn.as_mut(), key).await? {
                txn.delete(&RowKey::Approval(row.key, row.field)).await?;
            }
        }
        // The server now holds the value the person set over one a row held back, so the row has nothing left to ask.
        // It holds this device's copy of a personal secret now, with or without a tag in the answer, so the envelope's
        // floor moves to it.
        for (key, sent, base) in &written {
            approval::answered(txn.as_mut(), key, sent, base.as_ref()).await?;
            if key.scope == ScopeName::Personal && key.kind == KindName::of(Kind::SecretEnvelope) {
                crate::keys::keep_taken_envelope(txn.as_mut(), &key.record_id, sent).await?;
            }
        }
        for base in puts {
            txn.put(Row::Base(base)).await?;
        }
        // The person deleted these entries: their ids never come back (0051, Tombstones).
        for record_id in deleted_history {
            txn.put(Row::DeletedHistory(DeletedHistoryRow { record_id })).await?;
        }
        for key in drops {
            txn.delete(&RowKey::Base(key)).await?;
        }
        // The floor moves to this device's own write, and a copy held for the record is dropped (0114, Reading).
        for (key, sent) in sealed {
            let held = super::sealed::floor(txn.as_mut(), &key).await?;
            txn.put(Row::SealedFloor(seal::applied_floor(&key, held, &sent)))
                .await?;
            let wire = RecordKey::new(key.scope, key.kind.clone(), sent.wire_id.clone());
            txn.delete(&RowKey::Held(wire)).await?;
        }
        // The answer and what the server refused land together, so a refusal outlives a restart (0066, `refused`).
        for row in refusals.puts {
            txn.put(Row::Refused(row)).await?;
        }
        for key in refusals.drops {
            txn.delete(&RowKey::Refused(key)).await?;
        }
        txn.delete(&RowKey::Outbox(scope)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    // After the commit, so a crash between sends the deletion again, which the server answers applied.
    async fn tombstones_pushed(
        &self,
        scope: ScopeName,
        tombstones: HashMap<Kind, Vec<String>>,
    ) -> Result<(), SyncError> {
        for (kind, ids) in tombstones {
            let adapter = self
                .adapters
                .in_scope(scope)
                .into_iter()
                .find(|adapter| adapter.kind() == kind);
            if let Some(adapter) = adapter {
                self.check_stop()?;
                adapter.tombstones_pushed(scope, ids).await?;
            }
        }
        Ok(())
    }
}
