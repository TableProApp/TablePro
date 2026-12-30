// Rotation (0056, Account flows): a device X, with R typed, moves the account from `av` to `av + 1`, keeping itself
// and only the own-device pins the person ticked. The account objects come from the one builder every account change
// set uses; the personal and history keys move to their next versions with rings, so old data stays readable.

use std::sync::Arc;

use tablepro_keys::KeysError;
use tablepro_keys::body::KeyObject;
use tablepro_keys::cert::CertKind;
use tablepro_keys::encoding::{KeyDeviceId, KeyPurpose, Version};
use tablepro_keys::keys::{AccountKeys, DeviceKeys, Ed25519Public, ScopeKey};
use tablepro_keys::recovery::RecoveryKey;
use tablepro_keys::scope_key::Start;

use crate::api::error::SyncError;
use crate::api::key_flows::{AccountDevice, ReviewedDevice};
use crate::api::state::{KeyDevicePinRow, Row, RowRange, StateTxn, Table};
use crate::api::transport::{DpopKey, RowKeyDevice};
use crate::keys::{AccountObjectsPlan, KeptDevice, KeyService, ScopeKeyPlan};

// The personal or history key in force before the rotation, which the next version's ring seals.
pub(crate) struct CurrentKey {
    pub purpose: KeyPurpose,
    pub version: Version,
    pub key: ScopeKey,
}

pub(crate) struct Rotation<'a> {
    pub av: Version,
    pub recovery: &'a RecoveryKey,
    // X's device keys: they sign every `account` wrap and prove the push.
    pub rotating: &'a DeviceKeys,
    pub kept: &'a [KeptDevice],
    pub current: &'a [CurrentKey],
}

pub(crate) struct Built {
    pub av: Version,
    pub keys: AccountKeys,
    pub objects: Vec<KeyObject>,
    // The personal and history keys it moves to, which a second change in a row starts from.
    pub current: Vec<CurrentKey>,
}

impl Built {
    pub fn proof(&self, rotating: &DeviceKeys) -> DpopKey {
        DpopKey(Arc::new(rotating.dsk.clone()))
    }
}

// R gives the account's IK; another R, another account's or one a replace retired, gives another.
pub(crate) fn check_recovery_key(
    service: &KeyService,
    recovery: &RecoveryKey,
    ik: &Ed25519Public,
) -> Result<tablepro_keys::keys::Ed25519Seed, SyncError> {
    let seed = recovery.identity_seed(service.origin(), service.account())?;
    if seed.public()? != *ik {
        return Err(SyncError::WrongRecoveryKey);
    }
    Ok(seed)
}

// A device as a review lists it, under the row that holds it. A key device no row holds was removed or signed out, so
// only a compared one a row holds, not lost, can be kept; this device stays whatever is ticked.
pub(crate) fn reviewed_device(
    mut device: AccountDevice,
    rows: &[RowKeyDevice],
    lost: &[KeyDeviceId],
) -> ReviewedDevice {
    let row = rows.iter().find(|row| row.key_device == device.key_device);
    if let Some(row) = row {
        device.device.get_or_insert_with(|| row.device.clone());
    }
    let can_keep = device.compared && !device.this_device && row.is_some() && !lost.contains(&device.key_device);
    ReviewedDevice {
        keep_by_default: can_keep,
        can_keep,
        device,
    }
}

// The certified key devices no row holds, other than this device's: each one went with a removed or signed-out row.
pub(crate) fn on_no_row(devices: &[AccountDevice], rows: &[RowKeyDevice]) -> Vec<KeyDeviceId> {
    devices
        .iter()
        .filter(|device| !device.this_device && !rows.iter().any(|row| row.key_device == device.key_device))
        .map(|device| device.key_device)
        .collect()
}

// The devices a rotation keeps: X itself, and only own-device pins, never a certificate's keys.
pub(crate) async fn kept_devices(
    txn: &mut dyn StateTxn,
    rotating: &DeviceKeys,
    keep: &[KeyDeviceId],
) -> Result<Vec<KeptDevice>, SyncError> {
    let pins: Vec<KeyDevicePinRow> = txn
        .scan(&RowRange::Table(Table::KeyDevicePins))
        .await?
        .into_iter()
        .filter_map(|row| match row {
            Row::KeyDevicePin(pin) => Some(pin),
            _ => None,
        })
        .collect();
    let mut kept = vec![KeptDevice::of(rotating)?];
    for key_device in keep.iter().filter(|key_device| **key_device != rotating.key_device) {
        let pin = pins
            .iter()
            .find(|pin| pin.key_device == *key_device)
            .ok_or(KeysError::NotCompared)?;
        if kept.iter().any(|device| device.key_device == pin.key_device) {
            continue;
        }
        kept.push(KeptDevice {
            key_device: pin.key_device,
            dek: pin.dek,
            dsk: pin.dsk,
        });
    }
    Ok(kept)
}

impl KeyService {
    // The rotation change set at `av + 1`: the certificate under IK, the blob under R, a device certificate and an
    // `account` wrap for each kept device, and the next personal and history versions with their wraps and rings.
    pub(crate) fn build_rotation(&self, rotation: &Rotation<'_>) -> Result<Built, SyncError> {
        let ik = rotation.recovery.identity_seed(self.origin(), self.account())?;
        let av = rotation.av.next()?;
        let keys = AccountKeys::generate()?;
        let mut objects = self.account_objects(&AccountObjectsPlan {
            av,
            kind: CertKind::GenesisOrRotation,
            ik: &ik,
            endorsing_ik: None,
            recovery: rotation.recovery,
            keys: &keys,
            devices: rotation.kept,
            wrapper: Some(rotation.rotating),
        })?;
        let mut moved = Vec::with_capacity(2);
        for purpose in [KeyPurpose::Personal, KeyPurpose::History] {
            let current = rotation
                .current
                .iter()
                .find(|current| current.purpose == purpose)
                .ok_or(SyncError::Unknown {
                    what: "the personal or history key in force",
                })?;
            let next = ScopeKey::generate()?;
            let plan = ScopeKeyPlan {
                version: current.version.next()?,
                key: &next,
                start: Start::Next,
                previous: Some(&current.key),
            };
            objects.extend(self.personal_version_objects(purpose, &plan, av, &keys, rotation.rotating.key_device)?);
            moved.push(CurrentKey {
                purpose,
                version: plan.version,
                key: next,
            });
        }
        Ok(Built {
            av,
            keys,
            objects,
            current: moved,
        })
    }

    // The keys in force on an approved device, through the personal helpers.
    pub(crate) async fn current_keys(&self, txn: &mut dyn StateTxn) -> Result<Vec<CurrentKey>, SyncError> {
        let mut current = Vec::new();
        for purpose in [KeyPurpose::Personal, KeyPurpose::History] {
            let held = self
                .current_personal(txn, purpose)
                .await?
                .ok_or(SyncError::NotAllowed {
                    what: "rotate without the personal and history keys in force",
                })?;
            let version = held.record.key.version;
            current.push(CurrentKey {
                purpose,
                version,
                key: self.personal_key(txn, purpose, version).await?,
            });
        }
        Ok(current)
    }
}
