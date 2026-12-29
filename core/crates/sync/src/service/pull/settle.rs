// How the pulled records settle against their bases and the local copies.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tablepro_records::Kind;
use tablepro_records::move_marker::MoveMarker;
use tablepro_records::record_id::{library_ids_match, parse_envelope_id, uuid_id};
use tablepro_storage::{TeamLibraryEnvelope, TeamLibraryKind};
use uuid::Uuid;

use super::super::library_seal::is_team_data;
use super::super::team_library::{against_deletion, colliding_ids, library_kind};
use super::super::{ServiceSync, begin};
use super::Pull;
use super::commit::{PageWrites, lands_first, tell_writers, writers_of};
use super::waiting::{held, keep_repairs, kept_copy_base};
use crate::adapters::approval::{self, Split};
use crate::adapters::{conflict, local_view, unsettled};
use crate::api::adapter::{LocalChange, LocalRecord, RecordAdapter};
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::state::{
    ApprovalDecision, ApprovalRow, BaseRow, ConflictRow, DeferredRow, DeletedHistoryRow, HeldReason, Row, RowKey,
    RowRange, Standing, Table,
};
use crate::api::transport::{DeletedReason, PulledRecord};
use crate::engine::{Judgement, base_of, last_fields, settle, settle_moved};

#[derive(Debug, Default)]
struct SettleInputs {
    bases: HashMap<RecordKey, BaseRow>,
    conflicts: HashMap<RecordKey, ConflictRow>,
    approvals: HashMap<RecordKey, Vec<ApprovalRow>>,
    // Records the store never got: held whole until the person decides, or while a team's id collides.
    awaiting: HashSet<RecordKey>,
    // The store's copies a refill found while their kind was off, which the kind merges against once it is read.
    deferred: HashMap<RecordKey, PulledRecord>,
    deleted_history: HashSet<String>,
    // What a page a kill cut short was about to agree on.
    landing: HashMap<RecordKey, BaseRow>,
}

// A kill between the stores' write and the page's commit leaves an item in the store that no base names, which would read
// as the person's edit, or takes one out that a base still names, which would read as their deletion. What the page
// meant to agree on stands for the base while the store is as the page left it.
fn landed<'a>(landing: Option<&'a BaseRow>, stored: Option<&serde_json::Value>) -> Option<&'a BaseRow> {
    landing.filter(|base| match stored {
        Some(fields) => base.deleted.is_none() && base.fields.as_ref() == Some(fields),
        None => base.deleted.is_some(),
    })
}

// Every row of a record the provider deleted goes.
fn cleared(rows: &[ApprovalRow]) -> Split {
    Split {
        clear: rows.iter().map(|row| row.field.clone()).collect(),
        ..Split::default()
    }
}

pub(super) struct LocalIndex {
    pub(super) records: HashMap<String, LocalRecord>,
    unreadable: HashSet<String>,
}

