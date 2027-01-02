// What a page writes: the stores first, then the bases and the cursor.

use std::collections::HashMap;
use std::sync::Arc;

use tablepro_records::Kind;

use super::super::library_seal::{bare_floor, is_sealed_body, is_team_data};
use super::super::sealed::{floor, is_sealed};
use super::super::team_library::library_kind;
use super::super::{ServiceSync, begin};
use super::Pull;
use super::waiting::held;
use crate::adapters::apply_keeping;
use crate::adapters::approval::{self, Split};
use crate::api::adapter::{LocalChange, PulledWriter, RecordAdapter};
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::state::{
    BaseRow, ConflictRow, DeferredRow, HeldReason, HeldRow, Row, RowKey, ScopeRow, SealedFloorRow, StateTxn,
};
use crate::api::transport::{DeletedReason, PulledRecord};
use crate::engine::{MY_QUERIES, of_mine};

#[derive(Debug, Default)]
pub(super) struct PageWrites {
    // Each store change with the pulled record it settles, which is held if the store refuses it.
    pub(super) store: Vec<(usize, PulledRecord, LocalChange)>,
    // The floor's copy a store in refill takes, under the record's local id, written unless the store keeps the
    // record to itself or its category is off (0114, A store in refill).
    pub(super) repairs: Vec<(usize, PulledRecord, LocalChange)>,
    pub(super) bases: Vec<BaseRow>,
    pub(super) dropped: Vec<RecordKey>,
    pub(super) held: Vec<HeldRow>,
    pub(super) unheld: Vec<RecordKey>,
    pub(super) conflicts: Vec<ConflictRow>,
    // Open conflicts a pull settled.
    pub(super) resolved: Vec<RecordKey>,
    pub(super) approvals: Vec<(RecordKey, Split)>,
    pub(super) deferred: Vec<DeferredRow>,
    pub(super) undeferred: Vec<RecordKey>,
    // Rows of other tables that settle in the same commit.
    pub(super) rows: Vec<Row>,
    // Records the store refused to keep, held by id with the server's copy.
    pub(super) refused: Vec<RecordKey>,
    // The queries a page cut short was taking out of My Queries, settled by a pull that read all that changed.
    pub(super) cut_short: Vec<RecordKey>,
    // The refills this commit ends, as their `stores_kinds` marks.
    pub(super) refilled: Vec<RowKey>,
    // Each sealed personal record's floor, written with its base (0114, The floor and the mark).
    pub(super) floors: Vec<SealedFloorRow>,
}

impl PageWrites {
    pub(super) fn is_empty(&self) -> bool {
        self.store.is_empty()
            && self.repairs.is_empty()
            && self.bases.is_empty()
            && self.dropped.is_empty()
            && self.held.is_empty()
            && self.unheld.is_empty()
            && self.conflicts.is_empty()
            && self.resolved.is_empty()
            && self.approvals.is_empty()
            && self.deferred.is_empty()
            && self.undeferred.is_empty()
            && self.rows.is_empty()
            && self.refilled.is_empty()
            && self.floors.is_empty()
            && self.cut_short.is_empty()
    }

    // The team items whose served copy the stores take whole, and the queries a pull takes out of My Queries, with the
    // base each gets once the page commits.
    pub(super) fn landing(&self) -> Vec<Row> {
        self.store
            .iter()
            .filter(|(_, record, change)| {
                record.kind.known().is_some_and(|kind| {
                    library_kind(kind).is_some()
                        || (MY_QUERIES.contains(&kind) && matches!(change, LocalChange::Delete { .. }))
                })
            })
            .filter_map(|(_, record, change)| {
                let base = self
                    .bases
                    .iter()
                    .find(|base| base.key.kind == record.kind && base.key.record_id == record.record_id)?;
                let whole = match change {
                    LocalChange::Put { fields, .. } => base.deleted.is_none() && base.fields.as_ref() == Some(fields),
                    LocalChange::Delete { .. } => base.deleted.is_some(),
                };
                whole.then(|| Row::PendingBase(base.clone()))
            })
            .collect()
    }

