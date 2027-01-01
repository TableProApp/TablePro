// A push's team items once the team is encrypted (0152, Writing): each change diffed against the copy this device last
// opened, ordered as plaintext, and sealed whole under the team key at its floor's next revision. A copy the person did
// not change goes up only when the server lost it or served an older one, and this device vouches for it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;

use super::super::library_seal::{
    ROTATION_DUE, TeamPush, has_copy, is_team_data, marker_fields, marker_key, writes_back,
};
use super::super::scopes::kind_off;
use super::super::sealed::{self, SentPlain, store_fields};
use super::super::team_library::{UnsentState, library_kind, with_unknown_members, writes};
use super::super::{PassCtx, ServiceSync, begin};
use super::{AfterPush, Refusals, fingerprint, going_up, hold_colliding, named_of, seal, standing_refusals};
use crate::adapters::approval;
use crate::api::adapter::{LocalRecords, RecordAdapter};
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{RecordBody, RecordToSeal};
use crate::api::scopes::{LibraryState, Role, ScopeInfo};
use crate::api::state::{BaseRow, RefusedRow, Row, RowKey, RowRange, ScopeRow, SealedFloorRow, Standing, Table};
use crate::api::team_library::TeamLibraryError;
use crate::api::transport::RejectedCode;
use crate::engine::{Diffed, Pending, PendingOp, diff};

// One kind's diff against the copies this device last agreed on: each base, but the floor's copy where the base says a
// write-back is owed or is gone. With no floors it is the diff any team had before sealing.
pub(in crate::service) struct ItemDiff {
    pub(in crate::service) diffed: Diffed,
    pub(in crate::service) local: LocalRecords,
    pub(in crate::service) bases: Vec<BaseRow>,
    floors: HashMap<String, SealedFloorRow>,
    // The records the server holds nothing of, which go up with no tag.
    absent: HashSet<String>,
    // The records whose floor copy the server has to take back.
    owed: HashSet<String>,
}

impl ItemDiff {
    // The change as it goes up, under the tag the server stores.
    pub(in crate::service) fn sent(&self, pending: &Pending) -> Pending {
        let absent = self.absent.contains(&pending.key.record_id);
        Pending {
            base: pending.base.clone().filter(|_| !absent),
            ..pending.clone()
        }
    }

    // An edit of an item the team has in the clear, with a value of the server's that the person did not take: sealed
    // whole, it would carry that value under this device's name. The conversion asks the owner first (0152, Writing).
    fn asks_first(&self, pending: &Pending, held: &approval::Held) -> bool {
        let id = pending.key.record_id.as_str();
        matches!(pending.op, PendingOp::Write { .. })
            && self.floors.get(id).is_none_or(|floor| floor.copy.is_none())
            && held.refused(&pending.key.kind, id).is_some()
    }

    fn write_backs(&self, info: &ScopeInfo, newest: Version, skipped: &HashSet<String>) -> Vec<Pending> {
        let changed: HashSet<&str> = self
            .diffed
            .pending
            .iter()
            .map(|pending| pending.key.record_id.as_str())
            .collect();
        let mut out: Vec<Pending> = Vec::new();
        for base in &self.bases {
            let id = base.key.record_id.as_str();
            let owed = self.owed.contains(id) || (self.absent.contains(id) && base.deleted.is_none());
            let Some(copy) = self.floors.get(id).and_then(|floor| floor.copy.as_ref()) else {
                continue;
            };
            if !owed || changed.contains(id) || skipped.contains(id) || !writes_back(copy, newest, info.role) {
                continue;
            }
            let stored = self.local.records.iter().find(|record| record.record_id == id);
            let op = match (copy.deleted, &copy.fields, stored) {
                (true, _, None) => PendingOp::Delete,
                (false, Some(fields), Some(stored)) if stored.standing == Standing::Syncs => {
                    let fields = store_fields(fields);
                    PendingOp::Write {
                        patch: fields.clone(),
                        fields,
                    }
                }
                _ => continue,
            };
            out.push(self.sent(&Pending {
                key: base.key.clone(),
                base: Some(base.clone()),
                op,
                wire_id: None,
            }));
        }
        out
    }
}