impl ServiceSync {
    // The live team library records of this page whose id another live one of their kind has in other case, among the
    // page, the bases and the store. Each is held by id, so neither is applied, sent or listed, the same way the publish
    // plan leaves both out (0052, Team scope; K8t). One that was deleted collides with nothing (0152, Turning it on).
    pub(super) async fn colliding(
        &self,
        scope: ScopeName,
        adapters: &[Arc<dyn RecordAdapter>],
        records: &[PulledRecord],
        locals: &HashMap<usize, LocalIndex>,
    ) -> Result<HashSet<RecordKey>, SyncError> {
        if !matches!(scope, ScopeName::Team(_)) {
            return Ok(HashSet::new());
        }
        let mut ids: Vec<(TeamLibraryKind, String)> = Vec::new();
        for (index, adapter) in adapters.iter().enumerate() {
            let Some(library) = library_kind(adapter.kind()) else {
                continue;
            };
            let served: HashSet<&str> = records
                .iter()
                .filter(|record| record.kind.known() == Some(adapter.kind()))
                .map(|record| record.record_id.as_str())
                .collect();
            let bases = self.bases_in(scope, adapter.kind()).await?;
            ids.extend(
                bases
                    .into_iter()
                    .filter(|base| base.deleted.is_none() && !served.contains(base.key.record_id.as_str()))
                    .map(|base| (library, base.key.record_id)),
            );
            ids.extend(
                locals
                    .get(&index)
                    .into_iter()
                    .flat_map(|local| local.records.keys().cloned())
                    .map(|id| (library, id)),
            );
        }
        let live = || records.iter().filter(|record| record.deleted.is_none());
        ids.extend(live().filter_map(|record| {
            let library = record.kind.known().and_then(library_kind)?;
            Some((library, record.record_id.clone()))
        }));
        let collided = colliding_ids(ids.iter().map(|(kind, id)| (*kind, id.as_str())));
        Ok(live()
            .filter(|record| {
                record
                    .kind
                    .known()
                    .and_then(library_kind)
                    .is_some_and(|library| collided.contains(&(library, record.record_id.to_lowercase())))
            })
            .map(|record| RecordKey::new(scope, record.kind.clone(), record.record_id.clone()))
            .collect())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "everything a pull knows of each record, in one pass"
    )]
    pub(super) async fn settle_all(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        records: Vec<PulledRecord>,
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        self.save_pin(pull, writes).await?;
        if records.is_empty() {
            // A store in refill may still take the floor's copy of a record no copy counted for (0114).
            if !writes.repairs.is_empty() {
                let locals = local_indexes(pull.scope, adapters, &[], &writes.repairs).await?;
                keep_repairs(pull, &locals, writes);
                self.split_repairs(pull, &locals, writes).await?;
            }
            if !writes.store.is_empty() || !writes.repairs.is_empty() {
                self.write_store(pull, adapters, writes).await?;
            }
            return Ok(());
        }
        let keys: Vec<RecordKey> = records
            .iter()
            .map(|record| RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone()))
            .collect();
        let inputs = self.settle_inputs(&keys).await?;
        // By the last copy of each: a snapshot can bring an older one before it.
        let mut lost = HashSet::new();
        for (key, record) in keys.iter().zip(&records) {
            if key.kind.known() != Some(Kind::SecretEnvelope) {
                continue;
            }
            let judgement = pull.judge(Kind::SecretEnvelope, key, inputs.bases.get(key), record);
            if matches!(judgement, Judgement::LocalWins) {
                lost.insert(key.record_id.clone());
            } else {
                lost.remove(&key.record_id);
            }
        }
        self.drop_envelopes_before(pull.scope, &records, &lost).await?;
        // One read of the stores for the page and the floor's copies alike, the one their writes are judged against.
        let locals = local_indexes(pull.scope, adapters, &records, &writes.repairs).await?;
        keep_repairs(pull, &locals, writes);
        self.split_repairs(pull, &locals, writes).await?;
        let writers = writers_of(adapters, &records);
        let collided = self.colliding(pull.scope, adapters, &records, &locals).await?;
        for (key, record) in keys.into_iter().zip(records) {
            if collided.contains(&key) {
                let stored = record
                    .kind
                    .known()
                    .and_then(|kind| adapters.iter().position(|adapter| adapter.kind() == kind))
                    .and_then(|index| locals.get(&index))
                    .is_some_and(|local| local.records.contains_key(&key.record_id));
                // An item the store has keeps the base it merges against once the other spelling is gone.
                if !(stored && inputs.bases.contains_key(&key)) {
                    writes.bases.push(base_of(&key, false, &record));
                }
                let copy = pull.sealed.get(&key).cloned().unwrap_or(record);
                writes.held.push(held(HeldReason::Collides, key, copy));
                continue;
            }
            let adapter = record
                .kind
                .known()
                .and_then(|kind| adapters.iter().position(|adapter| adapter.kind() == kind));
            let (Some(kind), Some(index)) = (record.kind.known(), adapter) else {
                // A kind this build or this device does not sync is held by id and its base kept (0054, Rules).
                writes.bases.push(base_of(&key, false, &record));
                writes.held.push(held(HeldReason::UnknownKind, key, record));
                continue;
            };
            let local = locals.get(&index);
            if local.is_some_and(|local| local.unreadable.contains(&key.record_id)) {
                if let Some(sealed) = pull.sealed.get(&key).filter(|_| is_team_data(pull.scope, &key.kind)) {
                    writes.held.push(held(HeldReason::AwaitingStore, key, sealed.clone()));
                    continue;
                }
                // The keys took a live envelope before it came here, so only its store waits, and each pull offers it
                // again.
                let reason = if kind == Kind::SecretEnvelope && record.deleted.is_none() {
                    HeldReason::AwaitingStore
                } else {
                    HeldReason::Unreadable
                };
                writes.held.push(held(reason, key, record));
                continue;
            }
            // Arriving from iCloud, the record's first meet with the service is against the copy both providers last
            // shared: the move marker's, else this device's CloudKit base (0054, Moving between providers). Once a base
            // is committed, a later pull in the same move merges against it as any pull does.
            let stored_base = inputs.bases.get(&key);
            let arrival = pull.arrival.as_deref().filter(|_| stored_base.is_none());
            let moved = arrival.and_then(|arrival| arrival.icloud_base(&key));
            let marker = arrival.and_then(|arrival| arrival.marker(&key));
            let stored = local.and_then(|local| local.records.get(&key.record_id));
            let landed = landed(inputs.landing.get(&key), stored.map(|stored| &stored.fields));
            let mut base = landed.or(stored_base).or(moved.as_ref());
            let mut judgement = pull.judge(kind, &key, base, &record);
            // A sealed copy merges against the floor's copy, and the floor, not the epoch's cut, decides what counts.
            if let Some(floor) = pull.sealed_settle.get(&key) {
                if let Some(ancestor) = floor.as_ref().filter(|_| landed.is_none()) {
                    base = Some(ancestor);
                }
                if judgement == Judgement::LocalWins {
                    judgement = Judgement::Merge;
                }
            }
            // A copy a refill kept while the kind was off stands for the store the restore left: once the kind is on,
            // its refill merges against that copy, so what was edited since goes up (0066, `deferred`).
            let kept_copy = inputs
                .deferred
                .get(&key)
                .is_some_and(|deferred| deferred.fields.is_some());
            let on = pull.categories.syncs_record(kind, &key.record_id);
            if judgement == Judgement::PullWins && kept_copy && on {
                judgement = Judgement::Merge;
            }
            // An open conflict waits for the person in a personal record too, whatever pass brings it (0104).
            if judgement == Judgement::Merge && inputs.conflicts.contains_key(&key) {
                judgement = Judgement::Contest;
            }
            if !on {
                Self::while_off(&key, kind, judgement, base, stored, &record, writes);
                continue;
            }
            // A copy this device keeps to itself takes nothing a pull brings, a deletion included, as on iCloud (0054,
            // Rules for both providers).
            if stored.is_some_and(|stored| stored.standing == Standing::LocalOnly) {
                continue;
            }
            if kind == Kind::HistoryEntry && !self.history_taken(&inputs, base, &record, writes) {
                continue;
            }
            // A store restored while its kind was off merges against the copy the restore left, so what was edited
            // since goes up and the rest takes the server's copy (0054, Store identity).
            let refill = inputs.deferred.get(&key).map(|deferred| {
                writes.undeferred.push(key.clone());
                kept_copy_base(&key, deferred)
            });
            // Under no tag, so the copy that landed settles when it is served again, with the conflict it ended.
            let landed = landed.map(|landed| BaseRow {
                tag: ChangeTag::Service(String::new()),
                ..landed.clone()
            });
            let base = match (&refill, judgement) {
                (Some(refill), Judgement::Merge | Judgement::Contest) => refill.as_ref(),
                _ => landed.as_ref().or(base),
            };
            self.settle_one(
                pull, &inputs, key, kind, index, judgement, base, stored, record, marker, writes,
            );
        }
        // A sealed copy's floor moves with the base its settle wrote, and not for a copy the device kept off.
        for base in &writes.bases {
            if let Some(floor) = pull.sealed_floors.remove(&base.key) {
                writes.floors.push(floor);
            }
        }
        self.keep_envelopes_against_deletion(pull.scope, writes).await?;
        self.keep_envelopes_coming_back(pull.scope, writes).await?;
        // A conflict is kept before the store takes the server's side of it, so a crash between the two never loses
        // the device's side (0044, Conflict rules).
        let landing = writes.landing();
        if !writes.conflicts.is_empty() || !landing.is_empty() {
            self.check_stop()?;
            let mut txn = begin(&self.state).await?;
            for row in landing {
                txn.put(row).await?;
            }
            for conflict in &writes.conflicts {
                txn.put(Row::Conflict(conflict.clone())).await?;
            }
            self.check_stop()?;
            txn.commit().await?;
        }
        self.write_store(pull, adapters, writes).await?;
        tell_writers(pull.scope, adapters, writers).await
    }

    // A floor's copy goes to a store in refill as a served one does: what the person has not approved keeps the store's
    // value, and an item the store lacks waits whole.
    async fn split_repairs(
        &self,
        pull: &Pull,
        locals: &HashMap<usize, LocalIndex>,
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        if !matches!(pull.scope, ScopeName::Team(_)) || writes.repairs.is_empty() {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        for (index, record, change) in std::mem::take(&mut writes.repairs) {
            let key = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
            let rows = approval::rows_of(txn.as_mut(), &key).await?;
            let (LocalChange::Put { fields, record_id }, Some(kind)) = (&change, key.kind.known()) else {
                writes.approvals.push((key, cleared(&rows)));
                writes.repairs.push((index, record, change));
                continue;
            };
            let local = locals.get(&index);
            // The store cannot say what it holds, so nothing lands on it, and the next pull offers the copy again.
            if local.is_some_and(|local| local.unreadable.contains(record_id)) {
                writes.held.push(held(HeldReason::RefusedInRefill, key, record));
                continue;
            }
            let stored = local
                .and_then(|local| local.records.get(record_id))
                .map(|stored| &stored.fields);
            let mut split = approval::split(kind, &key, stored, fields, &rows);
            unsettled::settle(kind, &mut split.fields, fields);
            if split.hold {
                let waits = PulledRecord {
                    fields: Some(fields.clone()),
                    deleted: None,
                    ..record
                };
                writes.held.push(held(HeldReason::AwaitingApproval, key.clone(), waits));
            } else {
                let landing = LocalChange::Put {
                    record_id: record_id.clone(),
                    fields: split.fields.clone(),
                };
                writes.repairs.push((index, record, landing));
            }
            writes.approvals.push((key, split));
        }
        Ok(())
    }

    // A pulled deletion of the envelopes of a team connection this device keeps against a teammate's deletion: the store
    // lets them go as the team did, and the team's copies wait in the Team Library's own record for Keep Mine to send
    // back, and to tell an envelope that only seals one of them again from one the person set.
    // A connection a publish names may be asked about next, so its copies wait too. One deleted before the connection was
    // a clear, which Keep Mine does not undo.
    // Only the store's copies go up, so a teammate's later copy is never overwritten by one this device kept (0085).
    async fn keep_envelopes_against_deletion(&self, scope: ScopeName, writes: &PageWrites) -> Result<(), SyncError> {
        let deleted: Vec<&BaseRow> = writes
            .bases
            .iter()
            .filter(|base| {
                base.key.kind.known() == Some(Kind::SecretEnvelope) && base.deleted == Some(DeletedReason::User)
            })
            .collect();
        // The team's envelopes of a connection whose deletion came without theirs, as when the remover's app died.
        let removed: Vec<&str> = writes
            .bases
            .iter()
            .filter(|base| {
                base.key.kind.known() == Some(Kind::LibraryConnection) && base.deleted == Some(DeletedReason::User)
            })
            .map(|base| base.key.record_id.as_str())
            .collect();
        if !matches!(scope, ScopeName::Team(_))
            || (deleted.is_empty() && removed.is_empty())
            || !self.has_team_library()
        {
            return Ok(());
        }
        let connections = RowRange::ScopeKind(Table::Conflicts, scope, KindName::of(Kind::LibraryConnection));
        let mut open: HashMap<RecordKey, ConflictRow> = HashMap::new();
        for row in begin(&self.state).await?.scan(&connections).await? {
            if let Row::Conflict(row) = row {
                open.insert(row.key.clone(), row);
            }
        }
        for key in &writes.resolved {
            open.remove(key);
        }
        for row in &writes.conflicts {
            open.insert(row.key.clone(), row.clone());
        }
        let publishing = self.in_publish(scope);
        let contested: Vec<&str> = open
            .values()
            .filter(|row| row.key.kind == KindName::of(Kind::LibraryConnection) && against_deletion(row))
            .map(|row| row.key.record_id.as_str())
            .chain(publishing.iter().map(String::as_str))
            .collect();
        let connections = self.team_connections(scope).await?;
        let stored = self.bases_in(scope, Kind::LibraryConnection).await?;
        let base_of_connection = |id: &str| {
            let named = |base: &&BaseRow| {
                base.key.kind.known() == Some(Kind::LibraryConnection) && library_ids_match(&base.key.record_id, id)
            };
            writes
                .bases
                .iter()
                .rev()
                .find(named)
                .or_else(|| stored.iter().find(named))
        };
        let cleared = |connection: &str, at: Option<u64>| {
            base_of_connection(connection).is_some_and(|base| base.deleted.is_none() || base.revision > at)
        };
        let before = self.bases_in(scope, Kind::SecretEnvelope).await?;
        let here = self.team_envelopes(scope).await?;
        let left = before
            .iter()
            .filter(|base| base.deleted.is_none() && !deleted.iter().any(|gone| gone.key == base.key));
        let kept: Vec<TeamLibraryEnvelope> = deleted
            .iter()
            .copied()
            .chain(left)
            .filter(|base| {
                parse_envelope_id(&base.key.record_id).is_some_and(|(parent, connection, _)| {
                    let named = |ids: &[&str]| ids.iter().any(|id| library_ids_match(id, connection));
                    parent == Kind::LibraryConnection
                        && (named(&contested) || connections.comes_back(connection))
                        && if base.deleted.is_some() {
                            !cleared(connection, base.revision)
                        } else {
                            named(&removed)
                        }
                })
            })
            .filter_map(|base| {
                here.iter().find(|held| held.id == base.key.record_id)?;
                // With none of the team's here, the store's is the person's own, which gives way to no later one.
                let held = before.iter().find(|held| held.key == base.key)?;
                let mut pulled = writes.bases.iter().rev();
                let newer = pulled.find(|pulled| pulled.key == base.key && pulled.deleted.is_none());
                if newer.is_none() && from_before_a_return(held, base, &stored, writes) {
                    return None;
                }
                let theirs = newer.unwrap_or(held).fields.clone()?;
                Some(TeamLibraryEnvelope {
                    id: base.key.record_id.clone(),
                    fields: theirs,
                })
            })
            .collect();
        self.keep_against_deletion(scope, kept).await
    }

    // A connection the person keeps over the team's deletion may not have gone up yet, and its envelopes go up after it: a
    // pulled deletion of one leaves the store's copy, the only one left (0152, Writing).
    async fn keep_envelopes_coming_back(&self, scope: ScopeName, writes: &mut PageWrites) -> Result<(), SyncError> {
        let deletes = |(_, record, change): &(usize, PulledRecord, LocalChange)| {
            record.kind.known() == Some(Kind::SecretEnvelope) && matches!(change, LocalChange::Delete { .. })
        };
        if !matches!(scope, ScopeName::Team(_)) || !writes.store.iter().any(deletes) {
            return Ok(());
        }
        let connections = self.team_connections(scope).await?;
        writes
            .store
            .retain(|entry| !(deletes(entry) && connections.brings_envelope_back(&entry.1.record_id)));
        Ok(())
    }

    // What a kind turned off takes from a refill without touching its store: a base the restore lost, which the
    // device's copy goes up on once the kind is on, and, from a store that was restored, the copy the restore left,
    // which the kind merges against once it is read again. Anything else is read again when the kind is turned on.
    fn while_off(
        key: &RecordKey,
        kind: Kind,
        judgement: Judgement,
        base: Option<&BaseRow>,
        stored: Option<&LocalRecord>,
        record: &PulledRecord,
        writes: &mut PageWrites,
    ) {
        match judgement {
            Judgement::LocalWins => {
                writes
                    .bases
                    .extend(settle(key, kind, judgement, base, None, record).base);
            }
            Judgement::PullWins => writes.deferred.push(DeferredRow {
                key: key.clone(),
                record: PulledRecord {
                    fields: stored.map(|stored| stored.fields.clone()),
                    fields_json: None,
                    deleted: None,
                    service: None,
                    ..record.clone()
                },
            }),
            Judgement::Merge | Judgement::Contest => {}
        }
    }

    #[expect(clippy::too_many_arguments, reason = "one record with everything a pull knows of it")]
    fn settle_one(
        &self,
        pull: &Pull,
        inputs: &SettleInputs,
        key: RecordKey,
        kind: Kind,
        index: usize,
        judgement: Judgement,
        base: Option<&BaseRow>,
        stored: Option<&LocalRecord>,
        record: PulledRecord,
        marker: Option<MoveMarker>,
        writes: &mut PageWrites,
    ) {
        let rows = inputs.approvals.get(&key).map_or(&[][..], Vec::as_slice);
        let open = inputs.conflicts.get(&key);
        let awaiting = stored.is_none() && inputs.awaiting.contains(&key);
        let (base_view, mine) = sides_of(open, base, stored, awaiting);
        // The merge reads the device's side as it would go up: with what the store cannot hold, and with what waits
        // for the person or was refused at the base's value while the store keeps the value the row held back, except
        // the members an open conflict holds the device's own values of. A record the store lacks holds nothing back.
        let contested: Vec<String> = open.map(conflict::contested).unwrap_or_default();
        let under_contest = |field: &str| conflict::contests(&contested, field);
        let held_members: BTreeSet<String> = rows
            .iter()
            .filter(|row| stored.is_some_and(|stored| approval::holds_back(row, Some(&stored.fields))))
            .filter(|row| !under_contest(&row.field))
            .map(|row| row.field.clone())
            .collect();
        let mine_side = mine.as_ref().map(|mine| mine.fields.clone());
        let base_fields = live_fields(base_view.as_ref());
        let mine = mine.map(|mine| LocalRecord {
            fields: local_view(kind, pull.scope, &mine.fields, base_fields, &held_members),
            ..mine
        });
        let arrival = pull.arrival.as_deref();
        // A deletion meets the marker only when made on iCloud (0054, Deletions made on a device still on iCloud).
        let meets = stored.is_some() || (!awaiting && arrival.is_some_and(|arrival| arrival.deleted_on_icloud(&key)));
        // With no zone listing, this device's own CloudKit copy stands in when the marker names another (0104).
        let own_base = |marker: &MoveMarker| arrival.is_some_and(|arrival| arrival.meets_own_base(&key, marker));
        let stored_side = stored.and(mine.as_ref());
        let apart = marker.is_none()
            && judgement == Judgement::Merge
            && written_apart(kind, base_view.as_ref(), stored_side, &record);
        let judgement = if apart { Judgement::PullWins } else { judgement };
        let mut settled = match marker {
            Some(marker) if meets && own_base(&marker) => {
                settle(&key, kind, Judgement::Merge, base_view.as_ref(), stored_side, &record)
            }
            Some(marker) if meets => settle_moved(&key, kind, &marker, stored_side, &record),
            Some(_) => settle(&key, kind, judgement, None, None, &record),
            None => settle(&key, kind, judgement, base_view.as_ref(), mine.as_ref(), &record),
        };
        // The row keeps the device's own values in the members it contests, never the merge's view of them, so Keep
        // Mine writes nothing the device did not hold; the members the merge did not contest stay as the merge read
        // them, so a value that waits or was refused is never taken for the device's edit. Against a deletion the
        // device keeps its own copy whole.
        if let Some(conflict) = settled.conflict.as_mut() {
            conflict.mine = conflict_side(conflict, mine_side.as_ref());
        }
        let undecided: BTreeSet<String> = rows
            .iter()
            .filter(|row| row.decision != ApprovalDecision::Approved)
            .map(|row| row.field.clone())
            .collect();
        let stored_view = match stored {
            Some(stored) => Some(unsettled::approval_view(
                kind,
                &stored.fields,
                base_fields,
                settled.kept.as_ref(),
                &undecided,
            )),
            // A question the team's copy ends goes in as the device's own side with it, not held as the team's alone.
            None if settled.conflict.is_none() => mine_side,
            None => None,
        };
        let stored_fields = stored_view.as_ref();
        let left_open = conflict::left_open(settled.conflict.as_ref());
        match (&settled.kept, &settled.store) {
            (Some(fields), _) => {
                let mut split = approval::split_under(kind, &key, stored_fields, fields, rows, &left_open);
                approval::taken(&mut split, rows, stored_fields, record.fields.as_ref());
                if let Some(server) = record.fields.as_ref() {
                    unsettled::settle(kind, &mut split.fields, server);
                }
                if split.hold {
                    writes
                        .held
                        .push(held(HeldReason::AwaitingApproval, key.clone(), record.clone()));
                } else if stored.is_none() || stored_fields != Some(&split.fields) {
                    writes.store.push((
                        index,
                        record.clone(),
                        LocalChange::Put {
                            record_id: key.record_id.clone(),
                            fields: split.fields.clone(),
                        },
                    ));
                }
                writes.approvals.push((key.clone(), split));
            }
            (None, Some(change @ LocalChange::Delete { .. })) => {
                writes.approvals.push((key.clone(), cleared(rows)));
                writes.store.push((index, record.clone(), change.clone()));
            }
            // A tombstone of a record the store does not hold leaves nothing to decide; one the store keeps, as against
            // a policy or a contested deletion, keeps what waits.
            (None, _) if record.deleted.is_some() && stored.is_none() => {
                writes.approvals.push((key.clone(), cleared(rows)));
            }
            (None, _) => writes.approvals.push((
                key.clone(),
                approval::taken_alone(rows, stored_fields, record.fields.as_ref()),
            )),
        }
        let beside = stored.filter(|_| apart).map(under_a_new_id);
        writes.store.extend(beside.map(|copy| (index, record.clone(), copy)));
        if open.is_some() && settled.base.is_some() && settled.conflict.is_none() {
            writes.resolved.push(key.clone());
        }
        writes.bases.extend(with_last_fields(kind, settled.base, base));
        writes.conflicts.extend(settled.conflict);
        writes.unheld.push(key);
    }

    // A `user` tombstone of a history entry is final: a device refuses its id when it comes back, whatever the server
    // serves (0051, Tombstones), and keeps the ids it saw deleted (0054, `deleted_history`).
    fn history_taken(
        &self,
        inputs: &SettleInputs,
        base: Option<&BaseRow>,
        record: &PulledRecord,
        writes: &mut PageWrites,
    ) -> bool {
        match record.deleted {
            Some(DeletedReason::User) => {
                writes.rows.push(Row::DeletedHistory(DeletedHistoryRow {
                    record_id: record.record_id.clone(),
                }));
                true
            }
            Some(DeletedReason::Policy) => true,
            None => {
                let deleted = base.is_some_and(|base| base.deleted == Some(DeletedReason::User))
                    || inputs.deleted_history.contains(&record.record_id);
                if deleted {
                    tracing::debug!("a history entry came back after its deletion; it stays deleted");
                }
                !deleted
            }
        }
    }

    async fn settle_inputs(&self, keys: &[RecordKey]) -> Result<SettleInputs, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut inputs = SettleInputs::default();
        let mut scanned: HashSet<(ScopeName, KindName)> = HashSet::new();
        for key in keys {
            if let Some(Row::Base(base)) = txn.get(&RowKey::Base(key.clone())).await? {
                inputs.bases.insert(key.clone(), base);
            }
            if lands_first(key)
                && let Some(Row::PendingBase(base)) = txn.get(&RowKey::PendingBase(key.clone())).await?
            {
                inputs.landing.insert(key.clone(), base);
            }
            if let Some(Row::Conflict(row)) = txn.get(&RowKey::Conflict(key.clone())).await? {
                inputs.conflicts.insert(key.clone(), row);
            }
            if let Some(Row::Held(row)) = txn.get(&RowKey::Held(key.clone())).await?
                && (row.reason == HeldReason::AwaitingApproval
                    || (row.reason == HeldReason::Collides && is_team_data(key.scope, &key.kind)))
            {
                inputs.awaiting.insert(key.clone());
            }
            if let Some(Row::Deferred(row)) = txn.get(&RowKey::Deferred(key.clone())).await? {
                inputs.deferred.insert(key.clone(), row.record);
            }
            if key.kind.known() == Some(Kind::HistoryEntry)
                && txn.get(&RowKey::DeletedHistory(key.record_id.clone())).await?.is_some()
            {
                inputs.deleted_history.insert(key.record_id.clone());
            }
            if scanned.insert((key.scope, key.kind.clone())) {
                for row in txn
                    .scan(&RowRange::ScopeKind(Table::Approvals, key.scope, key.kind.clone()))
                    .await?
                {
                    if let Row::Approval(row) = row {
                        inputs.approvals.entry(row.key.clone()).or_default().push(row);
                    }
                }
            }
        }
        Ok(inputs)
    }
}

