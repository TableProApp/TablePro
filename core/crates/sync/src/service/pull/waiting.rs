// The records a pull holds back, and when it takes them up again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_records::Kind;

use super::super::library_seal::{is_sealed_body, is_team_data};
use super::super::sealed::is_sealed;
use super::super::{PassCtx, ServiceSync, begin};
use super::Pull;
use super::commit::PageWrites;
use super::opened::reads_floors;
use super::settle::{LocalIndex, local_indexes};
use crate::adapters::categories::DeviceCategories;
use crate::api::adapter::RecordAdapter;
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::state::{BaseRow, HeldReason, HeldRow, Row, RowRange, Standing, Table};
use crate::api::transport::PulledRecord;

// The copy a refill kept while its kind was off, as the base its refill merges against.
pub(super) fn kept_copy_base(key: &RecordKey, deferred: &PulledRecord) -> Option<BaseRow> {
    deferred.fields.as_ref().map(|fields| BaseRow {
        key: key.clone(),
        // The copy has no tag of its own, so it never reads as the server's copy unchanged.
        tag: ChangeTag::Service(String::new()),
        version: None,
        revision: None,
        epoch: None,
        deleted: None,
        fields: Some(fields.clone()),
        created_ms: None,
    })
}

// A sealed copy held under its wire id did not open or did not count, which only the server serving another changes; one
// only its store refused is held under its local id and goes again (0114, Reading).
fn held_under_wire_id(pull: &Pull, row: &HeldRow) -> bool {
    is_sealed(pull.scope, &row.key.kind)
        && (pull.sealing.is_none() || tablepro_keys::record::is_wire_id(&row.key.record_id))
}

// A team item the keys or its floor refused waits for the server to serve another, and one held unsealed is never taken
// once the team is pinned. A sealed copy only its store refused goes again.
fn rests(pull: &Pull, row: &HeldRow) -> bool {
    if !is_team_data(pull.scope, &row.key.kind) || row.record.deleted.is_some() {
        return false;
    }
    if row.record.fields.as_ref().is_some_and(is_sealed_body) {
        row.reason == HeldReason::Unreadable
    } else {
        pull.team.pinned
    }
}

// A floor's copy a store in refill refused for a record no copy was served for: held under its local id with nothing
// to retry with, so the floor's copy goes again on each pull until the store takes it (0114, A store in refill).
fn refused_unserved(pull: &Pull, row: &HeldRow) -> bool {
    row.reason == HeldReason::RefusedInRefill
        && ((is_sealed(pull.scope, &row.key.kind) && !tablepro_keys::record::is_wire_id(&row.key.record_id))
            || is_team_data(pull.scope, &row.key.kind))
        && row.record.fields.is_none()
        && row.record.fields_json.is_none()
        && row.record.deleted.is_none()
}

// A live envelope held only because its store refused it: the keys judged it before the store saw it, and they hold
// every one they refuse as unreadable (`envelope_opens`).
fn taken_by_keys(row: &HeldRow) -> bool {
    row.record.kind.known() == Some(Kind::SecretEnvelope)
        && row.record.deleted.is_none()
        && matches!(row.reason, HeldReason::AwaitingStore | HeldReason::RefusedInRefill)
}

// A store that keeps a record to itself, or a kind whose category is off, takes nothing a pull brings, a floor's copy
// included (0054, Rules for both providers).
pub(super) fn keep_repairs(pull: &Pull, locals: &HashMap<usize, LocalIndex>, writes: &mut PageWrites) {
    writes.repairs.retain(|(index, record, _)| {
        let kept_here = locals
            .get(index)
            .and_then(|local| local.records.get(&record.record_id))
            .is_some_and(|stored| stored.standing == Standing::LocalOnly);
        !kept_here
            && record
                .kind
                .known()
                .is_some_and(|kind| pull.categories.syncs_record(kind, &record.record_id))
    });
}

pub(super) fn held(reason: HeldReason, key: RecordKey, record: PulledRecord) -> HeldRow {
    HeldRow { key, reason, record }
}

