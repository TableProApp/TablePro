// A push's sealed personal records (0114, Writing): each built from the store's copy with what the store cannot hold
// taken from the floor, sealed at push time under the newest PK version at the floor's next revision, and named by its
// wire id. A deletion goes up as a sealed write. A copy the person did not change goes up again only when the device
// vouches for it, and a copy this device wrote under an older key version is sealed again under the newest.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_keys::encoding::Version;
use tablepro_records::Kind;
use tablepro_records::move_marker;

use super::super::sealed::{Sealing, SentPlain, store_fields, vouches};
use super::super::{PassCtx, ServiceSync};
use super::fingerprint;
use crate::adapters::carry;
use crate::api::adapter::LocalRecords;
use crate::api::error::SyncError;
use crate::api::ids::RecordKey;
use crate::api::key_flows::{RecordBody, RecordToSeal};
use crate::api::state::{BaseRow, FloorCopy, SealedFloorRow, Standing};
use crate::engine::{Pending, PendingOp};

// The store's copy with what the store cannot hold put back from the floor's last live fields, a deletion's included,
// so a dropped or tombstone base, or a revival, loses nothing (0114, Writing). What waits for the person still reads
// against the base, in `going_up`.
pub(super) fn carry_floors(
    kind: Kind,
    mut local: LocalRecords,
    floors: &HashMap<String, SealedFloorRow>,
) -> LocalRecords {
    for record in &mut local.records {
        let held = floors
            .get(&record.record_id)
            .and_then(|floor| floor.copy.as_ref())
            .and_then(|copy| copy.fields.as_ref())
            .map(store_fields);
        if let Some(held) = held {
            record.fields = carry::carried(kind, &record.fields, Some(&held));
        }
    }
    local
}

// The change goes up the very copy the floor holds, so it is no change the person made here.
fn floor_copy_again(pending: &Pending, copy: &FloorCopy) -> bool {
    match &pending.op {
        PendingOp::Write { fields, .. } => {
            !copy.deleted
                && copy
                    .fields
                    .as_ref()
                    .is_some_and(|held| store_fields(held) == store_fields(fields))
        }
        PendingOp::Delete => copy.deleted,
    }
}

// A copy the person did not change goes up again only when the device vouches for it: a write-back, a fork, a server
// tombstone, a record a snapshot left out, a refill and a policy turned back on (0114, The floor and the mark).
pub(super) fn drop_unvouched(pending: &mut Vec<Pending>, floors: &HashMap<String, SealedFloorRow>, newest: Version) {
    pending.retain(|pending| {
        let Some(copy) = floors.get(&pending.key.record_id).and_then(|floor| floor.copy.as_ref()) else {
            return true;
        };
        !floor_copy_again(pending, copy) || vouches(copy, newest)
    });
}

pub(super) fn drop_floor_copies(pending: &mut Vec<Pending>, floors: &HashMap<String, SealedFloorRow>) {
    pending.retain(|pending| {
        floors
            .get(&pending.key.record_id)
            .and_then(|floor| floor.copy.as_ref())
            .is_none_or(|copy| !floor_copy_again(pending, copy))
    });
}

// The copies this device wrote under an older key version go up again under the newest, unless a copy refused for its
// key version or its revision is held for the record, or the record stays on the device (0114, Re-sealing).
#[expect(
    clippy::too_many_arguments,
    reason = "what the diff read of one kind, and the floors"
)]
pub(super) fn reseals(
    sealing: &Sealing,
    pending: &[Pending],
    local: &LocalRecords,
    bases: &[BaseRow],
    floors: &HashMap<String, SealedFloorRow>,
    held_stale: &HashSet<RecordKey>,
    skip: &HashSet<String>,
    kv: Version,
) -> Result<Vec<Pending>, SyncError> {
    let pending: HashSet<&str> = pending.iter().map(|pending| pending.key.record_id.as_str()).collect();
    let mut out = Vec::new();
    for floor in floors.values() {
        let Some(copy) = &floor.copy else { continue };
        let id = floor.key.record_id.as_str();
        if copy.kv >= kv || !copy.wrote || pending.contains(id) || skip.contains(id) {
            continue;
        }
        if held_stale.contains(&sealing.wire_key(&floor.key)?) {
            continue;
        }
        let base = bases.iter().find(|base| base.key.record_id == id).cloned();
        let stored = local.records.iter().find(|record| record.record_id == id);
        let op = match (copy.deleted, stored) {
            (false, Some(stored)) if stored.standing != Standing::Syncs => continue,
            (false, Some(stored)) => PendingOp::Write {
                fields: stored.fields.clone(),
                patch: stored.fields.clone(),
            },
            (true, None) if base.is_some() => PendingOp::Delete,
            _ => continue,
        };
        out.push(Pending {
            key: floor.key.clone(),
            base,
            op,
            wire_id: None,
        });
    }
    Ok(out)
}

// What a refusal of a sealed write is remembered by: the plaintext change and the key version it went up under, so a
// rotation sends it again.
pub(super) fn sealed_print(pending: &Pending, kv: Version) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(fingerprint(&pending.change()));
    hasher.update(kv.get().to_be_bytes());
    hasher.finalize().into()
}

