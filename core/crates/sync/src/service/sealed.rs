// 0114: on TablePro Sync each personal data kind goes up sealed whole under PK at a keyed wire id, and a pulled copy
// counts only under the key version and past the floor this device keeps for its record. The engine keeps local ids in
// every row; only the service's wire carries wire ids.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::Value;
use tablepro_keys::KeysError;
use tablepro_keys::body::parse_sealed;
use tablepro_keys::encoding::Version;
use tablepro_records::move_marker;
use tablepro_records::schema::readable;

use super::{PassCtx, ServiceMode, ServiceSync, begin};
use crate::api::control::Unsynced;
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, EpochId, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody, RecordIds, RecordToOpen};
use crate::api::state::{
    BaseRow, FloorCopy, HeldReason, HeldRow, Row, RowKey, RowRange, SealedFloorRow, SealedIdRow, SealedMarkRow,
    StateTxn, Table,
};
use crate::api::transport::{DeletedReason, PulledRecord};

pub(super) const CAPABILITY: &str = "sealed_records";

// A record the personal scope holds sealed: every kind but the key objects, envelopes and history (0114, Which records).
pub(crate) fn is_sealed(scope: ScopeName, kind: &KindName) -> bool {
    scope == ScopeName::Personal && tablepro_records::kind::is_personal_data(kind.as_str())
}

// What a pass seals and opens personal records with: only on TablePro Sync, with a server that lists `sealed_records`,
// on a device that holds PK.
#[derive(Debug, Clone)]
pub(super) struct Sealing {
    pub(super) ids: RecordIds,
}

impl Sealing {
    pub(super) fn wire_key(&self, key: &RecordKey) -> Result<RecordKey, SyncError> {
        Ok(RecordKey::new(
            key.scope,
            key.kind.clone(),
            self.ids.wire_id(&key.kind, &key.record_id)?,
        ))
    }

    pub(super) fn id_row(&self, key: &RecordKey, wire_id: &str) -> SealedIdRow {
        SealedIdRow {
            wire_id: wire_id.to_owned(),
            kind: key.kind.clone(),
            local_id: key.record_id.clone(),
            root: self.ids.root,
        }
    }
}

// What a sealed write sent, kept until its answer writes the base and the floor.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SentPlain {
    pub(super) kv: Version,
    pub(super) rv: Version,
    pub(super) wire_id: String,
    pub(super) body: RecordBody,
    pub(super) digest: [u8; 32],
}

// Where a pulled copy sits: a snapshot judges it once the snapshot's key objects applied, a delta page at the version in
// force at its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Snapshot,
    Delta(Option<Version>),
}

// What the floor makes of a copy that opened (0114, Reading).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Verdict {
    // It counts and is newer than the floor: it settles, and the floor moves to it.
    Take { floor: FloorCopy },
    // The floor's own copy again.
    Same,
    // It does not count: the device keeps its own copy, holds the served one by id when `hold`, and writes its own back
    // on the served tag when it vouches for it.
    Keep { hold: bool, write_back: bool },
}

// A device vouches for a copy it wrote, and for one it took under the newest PK version it holds.
pub(super) fn vouches(copy: &FloorCopy, newest: Version) -> bool {
    copy.wrote || copy.kv == newest
}

pub(super) fn same_body(copy: &FloorCopy, body: &RecordBody) -> bool {
    match body {
        RecordBody::Deleted => copy.deleted,
        RecordBody::Fields(fields) => !copy.deleted && copy.fields.as_ref() == Some(fields),
    }
}

