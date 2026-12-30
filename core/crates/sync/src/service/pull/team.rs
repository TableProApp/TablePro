// A pull's team items (0152, Reading): each sealed one opened under the team key at its own version, judged against its
// floor, and settled when it counts. The marker pins the device, and from then on it takes no unsealed item.

use std::sync::Arc;

use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::schema::readable;

use super::super::library_seal::{
    CAPABILITY, Verdict, bare_pin, has_copy, is_marker, is_sealed_body, judge, marker_fields, marker_key,
    no_common_copy, pinned, writes_back,
};
use super::super::sealed::{self, Place, kept_base, plain_record, store_fields};
use super::super::team_library::library_kind;
use super::super::{PassCtx, ServiceSync, begin};
use super::opened::{Opening, floor_to_store, refills};
use super::{PageWrites, Pull, TeamPull, held};
use crate::api::adapter::RecordAdapter;
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody};
use crate::api::scopes::{LibraryState, ScopeInfo};
use crate::api::state::{BaseRow, FloorCopy, HeldReason, Row, RowKey, SealedFloorRow, StateTxn};
use crate::api::transport::PulledRecord;
use crate::engine::base_of;

// One copy that opened, with where it stood.
struct Copy {
    key: RecordKey,
    record: PulledRecord,
    opened: OpenedRecord,
    newest: Version,
    place: Place,
    restarted: Option<Version>,
}

// The owner's clean-up after a restart deletes what no key of theirs opens (0152, Keys over time), at revision 1 of the
// new key. This device can still hold such an item, so the person decides instead of losing it.
fn removes_unread(opened: &OpenedRecord, mine: Option<&FloorCopy>, restarted: Option<Version>) -> bool {
    opened.body == RecordBody::Deleted
        && opened.rv == Version::FIRST
        && mine.is_some_and(|mine| {
            !mine.deleted && has_copy(mine) && restarted.is_some_and(|from| mine.kv < from && from <= opened.kv)
        })
}

impl ServiceSync {
    pub(super) async fn team_pull(
        &self,
        ctx: &PassCtx,
        info: &ScopeInfo,
        adapters: &[Arc<dyn RecordAdapter>],
    ) -> Result<TeamPull, SyncError> {
        if !matches!(info.scope, ScopeName::Team(_)) {
            return Ok(TeamPull::default());
        }
        let mut txn = begin(&self.state).await?;
        let pinned = pinned(txn.as_mut(), info.scope).await?;
        Ok(TeamPull {
            role: info.role,
            library: adapters.iter().any(|adapter| library_kind(adapter.kind()).is_some()),
            pinned,
            sealed: ctx.body.lists(CAPABILITY)
                && info
                    .library
                    .as_ref()
                    .is_some_and(|library| library.state != LibraryState::Off),
            waits_for_marker: pinned || ctx.body.lists(CAPABILITY),
            ..TeamPull::default()
        })
    }