// What this device sends again after its account restarted the team's key (0152, Restarting a team key): each copy under
// a key from before the restart, over whatever the server serves of it, since no one can open that now.
struct Resend {
    from: Version,
    // The tag of each row the pull holds, which can be newer than the base.
    held: HashMap<RecordKey, ChangeTag>,
    contested: HashSet<RecordKey>,
}

impl Resend {
    fn pending(&self, items: &ItemDiff, sending: &[Pending]) -> Vec<Pending> {
        let sending: HashSet<&RecordKey> = sending.iter().map(|pending| &pending.key).collect();
        let mut out: Vec<Pending> = items
            .floors
            .values()
            .filter(|floor| !sending.contains(&floor.key) && !self.contested.contains(&floor.key))
            .filter_map(|floor| {
                let copy = floor.copy.as_ref().filter(|copy| copy.kv < self.from)?;
                let base = items.bases.iter().find(|base| base.key == floor.key);
                let known = base.filter(|_| !items.absent.contains(&floor.key.record_id));
                let tag = self.held.get(&floor.key).or(known.map(|base| &base.tag)).cloned();
                let op = match (&copy.fields, copy.deleted) {
                    (_, true) if tag.is_some() => PendingOp::Delete,
                    (Some(fields), false) => {
                        let fields = store_fields(fields);
                        PendingOp::Write {
                            patch: fields.clone(),
                            fields,
                        }
                    }
                    _ => return None,
                };
                Some(Pending {
                    key: floor.key.clone(),
                    base: tag.map(|tag| sealed::ancestor(&floor.key, copy, Some(&tag))),
                    op,
                    wire_id: None,
                })
            })
            .collect();
        out.sort_by(|a, b| a.key.record_id.cmp(&b.key.record_id));
        out
    }
}

// The store's copies with the members of the floor's this build does not know, a deletion's included. A sealed write
// replaces the whole record, so what it leaves out is gone for every device, and a build never drops a member it does not
// know on purpose.
fn with_floor_members(kind: Kind, mut local: LocalRecords, floors: &HashMap<String, SealedFloorRow>) -> LocalRecords {
    let Some(library) = library_kind(kind) else {
        return local;
    };
    for record in &mut local.records {
        let held = floors
            .get(&record.record_id)
            .and_then(|floor| floor.copy.as_ref())
            .and_then(|copy| copy.fields.as_ref())
            .map(store_fields);
        if held.is_some() {
            record.fields = with_unknown_members(library, held.as_ref(), record.fields.clone());
        }
    }
    local
}

// The answers that say the team moved on since the body or the keys this push was built from: it reads them again and
// seals again, and the change is never kept as refused.
pub(in crate::service) fn asks_again(code: &RejectedCode) -> bool {
    matches!(
        code,
        RejectedCode::SealedRequired
            | RejectedCode::LibraryNotSealed
            | RejectedCode::KeyVersionStale
            | RejectedCode::KeyVersionUnknown
            | RejectedCode::RotationDue
    )
}

// A refusal a build from before 0152 kept of a team's item, whose answer only says that the item waits: it never keeps
// the item back.
pub(in crate::service) fn waits_since(refusal: &RefusedRow) -> bool {
    is_team_data(refusal.key.scope, &refusal.key.kind) && asks_again(&RejectedCode::parse(&refusal.code))
}

// What the app hears of an answer that asks again.
pub(super) fn asks_again_problem(code: &RejectedCode) -> &str {
    match code {
        RejectedCode::RotationDue => ROTATION_DUE,
        // The installation takes items only from encrypted teams, and this one is not encrypted.
        RejectedCode::SealedRequired => TeamLibraryError::EncryptionOff.code(),
        code => code.as_str(),
    }
}

fn marker_base(key: &RecordKey, tag: ChangeTag) -> BaseRow {
    BaseRow {
        key: key.clone(),
        tag,
        version: None,
        revision: None,
        epoch: None,
        deleted: None,
        fields: Some(marker_fields()),
        created_ms: None,
    }
}