pub(super) fn judge(opened: &OpenedRecord, floor: Option<&SealedFloorRow>, newest: Version, place: Place) -> Verdict {
    let copy = floor.and_then(|floor| floor.copy.as_ref());
    // A write this device sent with no answer yet: the copy at its revision with its digest is its own (0054, A push).
    let by_sent = floor
        .and_then(|floor| floor.sent)
        .is_some_and(|sent| sent.kv == opened.kv && sent.rv == opened.rv && sent.digest == opened.digest);
    let at_floor = copy.is_some_and(|copy| copy.kv == opened.kv && copy.rv == opened.rv);
    let same = at_floor && copy.is_some_and(|copy| same_body(copy, &opened.body));
    let counts = by_sent
        || same
        || match (copy, place) {
            (Some(_), _) => opened.kv == newest,
            (None, Place::Snapshot) => opened.kv <= newest,
            (None, Place::Delta(in_force)) => in_force == Some(opened.kv),
        };
    if !counts {
        return Verdict::Keep {
            hold: true,
            write_back: false,
        };
    }
    let taken = || Verdict::Take {
        floor: FloorCopy {
            kv: opened.kv,
            rv: opened.rv,
            wrote: by_sent,
            deleted: opened.body == RecordBody::Deleted,
            fields: match &opened.body {
                RecordBody::Fields(fields) => Some(fields.clone()),
                // A deletion keeps the last live fields, so a content edit that revives the record still carries them.
                RecordBody::Deleted => copy.and_then(|copy| copy.fields.clone()),
            },
        },
    };
    let Some(copy) = copy else {
        return taken();
    };
    match (opened.kv, opened.rv).cmp(&(copy.kv, copy.rv)) {
        Ordering::Greater => taken(),
        Ordering::Equal if same => Verdict::Same,
        // Two writes over the same copy: neither is the common copy, so they do not merge.
        Ordering::Equal => Verdict::Keep {
            hold: false,
            write_back: vouches(copy, newest),
        },
        Ordering::Less => Verdict::Keep {
            hold: true,
            write_back: vouches(copy, newest),
        },
    }
}

// The fields a store holds of a floor's copy: its move marker out.
pub(super) fn store_fields(fields: &Value) -> Value {
    let mut fields = fields.clone();
    move_marker::strip(&mut fields);
    fields
}

// The base a copy the device did not take leaves: the served tag, so the person's next change goes up on it, over the
// device's own copy, or no fields when the device writes its copy back. With no copy of its own the base keeps nothing
// of the record, as a `policy` tombstone's does, so no move back reads it as a deletion the person made.
pub(super) fn kept_base(key: &RecordKey, served: &PulledRecord, copy: Option<&FloorCopy>, write_back: bool) -> BaseRow {
    let service = served.service.as_ref();
    let (deleted, fields) = match copy {
        Some(_) if write_back => (None, None),
        Some(copy) if !copy.deleted => (None, copy.fields.as_ref().map(store_fields)),
        Some(_) => (Some(DeletedReason::User), None),
        None => (Some(DeletedReason::Policy), None),
    };
    BaseRow {
        key: key.clone(),
        tag: served.tag.clone(),
        version: service.map(|meta| meta.version),
        revision: service.map(|meta| meta.revision),
        epoch: service.map(|meta| meta.epoch),
        deleted,
        fields,
        created_ms: None,
    }
}

// The merge's common copy: the floor's, never a base an absence the server showed dropped.
pub(super) fn ancestor(key: &RecordKey, copy: &FloorCopy, tag: Option<&ChangeTag>) -> BaseRow {
    BaseRow {
        key: key.clone(),
        tag: tag.cloned().unwrap_or_else(|| ChangeTag::Service(String::new())),
        version: None,
        revision: None,
        epoch: None,
        deleted: copy.deleted.then_some(DeletedReason::User),
        fields: if copy.deleted {
            None
        } else {
            copy.fields.as_ref().map(store_fields)
        },
        created_ms: None,
    }
}

// The copy as the pull settles it: its local id, its opened fields without the move marker, and a deletion as a `user`
// tombstone, so the store and the base take it as any pulled copy.
pub(super) fn plain_record(served: &PulledRecord, local_id: &str, body: &RecordBody) -> PulledRecord {
    let fields = match body {
        RecordBody::Fields(fields) => Some(store_fields(fields)),
        RecordBody::Deleted => None,
    };
    PulledRecord {
        kind: served.kind.clone(),
        record_id: local_id.to_owned(),
        tag: served.tag.clone(),
        fields,
        fields_json: None,
        deleted: matches!(body, RecordBody::Deleted).then_some(DeletedReason::User),
        service: served.service.clone(),
    }
}

pub(super) async fn floors(
    txn: &mut dyn StateTxn,
    scope: ScopeName,
    kind: &KindName,
) -> Result<HashMap<String, SealedFloorRow>, SyncError> {
    Ok(txn
        .scan(&RowRange::ScopeKind(Table::SealedFloors, scope, kind.clone()))
        .await?
        .into_iter()
        .filter_map(|row| match row {
            Row::SealedFloor(row) => Some((row.key.record_id.clone(), row)),
            _ => None,
        })
        .collect())
}

