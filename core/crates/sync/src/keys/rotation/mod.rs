// `DeviceFlows` (0056, Account flows: Rotation, Removing a device, Recovery). Nothing rotates until R is typed; the
// rotation keeps only this device and the own-device pins the person ticked; each team is then rotated without the
// members the review marked, and the choices stay in `key_pending` until every team rotation is written.

mod account_rotation;
mod plan;
mod recovery;
mod removal;
mod review;
mod second_change;
mod team_steps;

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_keys::keys::DeviceKeys;
use tablepro_keys::recovery::RecoveryKey;

use self::account_rotation::{Resent, Standing};
pub(crate) use self::plan::reviewed_device;
use self::plan::{Rotation, check_recovery_key, on_no_row};
use self::removal::RemovalDraft;
use self::review::TeamSteps;
use super::{HeldDeviceKeys, KeyService};
use crate::api::error::SyncError;
use crate::api::ids::DeviceRowId;
use crate::api::key_flows::{
    AccountDevice, DeviceFlows, DraftId, KeyNoticeKind, RemovalReview, ReviewedDevice, ReviewedMember,
};
use crate::api::state::{KeyPendingRow, PendingFlow, Row, RowKey, RowRange, StateTxn, Table};
use crate::api::transport::{ClearedKeyDevice, TransportError};

// Whether the account rotation whose `key_pending` state this is still has to rotate `team`. A state this build cannot
// read holds the team back, as the flow would.
pub(crate) fn rotation_still_rotates(state: &[u8], team: TeamId) -> bool {
    TeamSteps::decode(state)
        .ok()
        .is_none_or(|steps| steps.still_rotates(team))
}

// The members the flow whose `key_pending` state this is marked in `team` and still owes it a rotation without. A
// state this build cannot read names none it can use.
pub(crate) fn marks_owed(state: &[u8], team: TeamId) -> Vec<AccountId> {
    TeamSteps::decode(state)
        .ok()
        .filter(|steps| !steps.done.contains(&team))
        .map(|steps| steps.removals_for(team))
        .unwrap_or_default()
}

fn recovery_key(text: &SecretString) -> Result<RecoveryKey, SyncError> {
    Ok(RecoveryKey::parse(text.expose_secret())?)
}

#[async_trait]
impl DeviceFlows for KeyService {
    // A list whose rows did not load fails whole: a key device it named under no row would read as removed, and its
    // removal would then leave a row that still holds it (0102).
    async fn account_devices(&self) -> Result<Vec<AccountDevice>, SyncError> {
        let rows = self.transport().rows_with_key_devices().await?;
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        self.devices_of_account(txn.as_mut(), &rows).await
    }

