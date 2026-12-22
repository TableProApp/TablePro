// How personal data arriving on the service meets the device's records in its first snapshot (0054, Moving between
// providers): from iCloud, against the copy both providers last shared, with the move marker written by the first
// mover; from no provider, as a refill of the kinds only the personal scope holds, where the server's copy wins; and
// back after Off, against the bases the file kept (0104).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use tablepro_records::move_marker::{MEMBER, MoveMarker};
use tablepro_records::record_id::shortened;

use crate::api::ids::{ChangeTag, RecordKey, ScopeName};
use crate::api::state::{BaseRow, Provider};
use crate::cloudkit::modify::IcloudCopy;
use crate::engine::{Pending, PendingOp};

pub(crate) enum Arrival {
    FromIcloud(Box<FromIcloud>),
    FirstUpload,
    // TablePro Sync chosen again after Off, over the personal bases the service file kept (0104).
    Resume,
}

pub(crate) struct FromIcloud {
    // This device's CloudKit bases, by the ids the zone names records with (0052, Long ids).
    bases: HashMap<RecordKey, BaseRow>,
    // Every record a full fetch found in the zone; None when the zone could not be read.
    listed: Option<HashSet<RecordKey>>,
    // The deletions the zone sent this device's passes, which stand in for a listing the move could not make (0086).
    deleted: HashSet<RecordKey>,
    // The connections this device kept off sync, by the file's standing rows.
    kept_off: std::collections::BTreeSet<uuid::Uuid>,
    // The markers the service's copies carried, by the service's ids, as the snapshot found them.
    markers: Mutex<HashMap<RecordKey, MoveMarker>>,
}

// The id the zone names a service record by.
fn in_zone(key: &RecordKey) -> Option<RecordKey> {
    let kind = key.kind.known()?;
    Some(RecordKey::new(
        ScopeName::Personal,
        kind,
        shortened(kind, key.record_id.clone()),
    ))
}

impl Arrival {
    pub(crate) fn from_icloud(copy: IcloudCopy) -> Self {
        Self::FromIcloud(Box::new(FromIcloud {
            bases: copy
                .bases
                .into_iter()
                .filter(|base| base.deleted.is_none())
                .map(|base| (base.key.clone(), base))
                .collect(),
            listed: copy.listed.map(|listed| listed.into_iter().collect()),
            deleted: copy.deleted.into_iter().collect(),
            kept_off: copy.kept_off,
            markers: Mutex::default(),
        }))
    }

    // The provider the personal data comes from; None for a first upload.
    pub(crate) const fn from(&self) -> Option<Provider> {
        match self {
            Self::FromIcloud(_) => Some(Provider::ICloud),
            Self::FirstUpload | Self::Resume => None,
        }
    }

    // A field both the device and the server changed since the base waits for the person.
    pub(crate) const fn contests(&self) -> bool {
        matches!(self, Self::Resume)
    }

    fn icloud(&self) -> Option<&FromIcloud> {
        match self {
            Self::FromIcloud(icloud) => Some(icloud.as_ref()),
            Self::FirstUpload | Self::Resume => None,
        }
    }

    // A move from iCloud merges against the copy both providers last shared, whatever refills the stores owe. A first
    // upload refills by the per-kind marks it wrote.
    pub(crate) const fn meets_its_own_bases(&self) -> bool {
        matches!(self, Self::FromIcloud(_))
    }

    // This device's CloudKit base of a service record, as the merge's base. Its tag is CloudKit's, which no service
    // copy ever matches, so the snapshot always merges against it.
    pub(crate) fn icloud_base(&self, key: &RecordKey) -> Option<BaseRow> {
        let base = self.icloud()?.bases.get(&in_zone(key)?)?;
        Some(BaseRow {
            key: key.clone(),
            ..base.clone()
        })
    }