pub(super) async fn floor(txn: &mut dyn StateTxn, key: &RecordKey) -> Result<Option<SealedFloorRow>, SyncError> {
    match txn.get(&RowKey::SealedFloor(key.clone())).await? {
        Some(Row::SealedFloor(row)) => Ok(Some(row)),
        _ => Ok(None),
    }
}

pub(super) async fn local_of(txn: &mut dyn StateTxn, wire_id: &str) -> Result<Option<SealedIdRow>, SyncError> {
    match txn.get(&RowKey::SealedId(wire_id.to_owned())).await? {
        Some(Row::SealedId(row)) => Ok(Some(row)),
        _ => Ok(None),
    }
}

// The wire ids a served copy is held under, one that did not open or did not count: nothing re-seals the record until
// the server serves another (0114, Reading).
pub(super) async fn held_stale(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<HashSet<RecordKey>, SyncError> {
    Ok(txn
        .scan(&RowRange::Scope(Table::Held, scope))
        .await?
        .into_iter()
        .filter_map(|row| match row {
            Row::Held(row) if is_refused_copy(&row) => Some(row.key),
            _ => None,
        })
        .collect())
}

// Under the id it was served at, which a server that renamed the row left malformed, never under a local id.
pub(super) fn is_refused_copy(row: &HeldRow) -> bool {
    row.reason == HeldReason::Unreadable
        && is_sealed(row.key.scope, &row.key.kind)
        && row.key.record_id.starts_with('~')
}

impl ServiceSync {
    // Opened again by the pull's rules (0114, Reading), since a new held reason would raise the oldest reader (0105).
    pub(super) async fn refused_copies(&self, rows: &[&HeldRow]) -> Unsynced {
        let mut out = Unsynced::NONE;
        let mut asked = Vec::new();
        let mut kinds = Vec::new();
        for row in rows {
            let (Some(fields), None) = (&row.record.fields, row.record.deleted) else {
                out.changed_on_server += 1;
                continue;
            };
            // Before the tag only the server can have shaped the body; a suite this build does not know is a newer
            // build's.
            match serde_json::to_vec(fields).ok().map(|text| parse_sealed(&text)) {
                Some(Ok(_)) => {
                    asked.push(RecordToOpen {
                        kind: row.key.kind.clone(),
                        wire_id: row.key.record_id.clone(),
                        fields: fields.clone(),
                    });
                    kinds.push(row.key.kind.clone());
                }
                Some(Err(KeysError::Suite { .. })) => out.unreadable += 1,
                _ => out.changed_on_server += 1,
            }
        }
        if asked.is_empty() {
            return out;
        }
        let unnamed = u32::try_from(asked.len()).unwrap_or(u32::MAX);
        // A locked device names no reason: its lock says why nothing personal syncs.
        if self.hooks.locked().is_some() {
            out.other = out.other.saturating_add(unnamed);
            return out;
        }
        let opened = match self.keys.open_personal_records(asked).await {
            Ok(opened) if opened.records.len() == kinds.len() => opened,
            Ok(_) => {
                out.other = out.other.saturating_add(unnamed);
                return out;
            }
            Err(error) => {
                tracing::debug!(code = error.code(), "the refused copies are not named now");
                out.other = out.other.saturating_add(unnamed);
                return out;
            }
        };
        let mut floors: HashMap<RecordKey, Option<FloorCopy>> = HashMap::new();
        if let Ok(mut txn) = begin(&self.state).await {
            for (kind, record) in kinds.iter().zip(&opened.records) {
                if let Ok(record) = record {
                    let local = RecordKey::new(ScopeName::Personal, kind.clone(), record.local_id.clone());
                    let copy = floor(txn.as_mut(), &local)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|floor| floor.copy);
                    floors.insert(local, copy);
                }
            }
        }
        for (kind, record) in kinds.into_iter().zip(opened.records) {
            let record = match record {
                Ok(record) => record,
                Err(SyncError::Keys(KeysError::Open)) => {
                    out.changed_on_server += 1;
                    continue;
                }
                // Past the tag a device holding the key wrote it, so the server is not the one to name.
                Err(_) => {
                    out.other += 1;
                    continue;
                }
            };
            // The pull's order: readable before the version.
            let local = RecordKey::new(ScopeName::Personal, kind, record.local_id.clone());
            if let (Some(known), RecordBody::Fields(fields)) = (local.kind.known(), &record.body)
                && !readable(known, &local.record_id, &store_fields(fields))
            {
                out.unreadable += 1;
                continue;
            }
            if record.kv < opened.newest {
                out.replaced_keys += 1;
                continue;
            }
            match floors.get(&local).and_then(Option::as_ref) {
                Some(copy) if (record.kv, record.rv) < (copy.kv, copy.rv) => out.older_copy += 1,
                _ => out.other += 1,
            }
        }
        out
    }
}