    async fn certified_key_devices(&self) -> Result<Vec<KeyDeviceId>, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        match self.own_account(txn.as_mut()).await? {
            Some(own) => self.certified_devices(txn.as_mut(), own.av).await,
            None => Ok(Vec::new()),
        }
    }

    fn is_this_device(&self, device: &DeviceRowId) -> bool {
        self.device_row() == device
    }

    async fn row_key_device(&self, device: DeviceRowId) -> Result<Option<KeyDeviceId>, SyncError> {
        let rows = self.transport().rows_with_key_devices().await?;
        Ok(rows
            .into_iter()
            .find(|row| row.device == device)
            .map(|row| row.key_device))
    }

    async fn remove_device_row(&self, device: DeviceRowId) -> Result<Option<KeyDeviceId>, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        {
            let mut txn = self.begin().await?;
            self.approved_device_account(txn.as_mut(), "remove a device").await?;
        }
        // Read again right before the row goes, since it may have been approved while the person confirmed. The
        // server checks the read under the row's lock and says what it cleared, so an approval between the read and the
        // removal answers `key_device_changed`, and the row is read once more. A server from before `Key-Device` checks
        // nothing and says nothing, so the read stands (E2E F38, 0087).
        let mut expected = self.row_key_device(device.clone()).await?;
        let removed = self
            .transport()
            .remove_device_row(device.clone(), expected, self.dpop_key().await?)
            .await;
        let cleared = match removed {
            Err(TransportError::KeyDeviceChanged) => {
                expected = self.row_key_device(device.clone()).await?;
                self.transport()
                    .remove_device_row(device.clone(), expected, self.dpop_key().await?)
                    .await?
            }
            removed => removed?,
        };
        let held = match cleared {
            ClearedKeyDevice::Said(held) => held,
            ClearedKeyDevice::NotSaid => expected,
        };
        self.raise_notice(KeyNoticeKind::DeviceRemoved { device })?;
        self.hooks().pass_soon();
        Ok(held)
    }

    async fn begin_removal(
        &self,
        recovery_key_text: SecretString,
        lost: Vec<KeyDeviceId>,
    ) -> Result<RemovalReview, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let recovery = recovery_key(&recovery_key_text)?;
        {
            let mut txn = self.begin().await?;
            let own = self.approved_device_account(txn.as_mut(), "remove a device").await?;
            check_recovery_key(self, &recovery, &own.ik)?;
        }
        let rows = self.transport().rows_with_key_devices().await?;
        // Only a row's removal or sign-out takes a key device off the server, so one a row still holds is not lost:
        // taking it as lost would change the keys and leave the row, its tokens and its team reads in place (0102).
        if lost
            .iter()
            .any(|key_device| rows.iter().any(|row| row.key_device == *key_device))
        {
            return Err(SyncError::KeyDeviceHeld);
        }
        let mut txn = self.begin().await?;
        let devices = self.devices_of_account(txn.as_mut(), &rows).await?;
        // Every key device of a removed row goes, one from before its sign-out too, and so does a signed-out row's.
        let mut lost = lost;
        for key_device in on_no_row(&devices, &rows) {
            if !lost.contains(&key_device) {
                lost.push(key_device);
            }
        }
        // One whose newer certificate this build does not read is no device it can keep, so the review says it asks for
        // approval again (0051, Key suites).
        let unread: Vec<AccountDevice> = self
            .devices_past_this_suite(txn.as_mut())
            .await?
            .into_iter()
            .filter(|key_device| {
                rows.iter().any(|row| row.key_device == *key_device)
                    && !devices.iter().any(|device| device.key_device == *key_device)
            })
            .map(|key_device| AccountDevice {
                key_device,
                device: None,
                requested_by: None,
                name: None,
                platform: None,
                added_at_us: None,
                this_device: false,
                compared: false,
            })
            .collect();
        let devices: Vec<ReviewedDevice> = devices
            .into_iter()
            .chain(unread)
            .map(|device| reviewed_device(device, &rows, &lost))
            .collect();
        let keepable = devices
            .iter()
            .filter(|reviewed| reviewed.can_keep)
            .map(|reviewed| reviewed.device.key_device)
            .collect();
        let members = self.removal_review(txn.as_mut(), &lost).await?;
        let review = self.drafts().put(RemovalDraft {
            recovery,
            lost,
            keepable,
            members: members.clone(),
        })?;
        Ok(RemovalReview {
            review,
            devices,
            members,
        })
    }

    async fn finish_removal(
        &self,
        review: DraftId,
        keep: Vec<KeyDeviceId>,
        remove: Vec<ReviewedMember>,
    ) -> Result<(), SyncError> {
        let av = self.removal_rotation(review, &keep, &remove).await?;
        self.team_steps_now(av).await
    }

    async fn recover(&self, recovery_key_text: SecretString) -> Result<(), SyncError> {
        let av = self.recovery_rotation(&recovery_key_text).await?;
        self.team_steps_now(av).await
    }

    // The rotation's own flow, then what Sign Out or a takeover kept of one at that `av` (0100).
    async fn resume_rotation(&self, av: Version) -> Result<(), SyncError> {
        self.team_steps(PendingFlow::AccountRotation { av }).await?;
        self.team_steps(PendingFlow::OwedTeamSteps { av }).await
    }
}