    pub(crate) fn marked(&self, key: &RecordKey, marker: MoveMarker) {
        if let Some(icloud) = self.icloud() {
            icloud
                .markers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.clone(), marker);
        }
    }

    pub(crate) fn marker(&self, key: &RecordKey) -> Option<MoveMarker> {
        self.icloud()?
            .markers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    // A move with no zone listing, as one without the last iCloud pass, cannot tell whether this device's CloudKit copy
    // is older or newer than the one the first mover marked. Its own changes are only what differs from that copy, so
    // a record whose base is another copy than the marker's meets the service against the base.
    pub(crate) fn meets_own_base(&self, key: &RecordKey, marker: &MoveMarker) -> bool {
        let Some(icloud) = self.icloud().filter(|icloud| icloud.listed.is_none()) else {
            return false;
        };
        in_zone(key)
            .and_then(|named| icloud.bases.get(&named))
            .is_some_and(|base| matches!(&base.tag, ChangeTag::CloudKit(system_fields) if !marker.names(system_fields)))
    }

    // The zone no longer lists a record another device moved: a device still on iCloud deleted it since. With no
    // listing, the zone sent this device its deletion, and nothing of the record since.
    pub(crate) fn gone(&self, key: &RecordKey) -> bool {
        let (Some(icloud), Some(named)) = (self.icloud(), in_zone(key)) else {
            return false;
        };
        match &icloud.listed {
            Some(listed) => !listed.contains(&named),
            None => icloud.deleted.contains(&named) && !icloud.bases.contains_key(&named),
        }
    }

    // A record the store no longer holds was deleted on iCloud: gone from the zone since another device moved it, as a
    // listing or the deletions the zone sent this device show (0086), or this device's own deletion by its CloudKit
    // base, unless it stays on the device.
    pub(crate) fn deleted_on_icloud(&self, key: &RecordKey) -> bool {
        !self.kept_here(key) && (self.gone(key) || self.deleted_here(key))
    }

    // This device's CloudKit base names the record: its store held it, so its absence there is this device's deletion,
    // unless the record, or the connection it belongs to, stays on the device (0054, Rules for both providers).
    pub(crate) fn deleted_here(&self, key: &RecordKey) -> bool {
        self.icloud()
            .zip(in_zone(key))
            .is_some_and(|(icloud, named)| icloud.bases.contains_key(&named))
    }

    // The record, or the connection it belongs to, stays on the device, by the iCloud file's standing: no deletion of
    // it is inferred, from the zone or from the bases (0054, Rules for both providers).
    pub(crate) fn kept_here(&self, key: &RecordKey) -> bool {
        let (Some(icloud), Some(kind)) = (self.icloud(), key.kind.known()) else {
            return false;
        };
        let connection = if kind == tablepro_records::Kind::Connection {
            uuid::Uuid::parse_str(&key.record_id).ok()
        } else {
            in_zone(key)
                .and_then(|named| icloud.bases.get(&named))
                .and_then(|base| base.fields.as_ref())
                .and_then(|fields| crate::engine::owner(kind, fields))
        };
        connection.is_some_and(|connection| icloud.kept_off.contains(&connection))
    }

    // The first device that moves a record creates it on the service with the marker of the CloudKit base it moved
    // from, in the patch only, so the base this device keeps never holds it. A copy the service already holds keeps the
    // marker it has, or none, so no later mover replaces the first one's.
    pub(crate) fn mark(&self, pending: &mut [Pending]) {
        let Some(icloud) = self.icloud() else {
            return;
        };
        let markers = icloud.markers.lock().unwrap_or_else(PoisonError::into_inner);
        for change in pending.iter_mut() {
            if change.base.is_some() || markers.contains_key(&change.key) {
                continue;
            }
            let PendingOp::Write { patch, .. } = &mut change.op else {
                continue;
            };
            let Some(base) = in_zone(&change.key).and_then(|named| icloud.bases.get(&named)) else {
                continue;
            };
            let (ChangeTag::CloudKit(system_fields), Some(fields), Some(kind)) =
                (&base.tag, &base.fields, change.key.kind.known())
            else {
                continue;
            };
            if let Value::Object(members) = patch {
                members.insert(
                    MEMBER.to_owned(),
                    MoveMarker::of(kind, fields, system_fields).to_value(),
                );
            }
        }
    }
}