// Whether this device's copy of an envelope is from before a removal whose connection came back and went again with
// nothing of it pulled here: `base` is what the page makes of the copy. The one the team had last is not known then.
fn from_before_a_return(held: &BaseRow, base: &BaseRow, stored: &[BaseRow], writes: &PageWrites) -> bool {
    let Some((_, connection, _)) = parse_envelope_id(&held.key.record_id) else {
        return false;
    };
    let Some(removed) = stored.iter().find(|stored| {
        stored.deleted == Some(DeletedReason::User) && library_ids_match(&stored.key.record_id, connection)
    }) else {
        return false;
    };
    if base.deleted.is_some() {
        let versions = held.version.zip(base.version);
        return held.epoch == base.epoch && versions.is_some_and(|(held, gone)| gone > held + 1);
    }
    writes.bases.iter().any(|base| {
        base.key.kind.known() == Some(Kind::LibraryConnection)
            && library_ids_match(&base.key.record_id, connection)
            && base.deleted.is_some()
            && base.epoch == removed.epoch
            && base.revision > removed.revision
    })
}

fn conflict_side(conflict: &ConflictRow, mine: Option<&serde_json::Value>) -> Option<serde_json::Value> {
    if conflict.theirs.is_none() {
        return mine.cloned();
    }
    let names = conflict::contested(conflict);
    let view = conflict.mine.as_ref()?;
    Some(conflict::overlay(view, mine, &names))
}