// The rows a start-over drops: every personal row but the key objects', the floors, the wire ids, the batch in flight
// and the cursor. The key tables, `standing` and the history scope stay (0114, The clean break).
async fn start_over(txn: &mut dyn StateTxn, epoch: EpochId) -> Result<(), SyncError> {
    let scope = ScopeName::Personal;
    for table in [
        Table::Bases,
        Table::PendingBases,
        Table::Held,
        Table::Deferred,
        Table::Refused,
        Table::Approvals,
        Table::Conflicts,
        Table::SealedFloors,
    ] {
        for row in txn.scan(&RowRange::Scope(table, scope)).await? {
            let key = row.key();
            let kind = match &key {
                RowKey::Base(key)
                | RowKey::PendingBase(key)
                | RowKey::Held(key)
                | RowKey::Deferred(key)
                | RowKey::Refused(key)
                | RowKey::Approval(key, _)
                | RowKey::Conflict(key)
                | RowKey::SealedFloor(key) => &key.kind,
                _ => continue,
            };
            if !kind.is_key() {
                txn.delete(&key).await?;
            }
        }
    }
    for row in txn.scan(&RowRange::Table(Table::SealedIds)).await? {
        txn.delete(&row.key()).await?;
    }
    txn.delete(&RowKey::Outbox(scope)).await?;
    if let Some(Row::Scope(mut row)) = txn.get(&RowKey::Scope(scope)).await? {
        row.cursor = None;
        row.read_kinds.clear();
        txn.put(Row::Scope(row)).await?;
    }
    txn.put(Row::SealedMark(SealedMarkRow { scope, epoch })).await?;
    Ok(())
}