    // In the server's order, but for a snapshot, whose marker comes first whatever its place, and then its sealed items,
    // the first of which pins the device where the server kept the marker back.
    pub(super) async fn take_team(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        team: TeamId,
        mut batch: Vec<(PulledRecord, Place)>,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        self.check_stop()?;
        if pull.snapshot {
            batch.sort_by_key(|(record, _)| {
                (
                    !is_marker(pull.scope, &record.kind),
                    !record.fields.as_ref().is_some_and(is_sealed_body),
                )
            });
        }
        let (openings, mut newest) = self.open_batch(pull, &batch).await?;
        // A tombstone is judged by the newest key version too, read before the state is.
        if newest.is_none() && batch.iter().any(|(record, _)| record.deleted.is_some()) {
            newest = self.newest_team(pull, team).await?;
        }
        let restarted = match newest {
            Some(_) => self.keys.team_restarted_at(team).await?,
            None => None,
        };
        let mut txn = begin(&self.state).await?;
        for ((record, place), opening) in batch.into_iter().zip(openings) {
            let key = RecordKey::new(pull.scope, record.kind.clone(), record.record_id.clone());
            if is_marker(pull.scope, &record.kind) {
                self.take_marker(pull, txn.as_mut(), key, record, opening, newest, place, writes)
                    .await?;
                continue;
            }
            if record.deleted.is_some() {
                let floor = sealed::floor(txn.as_mut(), &key).await?.and_then(|floor| floor.copy);
                let Some(copy) = floor else {
                    to_settle.push(record);
                    continue;
                };
                // No tombstone deletes an item this device holds a floor for: honest devices delete by a sealed write.
                let write_back =
                    !copy.deleted && newest.is_some_and(|newest| writes_back(&copy, newest, pull.team.role));
                if refills(pull, &key) {
                    floor_to_store(pull, adapters, &key, Some(&copy), &record, writes);
                }
                writes.bases.push(left_base(&key, &record, &copy, write_back));
                continue;
            }
            if !record.fields.as_ref().is_some_and(is_sealed_body) {
                self.unsealed_item(pull, txn.as_mut(), key, record, writes, to_settle)
                    .await?;
                continue;
            }
            // An app with no Team Library opens and keeps no item; one that gets it reads the scope as a snapshot.
            if !pull.team.library {
                continue;
            }
            // A newer build's kind is held by id for it, sealed as it came. It leaves no base: the store never got it, so a
            // build that reads it takes it as new.
            if !record
                .kind
                .known()
                .is_some_and(|kind| adapters.iter().any(|adapter| adapter.kind() == kind))
            {
                writes.held.push(held(HeldReason::UnknownKind, key, record));
                continue;
            }
            match (opening, newest) {
                (Opening::Opened(opened), Some(newest)) => {
                    let copy = Copy {
                        key,
                        record,
                        opened,
                        newest,
                        place,
                        restarted,
                    };
                    self.take_item(pull, adapters, txn.as_mut(), copy, writes, to_settle)
                        .await?;
                }
                (Opening::Unreadable, _) => {
                    let copy = sealed::floor(txn.as_mut(), &key).await?.and_then(|floor| floor.copy);
                    if let Some(copy) = &copy {
                        writes.bases.push(left_base(&key, &record, copy, false));
                    }
                    if refills(pull, &key) {
                        floor_to_store(pull, adapters, &key, copy.as_ref(), &record, writes);
                    }
                    writes.held.push(held(HeldReason::Unreadable, key, record));
                }
                (Opening::Waits | Opening::Opened(_), _) => {
                    pull.new_waits = true;
                    writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                }
            }
        }
        Ok(())
    }

    // An encrypted team's owner seals its items for everyone, so a device the marker has not reached yet waits for that
    // too, and takes in the clear only the very copy it already holds: anything else is what the server made of it.
    async fn unsealed_item(
        &self,
        pull: &Pull,
        txn: &mut dyn StateTxn,
        key: RecordKey,
        record: PulledRecord,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        let unreadable = matches!((record.kind.known(), &record.fields), (Some(kind), Some(fields))
            if !readable(kind, &record.record_id, fields));
        let known = pull.team.sealed
            && matches!(txn.get(&RowKey::Base(key.clone())).await?, Some(Row::Base(base))
                if base.deleted.is_none() && base.tag == record.tag && base.fields == record.fields);
        let refused = pull.team.pinned || (pull.team.sealed && !known);
        if refused && !pull.team.library {
            return Ok(());
        }
        if refused || unreadable {
            writes.held.push(held(HeldReason::Unreadable, key, record));
        } else {
            to_settle.push(record);
        }
        Ok(())
    }