    // The store refused the record's value: it is held by id with the server's copy, as a record this build cannot
    // read is, and nothing the pull settled for it lands, so its base stays the copy the store holds (0054, Rules for
    // both providers).
    fn refuse(&mut self, key: RecordKey, record: PulledRecord, refilling: bool) {
        self.bases.retain(|base| base.key != key);
        self.dropped.retain(|dropped| *dropped != key);
        self.unheld.retain(|unheld| *unheld != key);
        self.resolved.retain(|resolved| *resolved != key);
        self.approvals.retain(|(approved, _)| *approved != key);
        self.undeferred.retain(|undeferred| *undeferred != key);
        self.held.retain(|held| held.key != key);
        // The device did not take the copy, so its floor stays where it was.
        self.floors.retain(|floor| floor.key != key);
        // A history entry is held sealed. One whose sealed copy is gone keeps only its id, so no plaintext rests in the
        // state file, and the server serves the sealed copy again.
        let record = if key.kind.known() == Some(Kind::HistoryEntry) && record.fields_json.is_none() {
            PulledRecord {
                fields: None,
                fields_json: None,
                ..record
            }
        } else {
            record
        };
        let reason = if refilling {
            HeldReason::RefusedInRefill
        } else if (key.kind.known() == Some(Kind::SecretEnvelope) && record.deleted.is_none())
            || (is_team_data(key.scope, &key.kind) && record.fields.as_ref().is_some_and(is_sealed_body))
        {
            HeldReason::AwaitingStore
        } else {
            HeldReason::Unreadable
        };
        self.held.push(held(reason, key.clone(), record));
        self.refused.push(key);
    }
}

// The kinds `landing` notes before the stores take them.
pub(super) fn lands_first(key: &RecordKey) -> bool {
    is_team_data(key.scope, &key.kind) || of_mine(key)
}

// Before a record lands with another destination, the store lets go of the secrets synced for the old one; a record
// whose secrets it could not let go of does not land, and comes back to be held. No stop check comes between, so
// `secrets_landed` settles every secret taken out (0114, A pulled destination does not take a stored secret).
async fn release_secrets(
    scope: ScopeName,
    kind: Kind,
    landing: Option<&dyn RecordAdapter>,
    passwords: bool,
    changes: Vec<(PulledRecord, LocalChange)>,
) -> (Vec<(PulledRecord, LocalChange)>, Vec<PulledRecord>) {
    let Some(secrets) = landing else {
        return (changes, Vec::new());
    };
    let mut kept = Vec::with_capacity(changes.len());
    let mut released = Vec::new();
    for (record, change) in changes {
        let asked = match &change {
            LocalChange::Put { record_id, fields } if passwords => {
                secrets.parent_landing(scope, kind, record_id, fields).await
            }
            LocalChange::Put { record_id, fields } => secrets.parent_retyping(scope, kind, record_id, fields).await,
            LocalChange::Delete { .. } => Ok(()),
        };
        if let Err(error) = asked {
            tracing::debug!(
                code = error.code(),
                "a record waits until its old secrets leave the store"
            );
            released.push(record);
            continue;
        }
        kept.push((record, change));
    }
    (kept, released)
}

// After the store took or refused those records, each secret a landing took out goes back where its record points
// now, or stays out. It runs past a stop and a failed write. One that cannot go back yet stays marked, its envelope
// held back, and the next pass puts it back, so the pass goes on.
async fn secrets_landed(scope: ScopeName, kind: Kind, landing: Option<&dyn RecordAdapter>, record_ids: &[String]) {
    let Some(secrets) = landing else {
        return;
    };
    for record_id in record_ids {
        if let Err(error) = secrets.parent_landed(scope, kind, record_id).await {
            tracing::warn!(code = error.code(), "a secret a pull took out is not back yet");
        }
    }
}