impl KeyService {
    async fn recovery_rotation(&self, recovery_key_text: &SecretString) -> Result<Version, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let recovery = recovery_key(recovery_key_text)?;
        let mut txn = self.begin().await?;
        self.forget_lost_rotation(txn.as_mut()).await?;
        // Also a device stopped on its personal key or with no anchor, which R clears as an approval would.
        if !self.may_ask_again(txn.as_mut()).await? {
            return Err(SyncError::NotAllowed {
                what: "recover a device that holds the account's keys",
            });
        }
        // A request still open, or an approval whose device key switch is owed, needs the pending device keys a
        // recovery would draw over.
        if self.asking(txn.as_mut()).await? || self.switch_owed(txn.as_mut()).await? {
            return Err(SyncError::NotAllowed {
                what: "recover while an approval of this device is open",
            });
        }
        let recovered = self.read_with_recovery_key(txn.as_mut(), &recovery).await?;
        txn.commit().await?;
        self.check_keys_restored(recovered.certificate.av).await?;
        let av = recovered.certificate.av.next()?;
        // An earlier recovery whose answer was lost goes up again, the same objects, before a new one; one a pull
        // already brought back is adopted. Either way no second rotation stands in for it.
        if let Resent::Applied = self.push_own_candidates(av).await? {
            return self.second_change(av).await;
        }
        let flow = PendingFlow::AccountRotation { av };
        let earlier = {
            let mut txn = self.begin().await?;
            match txn.get(&RowKey::KeyPending(flow)).await? {
                Some(Row::KeyPending(row)) => Some(TeamSteps::decode(&row.state)?),
                _ => None,
            }
        };
        if let Some(steps) = &earlier
            && self.rotation_standing_locked(av, steps).await? == Standing::Ours
        {
            return self.second_change(av).await;
        }
        // A recovery that stopped after storing the keys R opened still names them.
        let opened_before = earlier.as_ref().and_then(|steps| steps.opened);
        let opened = (opened_before == Some(recovered.certificate.av)
            || self.account_keys(recovered.certificate.av).await?.is_none())
        .then_some(&recovered.keys);
        // It compared with no device, so the rotation keeps only itself, under new device keys. These and the keys R
        // opened on a device that did not hold them go if the recovery never applies: the flow names them before they
        // are stored, so a crash between the two leaves nothing it does not name.
        let device = DeviceKeys::generate()?;
        let mut txn = self.begin().await?;
        if self.rotation_pending(txn.as_mut()).await? {
            self.hooks().pass_soon();
            return Err(SyncError::NotAllowed {
                what: "recover while an earlier rotation settles",
            });
        }
        let mut steps = self.carried_steps(txn.as_mut()).await?;
        steps.ik = Some(recovered.certificate.ik);
        steps.opened = opened.map(|_| recovered.certificate.av);
        steps.drawn = Some(device.key_device);
        txn.put(Row::KeyPending(KeyPendingRow {
            flow: PendingFlow::AccountRotation { av },
            state: steps.encode(),
        }))
        .await?;
        txn.commit().await?;
        let held = self.device_keys().await?;
        self.store_device_keys(&HeldDeviceKeys {
            current: held.current.clone(),
            pending: Some(device.clone()),
        })
        .await?;
        let kept = [super::KeptDevice::of(&device)?];
        let rotation = Rotation {
            av: recovered.certificate.av,
            recovery: &recovery,
            rotating: &device,
            kept: &kept,
            current: &recovered.current,
        };
        let av = self.rotate_account(&rotation, &steps, Some(held), opened).await?;
        self.clear_unanchored();
        Ok(av)
    }

    // The devices the account certifies at its current `av`, each under that `av`'s ASK, and the row that holds each
    // as `rows` read it.
    async fn devices_of_account(
        &self,
        txn: &mut dyn StateTxn,
        rows: &[crate::api::transport::RowKeyDevice],
    ) -> Result<Vec<AccountDevice>, SyncError> {
        let own = self.own_account(txn).await?;
        let this = self.device_keys().await?.current.map(|keys| keys.key_device);
        let pins: Vec<KeyDeviceId> = txn
            .scan(&RowRange::Table(Table::KeyDevicePins))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::KeyDevicePin(pin) => Some(pin.key_device),
                _ => None,
            })
            .collect();
        let Some(own) = own else {
            return Ok(Vec::new());
        };
        let requesting = self.requesting_rows(txn).await?;
        let mut devices = Vec::new();
        for key_device in self.certified_devices(txn, own.av).await? {
            let row = rows.iter().find(|row| row.key_device == key_device);
            devices.push(AccountDevice {
                key_device,
                device: if Some(key_device) == this {
                    Some(self.device_row().clone())
                } else {
                    row.map(|row| row.device.clone())
                },
                requested_by: requesting.get(&key_device).cloned(),
                name: None,
                platform: None,
                added_at_us: None,
                this_device: Some(key_device) == this,
                compared: pins.contains(&key_device),
            });
        }
        Ok(devices)
    }
}

// The `av`s this device's account rotation flows wait at, lowest first.
async fn rotation_flows(txn: &mut dyn StateTxn) -> Result<Vec<Version>, SyncError> {
    let mut avs: Vec<Version> = txn
        .scan(&RowRange::Table(Table::KeyPending))
        .await?
        .iter()
        .filter_map(|row| match row {
            Row::KeyPending(KeyPendingRow {
                flow: PendingFlow::AccountRotation { av },
                ..
            }) => Some(*av),
            _ => None,
        })
        .collect();
    avs.sort_unstable();
    Ok(avs)
}

// Own-device pins only of the devices a rotation kept.
async fn prune_device_pins(txn: &mut dyn StateTxn, kept: &[KeyDeviceId]) -> Result<(), SyncError> {
    for row in txn.scan(&RowRange::Table(Table::KeyDevicePins)).await? {
        if let Row::KeyDevicePin(pin) = row
            && !kept.contains(&pin.key_device)
        {
            txn.delete(&RowKey::KeyDevicePin(pin.key_device)).await?;
        }
    }
    Ok(())
}