pub(in crate::service) fn next_rv(copy: Option<&FloorCopy>, kv: Version) -> Option<Version> {
    match copy {
        Some(copy) if copy.kv == kv => copy.rv.next().ok(),
        // A copy under a newer version than this device writes under is one it cannot go past yet.
        Some(copy) if copy.kv > kv => None,
        _ => Some(Version::FIRST),
    }
}

// The fields as they go up: with the marker a move sets on its create, else the floor's, sealed again inside them
// (0114, Moves).
fn with_marker(mut fields: Value, patch: &Value, copy: Option<&FloorCopy>) -> Value {
    let held = patch.get(move_marker::MEMBER).cloned().or_else(|| {
        copy.and_then(|copy| copy.fields.as_ref())
            .and_then(|fields| fields.get(move_marker::MEMBER))
            .cloned()
    });
    if let (Some(marker), Value::Object(members)) = (held, &mut fields)
        && !members.contains_key(move_marker::MEMBER)
    {
        members.insert(move_marker::MEMBER.to_owned(), marker);
    }
    fields
}

impl ServiceSync {
    // Seals each change under `kv`; a device that cannot seal sends none of them and they wait (0114, Writing).
    pub(super) async fn seal_records(
        &self,
        ctx: &mut PassCtx,
        pending: Vec<Pending>,
        floors: &HashMap<String, SealedFloorRow>,
        kv: Version,
    ) -> Result<Vec<Pending>, SyncError> {
        let Some(sealing) = ctx.sealing.clone() else {
            return Ok(Vec::new());
        };
        let mut kept = Vec::new();
        let mut asked = Vec::new();
        let mut plain = Vec::new();
        for pending in pending {
            let copy = floors.get(&pending.key.record_id).and_then(|floor| floor.copy.as_ref());
            let Some(rv) = next_rv(copy, kv) else {
                tracing::debug!("a sealed record waits for the next key version");
                continue;
            };
            let body = match &pending.op {
                PendingOp::Write { fields, patch } => RecordBody::Fields(with_marker(fields.clone(), patch, copy)),
                PendingOp::Delete => RecordBody::Deleted,
            };
            let wire_id = sealing.ids.wire_id(&pending.key.kind, &pending.key.record_id)?;
            let print = sealed_print(&pending, kv);
            asked.push(RecordToSeal {
                kind: pending.key.kind.clone(),
                wire_id: wire_id.clone(),
                local_id: pending.key.record_id.clone(),
                rv,
                body: body.clone(),
            });
            plain.push((wire_id, rv, body, print));
            kept.push(pending);
        }
        if kept.is_empty() {
            return Ok(Vec::new());
        }
        self.check_stop()?;
        let sealed = match self.keys.seal_personal_records(kv, asked).await {
            Ok(sealed) => sealed,
            Err(error @ (SyncError::Keys(_) | SyncError::NotAllowed { .. } | SyncError::Locked { .. })) => {
                tracing::debug!(code = error.code(), "personal records wait for keys that seal them");
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };
        if sealed.len() != kept.len() {
            return Err(SyncError::Malformed { what: "sealed records" });
        }
        let mut out = Vec::with_capacity(kept.len());
        for ((mut pending, (wire_id, rv, body, print)), sealed) in kept.into_iter().zip(plain).zip(sealed) {
            ctx.sealed_prints.insert(pending.key.clone(), print);
            ctx.sealed_sent.insert(
                pending.key.clone(),
                SentPlain {
                    kv,
                    rv,
                    wire_id: wire_id.clone(),
                    body,
                    digest: sealed.digest,
                },
            );
            pending.op = PendingOp::Write {
                fields: sealed.fields.clone(),
                patch: sealed.fields,
            };
            pending.wire_id = Some(wire_id);
            out.push(pending);
        }
        Ok(out)
    }
}

// The floor a write that went up with no answer yet leaves: what it held, and the write's revision and digest.
pub(in crate::service) fn sent_floor(
    key: &RecordKey,
    held: Option<SealedFloorRow>,
    sent: &SentPlain,
) -> SealedFloorRow {
    SealedFloorRow {
        key: key.clone(),
        copy: held.and_then(|held| held.copy),
        sent: Some(crate::api::state::SentRecord {
            kv: sent.kv,
            rv: sent.rv,
            digest: sent.digest,
        }),
    }
}

// The floor an applied write leaves: this device's own copy at the revision sent.
pub(super) fn applied_floor(key: &RecordKey, held: Option<SealedFloorRow>, sent: &SentPlain) -> SealedFloorRow {
    let last_fields = held.and_then(|held| held.copy).and_then(|copy| copy.fields);
    let (deleted, fields) = match &sent.body {
        RecordBody::Fields(fields) => (false, Some(fields.clone())),
        RecordBody::Deleted => (true, last_fields),
    };
    SealedFloorRow {
        key: key.clone(),
        copy: Some(FloorCopy {
            kv: sent.kv,
            rv: sent.rv,
            wrote: true,
            deleted,
            fields,
        }),
        sent: None,
    }
}

// The base an applied sealed write leaves: its plaintext, or a deletion's tombstone, so the diff reads it as any base.
pub(super) fn applied_base(base: &mut BaseRow, sent: &SentPlain) {
    match &sent.body {
        RecordBody::Fields(fields) => {
            base.deleted = None;
            base.fields = Some(store_fields(fields));
        }
        RecordBody::Deleted => {
            base.deleted = Some(crate::api::transport::DeletedReason::User);
            base.fields = None;
        }
    }
}