impl ServiceSync {
    // Records held because their store refused the value or its copy did not read go through the pull again from the
    // copy each row keeps, so a store or a build that now takes them does, with no change on the server and after a
    // restart too (0054, Rules for both providers). The rows are the newest copy the server served, and their bases
    // never moved past what the store holds. A record held again as it was writes nothing. A live envelope or history
    // entry is judged at its place in the server's order, which a row does not keep, so one the keys refused waits for
    // the server to serve it again; their deletions need no key and go again like any other. An envelope the keys took
    // and only its store refused goes to the store again without a second judgement, which the order it was taken in
    // no longer holds for.
    pub(super) async fn retry_held(
        &self,
        ctx: &mut PassCtx,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
    ) -> Result<(), SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, pull.scope))
            .await?;
        let unserved: Vec<RecordKey> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Held(row) if reads_floors(pull) && refused_unserved(pull, row) => Some(row.key.clone()),
                _ => None,
            })
            .collect();
        if !unserved.is_empty() {
            let mut writes = PageWrites::default();
            self.floors_again(pull, adapters, &unserved, &mut writes).await?;
            self.settle_all(pull, adapters, Vec::new(), &mut writes).await?;
            ctx.report.store_refused.extend(writes.refused.iter().cloned());
            writes.refused.clear();
            if !writes.is_empty() {
                self.commit_page(writes, None).await?;
            }
        }
        let freed = self.freed(pull, adapters, &rows).await?;
        let held: Vec<HeldRow> = rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.reason == HeldReason::Collides => {
                    (freed.contains(&row.key) && !rests(pull, &row)).then_some(row)
                }
                Row::Held(row)
                    if matches!(
                        row.reason,
                        HeldReason::Unreadable | HeldReason::RefusedInRefill | HeldReason::AwaitingStore
                    ) && (row.record.fields_json.is_some()
                        || row.record.fields.is_some()
                        || row.record.deleted.is_some())
                        && row.record.kind.known().is_some_and(|kind| {
                            (row.record.deleted.is_some()
                                || taken_by_keys(&row)
                                || !matches!(kind, Kind::SecretEnvelope | Kind::HistoryEntry))
                                && adapters.iter().any(|adapter| adapter.kind() == kind)
                        })
                        && !held_under_wire_id(pull, &row)
                        && !rests(pull, &row) =>
                {
                    Some(row)
                }
                _ => None,
            })
            .collect();
        if held.is_empty() {
            return Ok(());
        }
        // What a refill held takes the pull as the refill would have; the rest merges as any pull does.
        let (refilled, merged): (Vec<HeldRow>, Vec<HeldRow>) = held
            .into_iter()
            .partition(|row| row.reason == HeldReason::RefusedInRefill);
        for (batch, refill) in [(refilled, true), (merged, false)] {
            if batch.is_empty() {
                continue;
            }
            let wins = std::mem::take(&mut pull.pull_wins);
            if refill {
                pull.pull_wins = batch.iter().filter_map(|row| row.record.kind.known()).collect();
            }
            let (taken, records): (Vec<&HeldRow>, Vec<&HeldRow>) = batch.iter().partition(|row| taken_by_keys(row));
            let records = records.into_iter().map(|row| row.record.clone()).collect();
            let taken = taken.into_iter().map(|row| row.record.clone()).collect();
            pull.team.again = true;
            let taken = self.take_again(pull, adapters, records, taken).await;
            pull.team.again = false;
            pull.pull_wins = wins;
            let mut writes = taken?;
            ctx.report.store_refused.extend(writes.refused.iter().cloned());
            writes.held.retain(|row| !batch.contains(row));
            writes.refused.clear();
            if !writes.is_empty() {
                self.commit_page(writes, None).await?;
            }
        }
        Ok(())
    }

    // The team items held for their id whose other spelling is gone since.
    async fn freed(
        &self,
        pull: &Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        rows: &[Row],
    ) -> Result<HashSet<RecordKey>, SyncError> {
        let waits: Vec<&HeldRow> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.reason == HeldReason::Collides && row.record.deleted.is_none() => Some(row),
                _ => None,
            })
            .collect();
        if waits.is_empty() {
            return Ok(HashSet::new());
        }
        let records: Vec<PulledRecord> = waits.iter().map(|row| row.record.clone()).collect();
        let locals = local_indexes(pull.scope, adapters, &records, &[]).await?;
        let collided = self.colliding(pull.scope, adapters, &records, &locals).await?;
        Ok(waits
            .into_iter()
            .map(|row| row.key.clone())
            .filter(|key| !collided.contains(key))
            .collect())
    }

    async fn take_again(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        records: Vec<PulledRecord>,
        taken: Vec<PulledRecord>,
    ) -> Result<PageWrites, SyncError> {
        let mut writes = self.take_page(pull, adapters, records).await?;
        self.settle_all(pull, adapters, taken, &mut writes).await?;
        Ok(writes)
    }

    pub(super) async fn held_refills(&self, scope: ScopeName) -> Result<HashSet<RecordKey>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(held) if held.reason == HeldReason::RefusedInRefill => Some(held.key),
                _ => None,
            })
            .collect())
    }

    // Envelopes, in the history scope entries, in a team its sealed items, and with `records` the sealed personal
    // records, kept until the keys could open them. A kind turned off waits for nothing.
    pub(super) async fn waiting_envelopes(
        &self,
        scope: ScopeName,
        categories: &DeviceCategories,
        records: bool,
    ) -> Result<Vec<RecordKey>, SyncError> {
        let sealed = match scope {
            ScopeName::History => Kind::HistoryEntry,
            ScopeName::Personal | ScopeName::Team(_) => Kind::SecretEnvelope,
        };
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.reason == HeldReason::AwaitingDeviceApproval => Some(row.key),
                _ => None,
            })
            .filter(|key| {
                (key.kind == KindName::of(sealed) && categories.syncs_record(sealed, &key.record_id))
                    || (records && is_sealed(scope, &key.kind))
                    || is_team_data(scope, &key.kind)
            })
            .collect())
    }
}