    // Any holder's marker pins, whatever version it is under: a forged one can only make the team stricter.
    #[expect(clippy::too_many_arguments, reason = "one copy with everything a pull knows of it")]
    async fn take_marker(
        &self,
        pull: &mut Pull,
        txn: &mut dyn StateTxn,
        key: RecordKey,
        record: PulledRecord,
        opening: Opening,
        newest: Option<Version>,
        place: Place,
        writes: &mut PageWrites,
    ) -> Result<(), SyncError> {
        let (opened, newest) = match (opening, newest) {
            // The server dropped its marker: this device keeps its pin, and one is written again where it is missing.
            _ if record.deleted.is_some() => {
                writes.bases.push(base_of(&key, false, &record));
                return Ok(());
            }
            (Opening::Opened(opened), Some(newest)) if opened.body == RecordBody::Fields(marker_fields()) => {
                (opened, newest)
            }
            (Opening::Waits, _) => {
                pull.new_waits = true;
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
                return Ok(());
            }
            _ => {
                tracing::debug!("a team's marker does not read");
                writes.held.push(held(HeldReason::Unreadable, key, record));
                return Ok(());
            }
        };
        let floor = sealed::floor(txn, &key).await?;
        let before = floor.as_ref().is_some_and(|floor| floor.copy.is_some());
        let place = if before { place } else { Place::Snapshot };
        let plain = plain_record(&record, &key.record_id, &opened.body);
        match judge(&opened, floor.as_ref(), newest, place, pull.team.role) {
            Verdict::Take { floor: next } | Verdict::Contest { floor: next } => {
                writes.floors.push(moved_floor(&key, floor.as_ref(), next));
                writes.bases.push(base_of(&key, false, &plain));
                writes.unheld.push(key);
            }
            Verdict::Same => {
                writes.bases.push(base_of(&key, false, &plain));
                writes.unheld.push(key);
            }
            Verdict::Wait => {
                pull.new_waits = true;
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
            }
            Verdict::Keep { .. } => {
                writes.bases.push(base_of(&key, false, &plain));
                writes.held.push(held(HeldReason::Unreadable, key, record));
                if !before {
                    return Ok(());
                }
            }
        }
        pull.team.pin();
        Ok(())
    }