fn under_a_new_id(stored: &LocalRecord) -> LocalChange {
    LocalChange::Put {
        record_id: uuid_id(Uuid::new_v4()),
        fields: stored.fields.clone(),
    }
}

// A saved query put back over its deletion by someone, and put back or edited on another device meanwhile: with no copy both
// sides had, nothing says which text is newer, so this device's stays beside the server's under a new id (0157).
fn written_apart(kind: Kind, base: Option<&BaseRow>, mine: Option<&LocalRecord>, theirs: &PulledRecord) -> bool {
    let (Kind::SavedQuery, None, Some(mine), Some(theirs)) = (kind, theirs.deleted, mine, &theirs.fields) else {
        return false;
    };
    base.is_some_and(|base| base.deleted == Some(DeletedReason::User))
        && ["name", "query", "keyword", "connection_id"]
            .iter()
            .any(|member| mine.fields.get(member) != theirs.get(member))
}

fn live_fields(base: Option<&BaseRow>) -> Option<&serde_json::Value> {
    base.filter(|base| base.deleted.is_none())
        .and_then(|base| base.fields.as_ref())
}

fn with_last_fields(kind: Kind, next: Option<BaseRow>, base: Option<&BaseRow>) -> Option<BaseRow> {
    next.map(|next| match next.deleted {
        Some(_) => BaseRow {
            fields: last_fields(kind, base),
            ..next
        },
        None => next,
    })
}