impl ServiceSync {
    // One store write per adapter, each after a stop check (P1-M4).
    pub(super) async fn write_store(
        &self,
        pull: &Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        let scope = pull.scope;
        let repairs = std::mem::take(&mut writes.repairs);
        let repaired: Vec<RecordKey> = repairs
            .iter()
            .map(|(_, record, _)| RecordKey::new(scope, record.kind.clone(), record.record_id.clone()))
            .collect();
        let mut named: HashMap<usize, Vec<String>> = HashMap::new();
        for (index, record, change) in &writes.store {
            if let (Some(DeletedReason::User), LocalChange::Delete { record_id }) = (record.deleted, change) {
                named.entry(*index).or_default().push(record_id.clone());
            }
        }
        let mut grouped: Vec<(usize, Vec<(PulledRecord, LocalChange)>)> = Vec::new();
        for (index, record, change) in repairs.into_iter().chain(writes.store.drain(..)) {
            match grouped.iter_mut().find(|(held, _)| *held == index) {
                Some((_, changes)) => changes.push((record, change)),
                None => grouped.push((index, vec![(record, change)])),
            }
        }
        // An envelope lands only on its record as the store holds it, so the records of the same page go first.
        grouped.sort_by_key(|(index, _)| {
            adapters
                .get(*index)
                .is_some_and(|adapter| adapter.kind() == Kind::SecretEnvelope)
        });
        let secrets = adapters
            .iter()
            .find(|adapter| adapter.kind() == Kind::SecretEnvelope)
            .cloned();
        for (index, changes) in grouped {
            if let Some(adapter) = adapters.get(index) {
                let landing = secrets.as_deref().filter(|_| adapter.kind() != Kind::SecretEnvelope);
                let _held = match landing {
                    Some(secrets) => secrets.landing_hold().await,
                    None => None,
                };
                let puts: Vec<String> = changes
                    .iter()
                    .filter_map(|(_, change)| match change {
                        LocalChange::Put { record_id, .. } => Some(record_id.clone()),
                        LocalChange::Delete { .. } => None,
                    })
                    .collect();
                let (changes, released) =
                    release_secrets(scope, adapter.kind(), landing, pull.passwords, changes).await;
                if let Some(deleted) = named.get(&index) {
                    adapter.deleted_elsewhere(deleted);
                }
                let applied = apply_keeping(adapter.as_ref(), scope, changes, || self.check_stop()).await;
                secrets_landed(scope, adapter.kind(), landing, &puts).await;
                let applied = applied?;
                for record in released.into_iter().chain(applied.refused) {
                    let key = RecordKey::new(scope, record.kind.clone(), record.record_id.clone());
                    // Only the sealed copy of this very record stands in for it; a server tombstone carries no plaintext,
                    // while a sealed deletion is held as the copy it opened from.
                    let record = match pull.sealed.get(&key) {
                        Some(sealed)
                            if sealed.tag == record.tag
                                && (record.deleted.is_none()
                                    || is_sealed(scope, &record.kind)
                                    || is_team_data(scope, &record.kind)) =>
                        {
                            sealed.clone()
                        }
                        _ => record,
                    };
                    let refilling = pull.held_refills.contains(&key)
                        || record.kind.known().is_some_and(|kind| pull.pull_wins.contains(&kind));
                    writes.refuse(key, record, refilling);
                }
            }
        }
        // A floor's copy the store took ends the hold an earlier refusal of it left.
        for key in repaired {
            if !writes.refused.contains(&key) {
                writes.unheld.push(key);
            }
        }
        Ok(())
    }