    // Before any store takes what the page opened: a crash after that write leaves a device that still knows the team is
    // sealed, where opened items with no pin could go back up in the clear.
    pub(super) async fn save_pin(&self, pull: &Pull, writes: &PageWrites) -> Result<(), SyncError> {
        let ScopeName::Team(team) = pull.scope else {
            return Ok(());
        };
        if !pull.team.pinned_now {
            return Ok(());
        }
        let key = marker_key(team);
        let mut txn = begin(&self.state).await?;
        let stored = sealed::floor(txn.as_mut(), &key).await?;
        let taken = writes.floors.iter().find(|floor| floor.key == key).cloned();
        let pin = match (&stored, taken) {
            (Some(stored), Some(taken)) if stored.copy.is_none() => taken,
            (Some(_), _) => return Ok(()),
            (None, taken) => taken.unwrap_or_else(|| bare_pin(key)),
        };
        txn.put(Row::SealedFloor(pin)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    async fn take_item(
        &self,
        pull: &mut Pull,
        adapters: &[Arc<dyn RecordAdapter>],
        txn: &mut dyn StateTxn,
        copy: Copy,
        writes: &mut PageWrites,
        to_settle: &mut Vec<PulledRecord>,
    ) -> Result<(), SyncError> {
        let Copy {
            key,
            record,
            opened,
            newest,
            place,
            restarted,
        } = copy;
        let floor = sealed::floor(txn, &key).await?;
        let mine = floor.as_ref().and_then(|floor| floor.copy.clone());
        if let (Some(kind), RecordBody::Fields(fields)) = (record.kind.known(), &opened.body)
            && !readable(kind, &key.record_id, &store_fields(fields))
        {
            if refills(pull, &key) {
                floor_to_store(pull, adapters, &key, mine.as_ref(), &record, writes);
            }
            writes.held.push(held(HeldReason::Unreadable, key, record));
            return Ok(());
        }
        let stored_base = match txn.get(&RowKey::Base(key.clone())).await? {
            Some(Row::Base(base)) => Some(base),
            _ => None,
        };
        let plain = plain_record(&record, &key.record_id, &opened.body);
        // Under no tag, so a copy that counts settles whatever base an earlier reading of it left.
        let common = mine.as_ref().map(|copy| sealed::ancestor(&key, copy, None));
        let verdict = match judge(&opened, floor.as_ref(), newest, place, pull.team.role) {
            Verdict::Take { floor } if removes_unread(&opened, mine.as_ref(), restarted) => Verdict::Contest { floor },
            verdict => verdict,
        };
        match verdict {
            Verdict::Take { floor: next } => {
                pull.team.pin();
                pull.sealed_floors
                    .insert(key.clone(), moved_floor(&key, floor.as_ref(), next));
                settle_item(pull, &key, common, record, plain, to_settle);
            }
            Verdict::Contest { floor: next } => {
                let ours = mine
                    .as_ref()
                    .filter(|copy| !copy.deleted)
                    .and_then(|copy| copy.fields.as_ref())
                    .map(store_fields);
                let common = no_common_copy(&key, [ours.as_ref(), plain.fields.as_ref()]);
                pull.sealed_floors
                    .insert(key.clone(), moved_floor(&key, floor.as_ref(), next));
                settle_item(pull, &key, Some(common), record, plain, to_settle);
            }
            Verdict::Same => {
                let tag = stored_base.as_ref().map(|base| &base.tag);
                let common = mine.as_ref().map(|copy| sealed::ancestor(&key, copy, tag));
                settle_item(pull, &key, common, record, plain, to_settle);
            }
            Verdict::Wait => {
                pull.new_waits = true;
                writes.held.push(held(HeldReason::AwaitingDeviceApproval, key, record));
            }
            Verdict::Keep { write_back } => {
                tracing::debug!(write_back, "a team item does not count");
                if let Some(copy) = &mine {
                    writes.bases.push(left_base(&key, &record, copy, write_back));
                }
                if refills(pull, &key) {
                    floor_to_store(pull, adapters, &key, mine.as_ref(), &record, writes);
                }
                writes.held.push(held(HeldReason::Unreadable, key, record));
            }
        }
        Ok(())
    }

    // The newest team key version the device holds, with nothing to open.
    async fn newest_team(&self, pull: &Pull, team: TeamId) -> Result<Option<Version>, SyncError> {
        if !pull.can_open {
            return Ok(None);
        }
        match self.keys.open_team_records(team, Vec::new()).await {
            Ok(opened) => Ok(Some(opened.newest)),
            Err(
                SyncError::NotAllowed { .. }
                | SyncError::Locked { .. }
                | SyncError::Keys(_)
                | SyncError::Unimplemented { .. },
            ) => Ok(None),
            Err(error) => Err(error),
        }
    }

    // The items of a pinned team that a snapshot left out and no floor names: this device cannot vouch for them, so they
    // keep their bases, and only an edit of the person's sends one up.
    pub(super) async fn unvouched_items(
        &self,
        scope: ScopeName,
        unseen: &[RecordKey],
    ) -> Result<Vec<RecordKey>, SyncError> {
        let mut txn = begin(&self.state).await?;
        if !pinned(txn.as_mut(), scope).await? {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for key in unseen {
            if key.kind.known().and_then(library_kind).is_some() && sealed::floor(txn.as_mut(), key).await?.is_none() {
                out.push(key.clone());
            }
        }
        Ok(out)
    }
}

fn settle_item(
    pull: &mut Pull,
    key: &RecordKey,
    common: Option<BaseRow>,
    served: PulledRecord,
    plain: PulledRecord,
    to_settle: &mut Vec<PulledRecord>,
) {
    pull.sealed_settle.insert(key.clone(), common);
    // A store that refuses the copy holds it sealed.
    pull.sealed.insert(key.clone(), served);
    to_settle.push(plain);
}

// A write in flight above the copy taken still waits for its answer.
fn moved_floor(key: &RecordKey, held: Option<&SealedFloorRow>, next: FloorCopy) -> SealedFloorRow {
    let sent = held
        .and_then(|floor| floor.sent)
        .filter(|sent| (sent.kv, sent.rv) > (next.kv, next.rv));
    SealedFloorRow {
        key: key.clone(),
        copy: Some(next),
        sent,
    }
}

// The served tag over this device's copy. A floor with no fields holds no copy, so its base keeps nothing of the record,
// and the diff never reads the missing item as a deletion the person made.
fn left_base(key: &RecordKey, served: &PulledRecord, copy: &FloorCopy, write_back: bool) -> BaseRow {
    kept_base(key, served, Some(copy).filter(|copy| has_copy(copy)), write_back)
}