impl ServiceSync {
    pub(in crate::service) async fn item_diff(
        &self,
        scope: ScopeName,
        adapter: &Arc<dyn RecordAdapter>,
        held: &approval::Held,
        skipped: &HashSet<String>,
    ) -> Result<ItemDiff, SyncError> {
        let kind = adapter.kind();
        let mut bases = self.bases_in(scope, kind).await?;
        let floors = sealed::floors(begin(&self.state).await?.as_mut(), scope, &KindName::of(kind)).await?;
        let mut owed = HashSet::new();
        for base in &mut bases {
            let copy = floors.get(&base.key.record_id).and_then(|floor| floor.copy.as_ref());
            if let Some(copy) = copy.filter(|_| base.deleted.is_none() && base.fields.is_none()) {
                owed.insert(base.key.record_id.clone());
                *base = sealed::ancestor(&base.key, copy, Some(&base.tag));
            }
        }
        let based: HashSet<&str> = bases.iter().map(|base| base.key.record_id.as_str()).collect();
        let mut unbased: Vec<BaseRow> = floors
            .values()
            .filter(|floor| !based.contains(floor.key.record_id.as_str()))
            .filter_map(|floor| {
                let copy = floor.copy.as_ref().filter(|copy| has_copy(copy))?;
                Some(sealed::ancestor(&floor.key, copy, None))
            })
            .collect();
        unbased.sort_by(|a, b| a.key.record_id.cmp(&b.key.record_id));
        let absent: HashSet<String> = unbased.iter().map(|base| base.key.record_id.clone()).collect();
        bases.extend(unbased);
        let records = with_floor_members(kind, adapter.records(scope).await?, &floors);
        let local = going_up(kind, scope, records, &bases, held);
        let mut diffed = diff(scope, kind, &local, &bases, skipped);
        // The server holds nothing of the record, so there is nothing to delete.
        diffed
            .pending
            .retain(|pending| pending.op != PendingOp::Delete || !absent.contains(&pending.key.record_id));
        Ok(ItemDiff {
            diffed,
            local,
            bases,
            floors,
            absent,
            owed,
        })
    }

    pub(super) async fn tell_unreadable(
        &self,
        ctx: &mut PassCtx,
        scope: ScopeName,
        mode: TeamPush,
    ) -> Result<(), SyncError> {
        if matches!(mode, TeamPush::Sealed(_)) && !self.edits_on_unreadable(scope).await?.is_empty() {
            let code = TeamLibraryError::ItemUnreadable.code().to_owned();
            ctx.report.team_problems.insert(scope, code);
        }
        Ok(())
    }

    // Sends nothing of a team whose items cannot go up now, and says why: with edits waiting, or `always`.
    pub(super) async fn team_waits(
        &self,
        ctx: &mut PassCtx,
        scope: ScopeName,
        code: &str,
        always: bool,
    ) -> Result<AfterPush, SyncError> {
        let unsent = self.team_diff(scope).await?;
        let passwords = self.passwords_alone(scope, &unsent).await?.len();
        let items = unsent.iter().filter(|unsent| unsent.state != UnsentState::Conflict);
        let waiting = items.count() + passwords;
        if waiting > 0 || always {
            tracing::debug!(code, waiting, "a team's items wait");
            ctx.report.team_problems.insert(scope, code.to_owned());
        }
        ctx.report.queued += waiting;
        *ctx.report.queued_in.entry(scope).or_default() += waiting;
        Ok(AfterPush::Done)
    }

