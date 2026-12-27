// A pull's sealed personal records (0114, Reading): each opened under PK at its own version, judged against the floor,
// and settled under its local id when it counts. A copy that does not open waits or is held under its wire id; one that
// does not count leaves the device's own copy, which goes back up when the device vouches for it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_keys::encoding::Version;
use tablepro_records::move_marker;
use tablepro_records::schema::readable;

use super::super::library_seal::{is_sealed_body, is_team_data};
use super::super::sealed::{self, Place, Verdict, kept_base, plain_record, store_fields};
use super::super::{ServiceSync, begin};
use super::{PageWrites, Pull, held};
use crate::api::adapter::{LocalChange, RecordAdapter};
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody, RecordToOpen};
use crate::api::state::{BaseRow, FloorCopy, HeldReason, Row, RowKey, SealedFloorRow, StateTxn};
use crate::api::transport::{DeletedReason, PulledRecord};

// What the keys made of one copy of the batch.
pub(super) enum Opening {
    Opened(OpenedRecord),
    Unreadable,
    Waits,
}

impl ServiceSync {
    pub(super) async fn take_sealed(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        batch: Vec<(PulledRecord, Place)>,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        if batch.is_empty() {
            return Ok(());
        }
        if let ScopeName::Team(team) = pull.scope {
            return self.take_team(pull, adapters, team, batch, writes, to_settle).await;
        }
        let Some(sealing) = pull.sealing.clone() else {
            return Ok(());
        };
        self.check_stop()?;
        let (openings, mut newest) = self.open_batch(pull, &batch).await?;
        // A `user` tombstone is judged by the newest key version too, read before the state is.
        let tombstone = batch
            .iter()
            .any(|(record, _)| record.deleted == Some(DeletedReason::User));
        if newest.is_none() && tombstone && pull.can_open {
            newest = self.newest_personal().await?;
        }
        let mut txn = begin(&self.state).await?;
        for ((record, place), opening) in batch.into_iter().zip(openings) {
            let wire = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
            if record.deleted.is_some() {
                self.sealed_tombstone(pull, adapters, txn.as_mut(), newest, record, writes, to_settle)
                    .await?;
                continue;
            }
            let opened = match opening {
                Opening::Opened(opened) => opened,
                Opening::Waits => {
                    self.not_opened(pull, txn.as_mut(), &record).await?;
                    pull.new_waits = true;
                    writes.held.push(held(HeldReason::AwaitingDeviceApproval, wire, record));
                    continue;
                }
                Opening::Unreadable => {
                    // A body moved, forged or not sealed lands nothing, and the store keeps its value. The person's
                    // next change goes up on the served tag, and a store in refill takes the floor's copy (0114, A store
                    // in refill).
                    if let Some((local, copy)) = self.not_opened(pull, txn.as_mut(), &record).await? {
                        if copy.is_some() {
                            writes.bases.push(kept_base(&local, &record, copy.as_ref(), false));
                        }
                        if refills(pull, &local) {
                            floor_to_store(pull, adapters, &local, copy.as_ref(), &record, writes);
                        }
                    }
                    writes.held.push(held(HeldReason::Unreadable, wire, record));
                    continue;
                }
            };
            let Some(newest) = newest else {
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, wire, record));
                continue;
            };
            self.take_opened(
                pull,
                adapters,
                txn.as_mut(),
                &sealing,
                (newest, place),
                record,
                opened,
                writes,
                to_settle,
            )
            .await?;
        }
        Ok(())
    }

    // The record a copy that did not open names, by the wire ids this device computed or opened, which the pull saw, so a
    // snapshot keeps its base; with its floor's copy.
    async fn not_opened(
        &self,
        pull: &mut Pull,
        txn: &mut dyn StateTxn,
        record: &PulledRecord,
    ) -> Result<Option<(RecordKey, Option<FloorCopy>)>, SyncError> {
        let Some(id) = sealed::local_of(txn, &record.record_id).await? else {
            return Ok(None);
        };
        if id.kind != record.kind {
            return Ok(None);
        }
        let local = RecordKey::new(pull.scope, record.kind.clone(), id.local_id);
        pull.seen
            .insert((local.kind.as_str().to_owned(), local.record_id.clone()));
        let copy = sealed::floor(txn, &local).await?.and_then(|floor| floor.copy);
        Ok(Some((local, copy)))
    }

    // One call for the batch's live copies; a device that cannot open yet holds them all until it can.
    pub(super) async fn open_batch(
        &self,
        pull: &Pull,
        batch: &[(PulledRecord, Place)],
    ) -> Result<(Vec<Opening>, Option<Version>), SyncError> {
        let mut asked = Vec::new();
        let mut at = Vec::new();
        for (index, (record, _)) in batch.iter().enumerate() {
            if record.deleted.is_none()
                && let Some(fields) = &record.fields
                && (!is_team_data(pull.scope, &record.kind) || is_sealed_body(fields))
            {
                asked.push(RecordToOpen {
                    kind: record.kind.clone(),
                    wire_id: record.record_id.clone(),
                    fields: fields.clone(),
                });
                at.push(index);
            }
        }
        let mut openings: Vec<Opening> = batch.iter().map(|_| Opening::Unreadable).collect();
        if !pull.can_open {
            for index in at {
                openings[index] = Opening::Waits;
            }
            return Ok((openings, None));
        }
        let opened = match pull.scope {
            ScopeName::Team(_) if asked.is_empty() => return Ok((openings, None)),
            ScopeName::Team(team) => self.keys.open_team_records(team, asked).await,
            ScopeName::Personal | ScopeName::History => self.keys.open_personal_records(asked).await,
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(
                error @ (SyncError::NotAllowed { .. } | SyncError::Locked { .. } | SyncError::Unimplemented { .. }),
            ) => {
                tracing::debug!(code = error.code(), "sealed records wait until the keys can open them");
                for index in at {
                    openings[index] = Opening::Waits;
                }
                return Ok((openings, None));
            }
            Err(error) => return Err(error),
        };
        if opened.records.len() != at.len() {
            return Err(SyncError::Malformed { what: "opened records" });
        }
        for (index, result) in at.into_iter().zip(opened.records) {
            openings[index] = match result {
                Ok(record) => Opening::Opened(record),
                Err(SyncError::Keys(error)) => {
                    tracing::debug!(code = error.code(), "a sealed record does not open");
                    Opening::Unreadable
                }
                Err(SyncError::NotAllowed { .. } | SyncError::Locked { .. }) => Opening::Waits,
                Err(error) => return Err(error),
            };
        }
        Ok((openings, Some(opened.newest)))
    }

    #[expect(clippy::too_many_arguments, reason = "one copy with everything a pull knows of it")]
    async fn take_opened(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        txn: &mut dyn StateTxn,
        sealing: &sealed::Sealing,
        (newest, place): (Version, Place),
        record: PulledRecord,
        opened: OpenedRecord,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        let wire = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
        let local = RecordKey::new(pull.scope, record.kind.clone(), opened.local_id.clone());
        pull.seen
            .insert((local.kind.as_str().to_owned(), local.record_id.clone()));
        writes.unheld.push(wire.clone());
        let id_row = sealing.id_row(&local, &record.record_id);
        if sealed::local_of(txn, &record.record_id).await?.as_ref() != Some(&id_row) {
            writes.rows.push(Row::SealedId(id_row));
        }
        // A copy without what a store needs to hold it is one this build cannot read (0054, Rules for both providers).
        let floor = sealed::floor(txn, &local).await?;
        let copy = floor.as_ref().and_then(|floor| floor.copy.clone());
        if let (Some(kind), RecordBody::Fields(fields)) = (record.kind.known(), &opened.body)
            && !readable(kind, &local.record_id, &store_fields(fields))
        {
            // A store in refill still takes the floor's copy, so no restored value goes up as an edit.
            if refills(pull, &local) {
                floor_to_store(pull, adapters, &local, copy.as_ref(), &record, writes);
            }
            writes.held.push(held(HeldReason::Unreadable, wire, record));
            return Ok(());
        }
        let stored_base = match txn.get(&RowKey::Base(local.clone())).await? {
            Some(Row::Base(base)) => Some(base),
            _ => None,
        };
        let refill = refills(pull, &local);
        let plain = plain_record(&record, &local.record_id, &opened.body);
        match sealed::judge(&opened, floor.as_ref(), newest, place) {
            Verdict::Take { floor: next } => {
                if let (RecordBody::Fields(fields), Some(arrival)) = (&opened.body, &pull.arrival)
                    && let Some(marker) = move_marker::strip(&mut fields.clone())
                {
                    arrival.marked(&local, marker);
                }
                // A write in flight above the copy taken still waits for its answer.
                let sent = floor
                    .as_ref()
                    .and_then(|floor| floor.sent)
                    .filter(|sent| (sent.kv, sent.rv) > (next.kv, next.rv));
                pull.sealed_floors.insert(
                    local.clone(),
                    SealedFloorRow {
                        key: local.clone(),
                        copy: Some(next),
                        sent,
                    },
                );
                self.settle_sealed(
                    pull,
                    &local,
                    copy.as_ref(),
                    stored_base.as_ref(),
                    record,
                    plain,
                    to_settle,
                );
            }
            // The floor's copy again settles as any copy served again, against itself: a store in refill takes it, and
            // what waits for the person reads it; the floor stays.
            Verdict::Same => {
                self.settle_sealed(
                    pull,
                    &local,
                    copy.as_ref(),
                    stored_base.as_ref(),
                    record,
                    plain,
                    to_settle,
                );
            }
            Verdict::Keep { hold, write_back } => {
                tracing::debug!(hold, write_back, "a sealed copy does not count");
                writes.bases.push(kept_base(&local, &record, copy.as_ref(), write_back));
                if refill {
                    floor_to_store(pull, adapters, &local, copy.as_ref(), &record, writes);
                }
                if hold {
                    writes.held.push(held(HeldReason::Unreadable, wire, record));
                }
            }
        }
        Ok(())
    }

    // The copy settles as any pulled copy under its local id, against the floor's copy as the common one.
    #[expect(clippy::too_many_arguments, reason = "one copy with everything a pull knows of it")]
    fn settle_sealed(
        &self,
        pull: &mut Pull,
        local: &RecordKey,
        copy: Option<&FloorCopy>,
        stored_base: Option<&BaseRow>,
        served: PulledRecord,
        plain: PulledRecord,
        to_settle: &mut Vec<PulledRecord>,
    ) {
        let ancestor = copy.map(|copy| sealed::ancestor(local, copy, stored_base.map(|base| &base.tag)));
        pull.sealed_settle.insert(local.clone(), ancestor);
        // A store that refuses the copy holds it sealed.
        pull.sealed.insert(local.clone(), served);
        to_settle.push(plain);
    }

    // A tombstone names only a wire id. A `policy` one keeps the device's copy as 0051 has it; a `user` one, which no
    // honest server writes, deletes nothing, and the device writes its copy back when it vouches for it (0114,
    // Server tombstones).
    #[expect(clippy::too_many_arguments, reason = "one copy with everything a pull knows of it")]
    async fn sealed_tombstone(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        txn: &mut dyn StateTxn,
        newest: Option<Version>,
        record: PulledRecord,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        let Some(id) = sealed::local_of(txn, &record.record_id).await? else {
            return Ok(());
        };
        if id.kind != record.kind {
            return Ok(());
        }
        let local = RecordKey::new(pull.scope, record.kind.clone(), id.local_id.clone());
        pull.seen
            .insert((local.kind.as_str().to_owned(), local.record_id.clone()));
        let copy = sealed::floor(txn, &local).await?.and_then(|floor| floor.copy);
        // A tombstone counts for nothing in a store in refill: it takes the floor's copy.
        if refills(pull, &local) {
            floor_to_store(pull, adapters, &local, copy.as_ref(), &record, writes);
        }
        // A policy reaches the rows a sealed deletion left too: the device's copy is that deletion, which stays a
        // deletion the person made.
        if record.deleted == Some(DeletedReason::Policy) && copy.as_ref().is_some_and(|copy| copy.deleted) {
            writes.bases.push(kept_base(&local, &record, copy.as_ref(), false));
            return Ok(());
        }
        if record.deleted == Some(DeletedReason::Policy) {
            let stored_base = match txn.get(&RowKey::Base(local.clone())).await? {
                Some(Row::Base(base)) => Some(base),
                _ => None,
            };
            let plain = PulledRecord {
                record_id: id.local_id,
                ..record.clone()
            };
            self.settle_sealed(
                pull,
                &local,
                copy.as_ref(),
                stored_base.as_ref(),
                record,
                plain,
                to_settle,
            );
            return Ok(());
        }
        let write_back = copy
            .as_ref()
            .zip(newest)
            .is_some_and(|(copy, newest)| sealed::vouches(copy, newest));
        if copy.is_some() {
            writes.bases.push(kept_base(&local, &record, copy.as_ref(), write_back));
        }
        Ok(())
    }

    // The newest PK version the device holds, with nothing to open.
    async fn newest_personal(&self) -> Result<Option<Version>, SyncError> {
        match self.keys.open_personal_records(Vec::new()).await {
            Ok(opened) => Ok(Some(opened.newest)),
            Err(SyncError::NotAllowed { .. } | SyncError::Locked { .. } | SyncError::Keys(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    // A store in refill that the snapshot served no copy of a record it holds a floor for takes the floor's copy, so a
    // restored value never goes up as an edit or a write-back (0114, A store in refill).
    pub(super) async fn refill_from_floors(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        if !reads_floors(pull) {
            return Ok(());
        }
        let kinds: HashSet<KindName> = pull
            .pull_wins
            .iter()
            .map(|kind| KindName::of(*kind))
            .filter(|kind| sealed::is_sealed(pull.scope, kind) || is_team_data(pull.scope, kind))
            .collect();
        if kinds.is_empty() {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        let mut floors: HashMap<RecordKey, FloorCopy> = HashMap::new();
        for kind in &kinds {
            for (_, row) in sealed::floors(txn.as_mut(), pull.scope, kind).await? {
                if let Some(copy) = row.copy {
                    floors.insert(row.key, copy);
                }
            }
        }
        drop(txn);
        for (key, copy) in floors {
            if pull
                .seen
                .contains(&(key.kind.as_str().to_owned(), key.record_id.clone()))
            {
                continue;
            }
            floor_to_store(pull, adapters, &key, Some(&copy), &unserved(&key), writes);
        }
        Ok(())
    }

    // The floor's copy of each record a store in refill refused it for, again: no copy was served to retry with.
    pub(super) async fn floors_again(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        keys: &[RecordKey],
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut copies = Vec::new();
        for key in keys {
            match sealed::floor(txn.as_mut(), key).await?.and_then(|floor| floor.copy) {
                Some(copy) => copies.push((key.clone(), copy)),
                // Nothing left to take: the hold has no copy behind it.
                None => writes.unheld.push(key.clone()),
            }
        }
        drop(txn);
        for (key, copy) in copies {
            floor_to_store(pull, adapters, &key, Some(&copy), &unserved(&key), writes);
        }
        Ok(())
    }
}

// Whether the pull judges copies against floors: a team's always, the personal scope's while the device can open them.
pub(super) fn reads_floors(pull: &Pull) -> bool {
    pull.sealing.is_some() || matches!(pull.scope, ScopeName::Team(_))
}

// The record a floor's copy goes to the store as when no copy was served for it.
pub(super) fn unserved(key: &RecordKey) -> PulledRecord {
    PulledRecord {
        kind: key.kind.clone(),
        record_id: key.record_id.clone(),
        tag: ChangeTag::Service(String::new()),
        fields: None,
        fields_json: None,
        deleted: None,
        service: None,
    }
}

pub(super) fn refills(pull: &Pull, local: &RecordKey) -> bool {
    pull.held_refills.contains(local) || local.kind.known().is_some_and(|kind| pull.pull_wins.contains(&kind))
}

// Under the record's local id, so a store that refuses it holds the record where the push looks, with the copy served
// standing in for it, which the next pull offers again in refill.
pub(super) fn floor_to_store(
    pull: &mut Pull,
    adapters: &[Arc<dyn RecordAdapter>],
    local: &RecordKey,
    copy: Option<&FloorCopy>,
    served: &PulledRecord,
    writes: &mut PageWrites,
) {
    let Some(copy) = copy else {
        return;
    };
    let Some(index) = local
        .kind
        .known()
        .and_then(|kind| adapters.iter().position(|adapter| adapter.kind() == kind))
    else {
        return;
    };
    let change = match (&copy.fields, copy.deleted) {
        (Some(fields), false) => LocalChange::Put {
            record_id: local.record_id.clone(),
            fields: store_fields(fields),
        },
        (_, true) => LocalChange::Delete {
            record_id: local.record_id.clone(),
        },
        (None, false) => return,
    };
    if served.record_id != local.record_id || (is_team_data(local.scope, &local.kind) && served.fields.is_some()) {
        pull.sealed.insert(local.clone(), served.clone());
    }
    let record = PulledRecord {
        record_id: local.record_id.clone(),
        fields: None,
        fields_json: None,
        service: None,
        ..served.clone()
    };
    writes.repairs.push((index, record, change));
}