// A record held whole until the person decides is new to the device: a later copy merges as a create, never against a base
// the store does not hold. A team's open conflict still has the device's side of it.
fn sides_of(
    open: Option<&ConflictRow>,
    base: Option<&BaseRow>,
    stored: Option<&LocalRecord>,
    awaiting: bool,
) -> (Option<BaseRow>, Option<LocalRecord>) {
    match open {
        // Under no tag, so the copy that waits is held again when a refill serves it once more.
        Some(row) if awaiting && matches!(row.key.scope, ScopeName::Team(_)) => {
            let (base, mine) = conflict::sides(row, base, stored);
            let untagged = |base| BaseRow {
                tag: ChangeTag::Service(String::new()),
                ..base
            };
            (base.map(untagged), mine)
        }
        _ if awaiting => (None, None),
        Some(row) => conflict::sides(row, base, stored),
        None => (base.cloned(), stored.cloned()),
    }
}

// What each store holds of the page's records. A team library kind reads every id, which a collision is judged
// against; the others read the page's ids only, so a history snapshot reads each entry once, not the whole history on
// every page (0105).
pub(super) async fn local_indexes(
    scope: ScopeName,
    adapters: &[Arc<dyn RecordAdapter>],
    records: &[PulledRecord],
    repairs: &[(usize, PulledRecord, LocalChange)],
) -> Result<HashMap<usize, LocalIndex>, SyncError> {
    let mut ids: HashMap<Kind, HashSet<String>> = HashMap::new();
    for record in records.iter().chain(repairs.iter().map(|(_, record, _)| record)) {
        if let Some(kind) = record.kind.known() {
            ids.entry(kind).or_default().insert(record.record_id.clone());
        }
    }
    let mut indexes = HashMap::new();
    for (index, adapter) in adapters.iter().enumerate() {
        let Some(named) = ids.get(&adapter.kind()) else {
            continue;
        };
        let local = match library_kind(adapter.kind()) {
            Some(_) => adapter.records(scope).await?,
            None => adapter.records_named(scope, named).await?,
        };
        indexes.insert(
            index,
            LocalIndex {
                records: local
                    .records
                    .into_iter()
                    .map(|record| (record.record_id.clone(), record))
                    .collect(),
                unreadable: local.unreadable.into_iter().collect(),
            },
        );
    }
    Ok(indexes)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "record fields in a test are written with json!; their key order means nothing here"
)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::api::ids::KindName;

    #[test]
    fn only_a_query_someone_deleted_is_written_apart() {
        let id = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff".to_owned();
        let named = |sql: &str| json!({"name": "Revenue", "query": sql});
        let theirs = PulledRecord {
            kind: KindName::of(Kind::SavedQuery),
            record_id: id.clone(),
            tag: ChangeTag::Service("3".to_owned()),
            fields: Some(named("select 'theirs'")),
            fields_json: None,
            deleted: None,
            service: None,
        };
        let mine = LocalRecord {
            record_id: id.clone(),
            fields: named("select 'mine'"),
            standing: crate::api::state::Standing::Syncs,
        };
        let base = |deleted| BaseRow {
            key: RecordKey::new(ScopeName::Personal, Kind::SavedQuery, id.clone()),
            tag: ChangeTag::Service("2".to_owned()),
            version: None,
            revision: None,
            epoch: None,
            deleted,
            fields: None,
            created_ms: None,
        };
        let apart = |deleted| written_apart(Kind::SavedQuery, Some(&base(deleted)), Some(&mine), &theirs);

        assert!(apart(Some(DeletedReason::User)));
        assert!(!apart(Some(DeletedReason::Policy)));
        assert!(!apart(None));
    }
}