    // The team's changes as plaintext, the marker first where the server stores none.
    pub(super) async fn team_pending(
        &self,
        ctx: &mut PassCtx,
        row: &ScopeRow,
        info: &ScopeInfo,
        kv: Version,
    ) -> Result<(Option<Pending>, Vec<Pending>), SyncError> {
        let scope = row.scope;
        let skip = self.skipped(scope).await?;
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let (refused, _) = standing_refusals(self.refused_in(scope).await?, row);
        let categories = ctx.categories_in(scope);
        let resend = if ctx.named.is_none() {
            self.resend(info).await?
        } else {
            None
        };
        let none = HashSet::new();
        let mut out = Vec::new();
        let mut refusals = Refusals::default();
        for adapter in self.adapters.in_scope(scope) {
            let kind = adapter.kind();
            if library_kind(kind).is_none() || kind_off(row.policies, scope, kind) || !categories.syncs(kind) {
                continue;
            }
            let named = match &ctx.named {
                Some(named) => match named_of(named, kind) {
                    Some(ids) => Some(ids),
                    None => continue,
                },
                None => None,
            };
            let skipped = skip.get(&KindName::of(kind)).unwrap_or(&none);
            let mut items = self.item_diff(scope, &adapter, &held, skipped).await?;
            hold_colliding(&mut items.diffed, kind, &items.local, &items.bases);
            let mut pending: Vec<Pending> = items.diffed.pending.iter().map(|pending| items.sent(pending)).collect();
            pending.extend(items.write_backs(info, kv, skipped));
            if let Some(resend) = &resend {
                let again = resend.pending(&items, &pending);
                pending.extend(again);
            }
            let mut failed = std::mem::take(&mut items.diffed.refused);
            if let Some(ids) = &named {
                pending.retain(|pending| ids.contains(&pending.key.record_id));
                failed.retain(|(key, _)| ids.contains(&key.record_id));
            }
            let mut standing: HashSet<RecordKey> = skipped
                .iter()
                .chain(&items.local.unreadable)
                .map(|id| RecordKey::new(scope, kind, id.clone()))
                .collect();
            for (key, code) in failed {
                ctx.report.refused.push((key.clone(), code.to_owned()));
                standing.insert(key.clone());
                refusals.keep(&refused, key, [0; 32], code);
            }
            pending.retain(|pending| {
                let asks = items.asks_first(pending, &held);
                if asks {
                    standing.insert(pending.key.clone());
                }
                !asks
            });
            pending.retain(|pending| {
                let print = fingerprint(&pending.change());
                let held = refused.get(&pending.key).is_some_and(|held| held.digest == print);
                if held {
                    standing.insert(pending.key.clone());
                }
                !held
            });
            refusals.drop_unless(&refused, scope, kind, named.as_ref(), &standing);
            out.extend(pending);
        }
        let marker = self.marker_due(info, resend.as_ref()).await?.filter(|pending| {
            let print = fingerprint(&pending.change());
            refused.get(&pending.key).is_none_or(|held| held.digest != print)
        });
        self.forget_pruned(Vec::new(), refusals, Vec::new()).await?;
        Ok((marker, out))
    }

    async fn resend(&self, info: &ScopeInfo) -> Result<Option<Resend>, SyncError> {
        let ScopeName::Team(team) = info.scope else {
            return Ok(None);
        };
        if info.role != Some(Role::Owner) {
            return Ok(None);
        }
        let Some(from) = self.keys.team_restarted_at(team).await? else {
            return Ok(None);
        };
        let mut txn = begin(&self.state).await?;
        let mut held = HashMap::new();
        let mut contested = HashSet::new();
        for table in [Table::Held, Table::Conflicts] {
            for row in txn.scan(&RowRange::Scope(table, info.scope)).await? {
                match row {
                    Row::Held(row) if row.record.deleted.is_none() => {
                        held.insert(row.key, row.record.tag);
                    }
                    Row::Conflict(row) => {
                        contested.insert(row.key);
                    }
                    _ => {}
                }
            }
        }
        Ok(Some(Resend { from, held, contested }))
    }

    // A team created encrypted has no marker until the first device that writes sends it (0152, The marker). After a
    // restart the owner writes it again, since a member confirmed since then opens no older one.
    async fn marker_due(&self, info: &ScopeInfo, resend: Option<&Resend>) -> Result<Option<Pending>, SyncError> {
        let ScopeName::Team(team) = info.scope else {
            return Ok(None);
        };
        let due = match info.library.as_ref().map(|library| library.state) {
            Some(LibraryState::Sealed) => true,
            // The start call left the marker, which only a restart puts under a key nobody holds.
            Some(LibraryState::Sealing) => resend.is_some(),
            _ => false,
        };
        if !due || !writes(info.role) {
            return Ok(None);
        }
        let key = marker_key(team);
        let mut txn = begin(&self.state).await?;
        let copy = sealed::floor(txn.as_mut(), &key).await?.and_then(|floor| floor.copy);
        let older = resend.filter(|resend| copy.as_ref().is_none_or(|copy| copy.kv < resend.from));
        if older.is_none() && txn.get(&RowKey::Held(key.clone())).await?.is_some() {
            return Ok(None);
        }
        let base = match txn.get(&RowKey::Base(key.clone())).await? {
            Some(Row::Base(base)) if base.deleted.is_none() && older.is_none() => return Ok(None),
            Some(Row::Base(base)) => Some(base),
            _ => None,
        };
        let served = older.and_then(|resend| resend.held.get(&key)).cloned();
        let base = match (served, base) {
            (Some(tag), base) => Some(BaseRow {
                tag: tag.clone(),
                ..base.unwrap_or_else(|| marker_base(&key, tag))
            }),
            (None, base) => base,
        };
        Ok(Some(Pending {
            key,
            base,
            op: PendingOp::Write {
                fields: marker_fields(),
                patch: marker_fields(),
            },
            wire_id: None,
        }))
    }