    pub(super) async fn commit_page(&self, writes: PageWrites, row: Option<&ScopeRow>) -> Result<(), SyncError> {
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        for key in writes.unheld {
            txn.delete(&RowKey::Held(key)).await?;
        }
        let settled = writes.bases.iter().map(|base| &base.key);
        for key in settled.chain(&writes.refused).chain(&writes.cut_short) {
            if lands_first(key) {
                txn.delete(&RowKey::PendingBase(key.clone())).await?;
            }
        }
        for base in writes.bases {
            txn.put(Row::Base(base)).await?;
        }
        for key in writes.dropped {
            txn.delete(&RowKey::Base(key)).await?;
        }
        for held in writes.held {
            if !keeps_whole_hold(txn.as_mut(), &held, &writes.refused).await? {
                txn.put(Row::Held(held)).await?;
            }
        }
        for key in writes.resolved {
            txn.delete(&RowKey::Conflict(key)).await?;
        }
        for conflict in writes.conflicts {
            txn.put(Row::Conflict(conflict)).await?;
        }
        for (key, split) in &writes.approvals {
            approval::write(txn.as_mut(), key, split).await?;
        }
        for key in writes.undeferred {
            txn.delete(&RowKey::Deferred(key)).await?;
        }
        for row in writes.deferred {
            txn.put(Row::Deferred(row)).await?;
        }
        for row in writes.rows {
            txn.put(row).await?;
        }
        for floor in writes.floors {
            txn.put(Row::SealedFloor(floor)).await?;
        }
        for key in writes.refilled {
            txn.delete(&key).await?;
        }
        if let Some(row) = row {
            txn.put(Row::Scope(row.clone())).await?;
        }
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }
}

// A team item the store never got, since it waits whole for approval or its id collides, keeps that hold when a copy that
// does not count is served over it: under another reason its absence from the store would read as a deletion made here.
// One the keys cannot judge yet takes the hold's place, to be read again once they can, so what the device agreed on goes
// but for how old the copy was, and the item comes back as new.
async fn keeps_whole_hold(txn: &mut dyn StateTxn, held: &HeldRow, refused: &[RecordKey]) -> Result<bool, SyncError> {
    if !is_team_data(held.key.scope, &held.key.kind) || held.record.deleted.is_some() {
        return Ok(false);
    }
    let whole = matches!(
        txn.get(&RowKey::Held(held.key.clone())).await?,
        Some(Row::Held(row)) if matches!(row.reason, HeldReason::AwaitingApproval | HeldReason::Collides)
    );
    match held.reason {
        HeldReason::Unreadable => Ok(whole && !refused.contains(&held.key)),
        HeldReason::AwaitingDeviceApproval if whole => {
            txn.delete(&RowKey::Base(held.key.clone())).await?;
            if let Some(floor) = floor(txn, &held.key).await? {
                txn.put(Row::SealedFloor(bare_floor(&floor))).await?;
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

// Each adapter's live records of the page, by who last wrote them and when.
pub(super) fn writers_of(
    adapters: &[Arc<dyn RecordAdapter>],
    records: &[PulledRecord],
) -> HashMap<usize, Vec<PulledWriter>> {
    let mut writers: HashMap<usize, Vec<PulledWriter>> = HashMap::new();
    for record in records.iter().filter(|record| record.deleted.is_none()) {
        let (Some(kind), Some(meta)) = (record.kind.known(), record.service.as_ref()) else {
            continue;
        };
        let Some(index) = adapters.iter().position(|adapter| adapter.kind() == kind) else {
            continue;
        };
        writers.entry(index).or_default().push(PulledWriter {
            record_id: record.record_id.clone(),
            name: meta.updated_by_name.clone(),
            at_ms: meta.updated_at_us / 1_000,
        });
    }
    writers
}

pub(super) async fn tell_writers(
    scope: ScopeName,
    adapters: &[Arc<dyn RecordAdapter>],
    writers: HashMap<usize, Vec<PulledWriter>>,
) -> Result<(), SyncError> {
    for (index, writers) in writers {
        if let Some(adapter) = adapters.get(index) {
            adapter.pulled_writers(scope, writers).await?;
        }
    }
    Ok(())
}