impl ServiceSync {
    // On TablePro Sync with a server that lists `sealed_records`, the id key of a device that holds PK. A server that
    // lists none gets no personal data from this build, and says so (0114, Capability).
    pub(super) async fn read_sealing(&self, ctx: &mut PassCtx) -> Result<(), SyncError> {
        ctx.sealing = None;
        ctx.unsealed_server = false;
        if ctx.mode != ServiceMode::Personal || !ctx.body.scopes.iter().any(|info| info.scope == ScopeName::Personal) {
            return Ok(());
        }
        if !ctx.body.capabilities.iter().any(|capability| capability == CAPABILITY) {
            ctx.unsealed_server = true;
            return Ok(());
        }
        if !ctx.keys_ready {
            return Ok(());
        }
        match self.keys.record_ids().await {
            Ok(Some(ids)) => {
                ctx.sealing = Some(std::sync::Arc::new(Sealing { ids }));
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(error @ (SyncError::Keys(_) | SyncError::NotAllowed { .. } | SyncError::Locked { .. })) => {
                tracing::debug!(code = error.code(), "personal records wait for keys that open them");
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    // A file with no mark for the personal scope, from before sealing or whose mark is gone, and one whose wire ids
    // came from another PK root, as after a kind 3 reset, start the scope over before anything is pulled or pushed
    // (0114, The clean break; Keys over time).
    pub(super) async fn start_over_if_due(&self, ctx: &PassCtx) -> Result<(), SyncError> {
        let Some(sealing) = &ctx.sealing else {
            return Ok(());
        };
        let mut txn = begin(&self.state).await?;
        let marked = matches!(
            txn.get(&RowKey::SealedMark(ScopeName::Personal)).await?,
            Some(Row::SealedMark(_))
        );
        let other_root = txn
            .scan(&RowRange::Table(Table::SealedIds))
            .await?
            .iter()
            .any(|row| matches!(row, Row::SealedId(row) if row.root != sealing.ids.root));
        if marked && !other_root {
            return Ok(());
        }
        tracing::debug!(marked, other_root, "the personal scope starts over for sealed records");
        start_over(txn.as_mut(), ctx.body.epoch).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the floors here are built with `json!`, and only compared"
)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::api::state::SentRecord;

    fn v(value: u32) -> Version {
        Version::new(value).unwrap()
    }

    fn opened(kv: u32, rv: u32, body: RecordBody) -> OpenedRecord {
        OpenedRecord {
            kv: v(kv),
            rv: v(rv),
            local_id: "A".to_owned(),
            body,
            digest: [kv as u8; 32],
        }
    }

    fn floor(kv: u32, rv: u32, wrote: bool, fields: Value) -> SealedFloorRow {
        SealedFloorRow {
            key: RecordKey::new(ScopeName::Personal, tablepro_records::Kind::Connection, "A"),
            copy: Some(FloorCopy {
                kv: v(kv),
                rv: v(rv),
                wrote,
                deleted: false,
                fields: Some(fields),
            }),
            sent: None,
        }
    }

    #[test]
    fn a_copy_counts_only_above_the_floor_and_under_the_newest_version() {
        let held = floor(2, 5, false, json!({"name": "a"}));
        let newer = opened(2, 6, RecordBody::Fields(json!({"name": "b"})));
        let older = opened(2, 4, RecordBody::Fields(json!({"name": "c"})));
        let old_key = opened(1, 9, RecordBody::Fields(json!({"name": "d"})));
        let sibling = opened(2, 5, RecordBody::Fields(json!({"name": "e"})));
        let again = opened(2, 5, RecordBody::Fields(json!({"name": "a"})));

        assert!(matches!(
            judge(&newer, Some(&held), v(2), Place::Delta(Some(v(2)))),
            Verdict::Take { .. }
        ));
        assert_eq!(
            judge(&older, Some(&held), v(2), Place::Snapshot),
            Verdict::Keep {
                hold: true,
                write_back: true
            }
        );
        assert_eq!(
            judge(&old_key, Some(&held), v(2), Place::Delta(Some(v(1)))),
            Verdict::Keep {
                hold: true,
                write_back: false
            }
        );
        assert_eq!(
            judge(&sibling, Some(&held), v(2), Place::Snapshot),
            Verdict::Keep {
                hold: false,
                write_back: true
            }
        );
        assert_eq!(judge(&again, Some(&held), v(2), Place::Snapshot), Verdict::Same);
    }

    #[test]
    fn a_copy_with_no_floor_counts_in_a_delta_only_under_the_version_in_force_at_its_place() {
        let copy = opened(1, 3, RecordBody::Fields(json!({"name": "a"})));

        assert!(matches!(
            judge(&copy, None, v(2), Place::Delta(Some(v(1)))),
            Verdict::Take { .. }
        ));
        assert!(matches!(
            judge(&copy, None, v(2), Place::Delta(Some(v(2)))),
            Verdict::Keep { hold: true, .. }
        ));
        assert!(matches!(
            judge(&copy, None, v(2), Place::Snapshot),
            Verdict::Take { .. }
        ));
    }

    #[test]
    fn the_write_a_device_sent_is_its_own_whatever_its_key_version() {
        let mut held = floor(1, 1, true, json!({"name": "a"}));
        let mine = opened(1, 2, RecordBody::Fields(json!({"name": "b"})));
        held.sent = Some(SentRecord {
            kv: v(1),
            rv: v(2),
            digest: mine.digest,
        });

        let Verdict::Take { floor } = judge(&mine, Some(&held), v(2), Place::Snapshot) else {
            panic!("taken");
        };
        assert!(floor.wrote);
        assert_eq!((floor.kv, floor.rv), (v(1), v(2)));
    }

    #[test]
    fn a_deletion_keeps_the_last_live_fields() {
        let held = floor(1, 1, false, json!({"name": "a", "moved_from_icloud": {}}));

        let Verdict::Take { floor } = judge(&opened(1, 2, RecordBody::Deleted), Some(&held), v(1), Place::Snapshot)
        else {
            panic!("taken");
        };
        assert!(floor.deleted);
        assert_eq!(floor.fields, Some(json!({"name": "a", "moved_from_icloud": {}})));
    }
}