    // Seals each item of the push under `kv`, in the order given. None when the keys cannot, so nothing of the push goes
    // up: an envelope's deletion never leaves without its connection's.
    pub(super) async fn seal_items(
        &self,
        ctx: &mut PassCtx,
        team: TeamId,
        kv: Version,
        pending: Vec<Pending>,
    ) -> Result<Option<Vec<Pending>>, SyncError> {
        let scope = ScopeName::Team(team);
        let mut asked = Vec::new();
        let mut plain: HashMap<RecordKey, (Version, RecordBody, [u8; 32])> = HashMap::new();
        let mut kept = Vec::with_capacity(pending.len());
        let mut txn = begin(&self.state).await?;
        for pending in pending {
            if !is_team_data(scope, &pending.key.kind) {
                kept.push(pending);
                continue;
            }
            let copy = sealed::floor(txn.as_mut(), &pending.key)
                .await?
                .and_then(|floor| floor.copy);
            let Some(rv) = seal::next_rv(copy.as_ref(), kv) else {
                tracing::debug!("a team item waits for the next key version");
                continue;
            };
            let body = match &pending.op {
                PendingOp::Write { fields, .. } => RecordBody::Fields(fields.clone()),
                PendingOp::Delete => RecordBody::Deleted,
            };
            asked.push(RecordToSeal {
                kind: pending.key.kind.clone(),
                wire_id: pending.key.record_id.clone(),
                local_id: pending.key.record_id.clone(),
                rv,
                body: body.clone(),
            });
            // Read here, as sealing turns a deletion into a write.
            if self.keeps_replaced(&ctx.body, &pending) {
                ctx.keep_replaced.insert(pending.key.clone());
            } else {
                ctx.keep_replaced.remove(&pending.key);
            }
            plain.insert(pending.key.clone(), (rv, body, fingerprint(&pending.change())));
            kept.push(pending);
        }
        drop(txn);
        if asked.is_empty() {
            return Ok(Some(kept));
        }
        self.check_stop()?;
        let count = asked.len();
        let sealed = match self.keys.seal_team_records(team, kv, asked).await {
            Ok(sealed) => sealed,
            Err(
                error @ (SyncError::Keys(_)
                | SyncError::NotAllowed { .. }
                | SyncError::Locked { .. }
                | SyncError::Rejected { .. }),
            ) => {
                tracing::debug!(code = error.code(), "team items wait for keys that seal them");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if sealed.len() != count {
            return Err(SyncError::Malformed { what: "sealed records" });
        }
        let mut sealed = sealed.into_iter();
        for pending in &mut kept {
            let Some((rv, body, print)) = plain.remove(&pending.key) else {
                continue;
            };
            let Some(out) = sealed.next() else {
                return Err(SyncError::Malformed { what: "sealed records" });
            };
            ctx.sealed_prints.insert(pending.key.clone(), print);
            ctx.sealed_sent.insert(
                pending.key.clone(),
                SentPlain {
                    kv,
                    rv,
                    wire_id: pending.key.record_id.clone(),
                    body,
                    digest: out.digest,
                },
            );
            pending.op = PendingOp::Write {
                fields: out.fields.clone(),
                patch: out.fields,
            };
        }
        Ok(Some(kept))
    }
}
