// `DeviceFlows` (0056, Account flows: Rotation, Removing a device, Recovery). Nothing rotates until R is typed; the
// rotation keeps only this device and the own-device pins the person ticked; each team is then rotated without the
// members the review marked, and the choices stay in `key_pending` until every team rotation is written.

mod plan;
mod recovery;
mod review;

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::cert::{AccountCertificate, IkChange};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, TeamId, Version, WrapPurpose};
use tablepro_keys::keys::{AccountKeys, DeviceKeys, Signature};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::recovery::RecoveryKey;

pub(crate) use self::plan::reviewed_device;
use self::plan::{Rotation, check_recovery_key, kept_devices, on_no_row};
use self::review::TeamSteps;
use super::approval::{Pushed, pushed};
use super::{HeldDeviceKeys, KeyService, create_change};
use crate::api::error::SyncError;
use crate::api::ids::{DeviceRowId, ScopeName};
use crate::api::key_flows::{
    AccountDevice, DeviceFlows, DraftId, KeyNoticeKind, RemovalReview, ReviewedDevice, ReviewedMember, TeamFlows,
    TeamKeys,
};
use crate::api::state::{
    KeyPendingRow, KeyVersionRow, KeyVersionState, KeysSettled, PendingFlow, Row, RowKey, RowRange, StateTxn, Table,
};
use crate::api::transport::{ClearedKeyDevice, RejectedCode, TransportError};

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

// What a removal holds between the review and the rotation: R, the lost devices, those it offered to keep and the
// members it listed.
struct RemovalDraft {
    recovery: RecoveryKey,
    lost: Vec<KeyDeviceId>,
    keepable: Vec<KeyDeviceId>,
    members: Vec<ReviewedMember>,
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
        let devices: Vec<ReviewedDevice> = devices
            .into_iter()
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
    // The account part of a removal, under the serial lock; the team steps take it themselves around each write, so
    // the team flows they call can take it too.
    async fn removal_rotation(
        &self,
        review: DraftId,
        keep: &[KeyDeviceId],
        remove: &[ReviewedMember],
    ) -> Result<Version, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let draft: RemovalDraft = self.drafts().take(review)?;
        if keep.iter().any(|device| draft.lost.contains(device)) {
            return Err(SyncError::NotAllowed {
                what: "keep a lost device",
            });
        }
        if !remove.iter().all(|member| draft.members.contains(member)) {
            return Err(SyncError::Unknown {
                what: "reviewed member",
            });
        }
        let mut txn = self.begin().await?;
        let own = self.approved_device_account(txn.as_mut(), "remove a device").await?;
        check_recovery_key(self, &draft.recovery, &own.ik)?;
        for device in keep {
            if *device == own.device.key_device || draft.keepable.contains(device) {
                continue;
            }
            // One never compared is refused as it always was; a compared one the review did not offer, as no row
            // holds it, is refused too.
            if txn.get(&RowKey::KeyDevicePin(*device)).await?.is_none() {
                return Err(tablepro_keys::KeysError::NotCompared.into());
            }
            return Err(SyncError::NotAllowed {
                what: "keep a device the review did not offer",
            });
        }
        drop(txn);
        // Another device may have removed a row, or one signed out, while the review was open.
        let rows = self.transport().rows_with_key_devices().await?;
        if keep
            .iter()
            .any(|device| *device != own.device.key_device && !rows.iter().any(|row| row.key_device == *device))
        {
            return Err(SyncError::NotAllowed {
                what: "keep a device no row holds any more",
            });
        }
        // A rotation this device pushed and never heard the end of goes up again first, the same objects: a new one
        // must never stand in for one that applied (0054, `key_objects`). One that applied and already does what this
        // review asks, as the same removal tried again after a lost answer does, is this removal (0102).
        let earlier = own.av.next()?;
        if let Resent::Applied = self.push_own_candidates(earlier).await? {
            if self
                .removal_done_by(earlier, own.device.key_device, keep, remove)
                .await?
            {
                return Ok(earlier);
            }
            return Err(SyncError::EarlierChangeApplied);
        }
        let mut txn = self.begin().await?;
        // Only an earlier rotation whose account change set has not settled holds a removal back. Team steps an earlier
        // one still owes, stuck ones included, carry into this one: removing a lost device with R always works (D7).
        if self.rotation_pending(txn.as_mut()).await? {
            self.hooks().pass_soon();
            return Err(SyncError::NotAllowed {
                what: "remove a device while an earlier rotation settles",
            });
        }
        let mut steps = self.carried_steps(txn.as_mut()).await?;
        steps.ik = Some(own.ik);
        for member in remove {
            if !steps.remove.contains(&(member.team, member.account)) {
                steps.remove.push((member.team, member.account));
            }
        }
        let kept = kept_devices(txn.as_mut(), &own.device, keep).await?;
        let current = self.current_keys(txn.as_mut()).await?;
        // The flow is named before its account keys are stored, as a recovery names what it draws: a cut-off before
        // the candidates commit leaves a flow with nothing to push, which a resume ends as gone with those keys.
        txn.put(Row::KeyPending(KeyPendingRow {
            flow: PendingFlow::AccountRotation { av: own.av.next()? },
            state: steps.encode(),
        }))
        .await?;
        txn.commit().await?;
        let rotation = Rotation {
            av: own.av,
            recovery: &draft.recovery,
            rotating: &own.device,
            kept: &kept,
            current: &current,
        };
        self.rotate_account(&rotation, &steps, None, None).await
    }

    // Whether the rotation at `av` that applied keeps exactly this device and `keep`, and its flow still owes the
    // teams every member `remove` marks.
    async fn removal_done_by(
        &self,
        av: Version,
        own: KeyDeviceId,
        keep: &[KeyDeviceId],
        remove: &[ReviewedMember],
    ) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let certified = self.certified_devices(txn.as_mut(), av).await?;
        let kept = |device: &KeyDeviceId| *device == own || keep.contains(device);
        if !certified.iter().all(kept) || !keep.iter().all(|device| certified.contains(device)) {
            return Ok(false);
        }
        if remove.is_empty() {
            return Ok(true);
        }
        let Some(Row::KeyPending(row)) = txn
            .get(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?
        else {
            return Ok(false);
        };
        let steps = TeamSteps::decode(&row.state)?;
        Ok(remove
            .iter()
            .all(|member| steps.remove.contains(&(member.team, member.account)) && !steps.done.contains(&member.team)))
    }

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
        let av = recovered.certificate.av.next()?;
        // An earlier recovery whose answer was lost goes up again, the same objects, before a new one; one a pull
        // already brought back is adopted. Either way no second rotation stands in for it.
        if let Resent::Applied = self.push_own_candidates(av).await? {
            return Ok(av);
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
            return Ok(av);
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

    // Pushes one rotation change set and adopts it once applied. The new account keys go to the device store and the
    // set to `key_objects` as candidates before the push, so a retry resends the same objects. The pending flow names
    // the certificate, so a resume tells this rotation from another device's at the same `av`. The caller writes the
    // flow's row before this stores the keys.
    async fn rotate_account(
        &self,
        rotation: &Rotation<'_>,
        steps: &TeamSteps,
        recovering: Option<HeldDeviceKeys>,
        opened: Option<&AccountKeys>,
    ) -> Result<Version, SyncError> {
        let built = self.build_rotation(rotation)?;
        self.store_account_keys(built.av, &built.keys).await?;
        let flow = PendingFlow::AccountRotation { av: built.av };
        let steps = TeamSteps {
            certificate: certificate_signature(&built.objects),
            ..steps.clone()
        };
        {
            let mut txn = self.begin().await?;
            for object in &built.objects {
                self.hold_object(txn.as_mut(), ScopeName::Personal, object, false)
                    .await?;
            }
            txn.put(Row::KeyPending(KeyPendingRow {
                flow,
                state: steps.encode(),
            }))
            .await?;
            txn.commit().await?;
        }
        if let (Some(av), Some(keys)) = (steps.opened, opened) {
            self.store_account_keys(av, keys).await?;
        }
        let changes = built.objects.iter().map(create_change).collect::<Result<Vec<_>, _>>()?;
        let answer = self
            .push_change_set(ScopeName::Personal, changes, built.proof(rotation.rotating))
            .await
            .and_then(|outcomes| pushed(&outcomes));
        match answer {
            Ok(Pushed::Applied) => {
                self.rotation_adopted(built.av, &built.objects).await?;
                Ok(built.av)
            }
            Ok(Pushed::Refused(code)) => {
                self.rotation_refused(built.av, &built.objects, recovering.is_some(), steps.opened)
                    .await?;
                Err(SyncError::Rejected { code })
            }
            // Not answered: the candidates stay, and `resume_rotation` sends them again.
            Err(error) => Err(error),
        }
    }

    // This device's rotation applied: the device keys that wrote it in force, the account at its `av`, and only the
    // devices it kept left as own-device pins.
    async fn rotation_adopted(&self, av: Version, objects: &[KeyObject]) -> Result<(), SyncError> {
        let writer = objects
            .iter()
            .filter_map(KeyObject::wrap)
            .find(|wrap| wrap.target.purpose == WrapPurpose::Account)
            .map(|wrap| wrap.wrapper.key_device)
            .ok_or(SyncError::Unknown {
                what: "the rotation's writing key device",
            })?;
        // Only the device store tells a recovery: the keys it drew still wait there. The file, which a device with no
        // anchor does not trust, never does.
        let held = self.device_keys().await?;
        let recovered = held
            .pending
            .as_ref()
            .is_some_and(|pending| pending.key_device == writer);
        let mut txn = self.begin().await?;
        // A recovery with R starts over from what it verified, so the anchor stops owing a file with no anchor once
        // this commit lands.
        if recovered {
            txn.settle_keys(KeysSettled::Reapproved);
            // A file with no anchor trusts nothing it holds: a device recovered with R starts with no pins and no team
            // key (0054, A stale file; 0056, Pins). They go only now, so a recovery that never applies leaves the
            // rows that name the teams it held for the next try (0100).
            if self.is_unanchored() {
                for table in [
                    Table::KeyPins,
                    Table::KeyVersions,
                    Table::KeyDevicePins,
                    Table::KeyEnvelopes,
                ] {
                    for row in txn.scan(&RowRange::Table(table)).await? {
                        txn.delete(&row.key()).await?;
                    }
                }
            }
        }
        let stopped = self.stopped_personal(txn.as_mut()).await?;
        // A pull may have followed the certificate already; then the objects are held as applied, and a key the pull
        // left stopped moves to the rotation's version, which this device wrote.
        let followed = self
            .pin(txn.as_mut(), self.account())
            .await?
            .is_some_and(|pin| pin.av >= av && !pin.alert);
        if followed {
            for object in objects {
                self.hold_object(txn.as_mut(), ScopeName::Personal, object, true)
                    .await?;
            }
            self.resume_stopped_personal(txn.as_mut(), objects, av).await?;
        } else {
            self.adopt_account_change_set(txn.as_mut(), objects).await?;
        }
        let kept = self.certified_devices(txn.as_mut(), av).await?;
        prune_device_pins(txn.as_mut(), &kept).await?;
        self.end_superseded_flows(txn.as_mut(), av).await?;
        txn.commit().await?;
        // After the commit that settles the anchor, so a cut-off between the two leaves the drawn keys pending and the
        // resume adopts the recovery again; switched first, the anchor stayed owed and the device locked.
        if let Some(pending) = held.pending.filter(|pending| pending.key_device == writer) {
            self.store_device_keys(&HeldDeviceKeys {
                current: Some(pending),
                pending: None,
            })
            .await?;
        }
        if recovered {
            self.clear_unanchored();
        }
        for scope in stopped {
            self.hooks().resume_scope(scope);
        }
        self.reset_superseded_at(av).await?;
        self.tell_replaced(objects)?;
        self.hooks().pass_soon();
        Ok(())
    }

    // The personal and history scopes stopped before an account change set that makes new keys current.
    async fn stopped_personal(&self, txn: &mut dyn StateTxn) -> Result<Vec<ScopeName>, SyncError> {
        let mut stopped = Vec::new();
        for (purpose, scope) in [
            (KeyPurpose::Personal, ScopeName::Personal),
            (KeyPurpose::History, ScopeName::History),
        ] {
            if let Some(Row::KeyVersion(row)) = txn.get(&RowKey::KeyVersion(ScopeName::Personal, purpose)).await?
                && row.state == KeyVersionState::Stopped
            {
                stopped.push(scope);
            }
        }
        Ok(stopped)
    }

    // The personal and history versions this device's own rotation to `av` wrote, made current where a key still
    // stands stopped below them.
    async fn resume_stopped_personal(
        &self,
        txn: &mut dyn StateTxn,
        objects: &[KeyObject],
        av: Version,
    ) -> Result<(), SyncError> {
        for object in objects {
            let Some(record) = object.version_record() else {
                continue;
            };
            if record.signer_av != av || record.key.purpose == KeyPurpose::Team {
                continue;
            }
            let Some(record) = self.verified_personal_record(txn, &record).await? else {
                continue;
            };
            let Some(row) = self.personal_row(txn, record.key.purpose).await? else {
                continue;
            };
            if row.state != KeyVersionState::Stopped || record.key.version <= row.version {
                continue;
            }
            txn.put(Row::KeyVersion(KeyVersionRow {
                scope: ScopeName::Personal,
                purpose: record.key.purpose,
                version: record.key.version,
                record: record.digest(self.origin())?,
                holders: Vec::new(),
                state: KeyVersionState::Ok,
                stopped_cause: None,
                epoch: None,
            }))
            .await?;
        }
        Ok(())
    }

    // A recovery that never applied leaves no copy of the account keys R opened, nor the device keys it drew. The
    // candidates go first and the row that names what the flow drew last, so a cut-off between them leaves a flow with
    // nothing to push, which a resume ends as gone with what it names.
    async fn rotation_refused(
        &self,
        av: Version,
        objects: &[KeyObject],
        recovering: bool,
        opened: Option<Version>,
    ) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        self.drop_candidates(txn.as_mut(), ScopeName::Personal, objects).await?;
        txn.commit().await?;
        self.erase_account_keys(av).await?;
        if let Some(opened) = opened {
            self.erase_account_keys(opened).await?;
        }
        if recovering {
            let held = self.device_keys().await?;
            self.store_device_keys(&HeldDeviceKeys {
                current: held.current,
                pending: None,
            })
            .await?;
        }
        let mut txn = self.begin().await?;
        txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?;
        txn.commit().await?;
        Ok(())
    }

    // Where the rotation at `av` this flow wrote stands against what the device holds, under the serial lock. The
    // certificate at `av` decides: this flow's own, named by its signature, is adopted; another that verifies is
    // another device's rotation that won, which this flow never runs as its own, a replace's included.
    async fn rotation_standing_locked(&self, av: Version, steps: &TeamSteps) -> Result<Standing, SyncError> {
        let mut txn = self.begin().await?;
        let applied = self.own_certificate(txn.as_mut(), av).await?;
        let candidates = self.rotation_candidates(txn.as_mut(), av).await?;
        let Some(applied) = applied else {
            return Ok(if candidates.is_some() {
                Standing::Unsent
            } else {
                Standing::Gone
            });
        };
        if steps.certificate != Some(applied.sig) {
            return Ok(if self.won_elsewhere(txn.as_mut(), &applied, steps).await? {
                Standing::Theirs
            } else {
                Standing::Held
            });
        }
        drop(txn);
        // Applied, its answer possibly lost and a pull since: adopted from what the server holds, once.
        let objects = self.applied_change_set(av).await?;
        let (followed, moved_past) = {
            let mut txn = self.begin().await?;
            let followed = self.own_account(txn.as_mut()).await?.map(|own| own.av);
            // A later certificate the device follows stands, whether or not it certifies this device: one that left it
            // out locks it, and adopting this rotation again on every pass would undo nothing of that. A recovery
            // whose drawn keys still wait is adopted once, which switches to them.
            let pin = self.pin(txn.as_mut(), self.account()).await?;
            let pending = self.device_keys().await?.pending.map(|keys| keys.key_device);
            let switch_owed = steps.drawn.is_some() && pending == steps.drawn;
            (
                followed,
                !switch_owed && pin.is_some_and(|pin| !pin.alert && pin.av > av),
            )
        };
        match followed {
            // Pins are pruned to this rotation's devices only while the account stands at its `av`: a device compared
            // after a later rotation keeps its pin.
            Some(at) if at == av => {
                let mut txn = self.begin().await?;
                let kept = self.certified_devices(txn.as_mut(), av).await?;
                prune_device_pins(txn.as_mut(), &kept).await?;
                self.end_superseded_flows(txn.as_mut(), av).await?;
                txn.commit().await?;
            }
            Some(at) if at > av => {}
            _ if moved_past => {}
            _ => self.rotation_adopted(av, &objects).await?,
        }
        Ok(Standing::Ours)
    }

    // Another device's rotation won `av` only if its certificate verifies: under the IK this flow began under, or
    // endorsed by it, or through the pin's chain. One under an IK nothing endorsed, which a server can make up, locks
    // the device and decides nothing until an approval makes its IK verify (0056, Pins; Erasing).
    async fn won_elsewhere(
        &self,
        txn: &mut dyn StateTxn,
        certificate: &AccountCertificate,
        steps: &TeamSteps,
    ) -> Result<bool, SyncError> {
        if let Some(ik) = &steps.ik
            && matches!(
                certificate.ik_change(self.origin(), ik),
                Ok(IkChange::Same | IkChange::Endorsed)
            )
        {
            return Ok(true);
        }
        if self.pin(txn, self.account()).await?.is_none() {
            return Ok(false);
        }
        match self.verify_certificate(txn, ScopeName::Personal, certificate).await {
            Ok(_) => Ok(true),
            Err(SyncError::Keys(_) | SyncError::NotAllowed { .. }) => Ok(false),
            Err(other) => Err(other),
        }
    }

    // The flow at `av` if another device's rotation won it, settled in `txn`: a pull that brings the winner runs this
    // before it follows it, so what this flow drew never outlives it.
    pub(crate) async fn settle_flow_if_lost(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        let Some(Row::KeyPending(row)) = txn
            .get(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?
        else {
            return Ok(());
        };
        let steps = TeamSteps::decode(&row.state)?;
        let Some(applied) = self.own_certificate(txn, av).await? else {
            return Ok(());
        };
        if steps.certificate == Some(applied.sig) || !self.won_elsewhere(txn, &applied, &steps).await? {
            return Ok(());
        }
        self.clean_up_lost(txn, av, &steps).await
    }

    // Another device's rotation holds `av`: every candidate this flow wrote at that `av`, its account keys there when
    // they are not the certificate's, the keys R opened for a recovery and the device keys it drew all go. The review's
    // choices go with the flow, since the rotation they were made for never applied. The caller holds the serial lock.
    async fn drop_lost_rotation(&self, av: Version, steps: &TeamSteps) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        self.clean_up_lost(txn.as_mut(), av, steps).await?;
        txn.commit().await?;
        Ok(())
    }

    // The account keys this flow stored at `av`, unless they are those of the certificate in force there.
    async fn erase_own_keys_at(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        let in_force = self.own_certificate(txn, av).await?;
        if let Some(keys) = self.account_keys(av).await?
            && in_force.is_none_or(|certificate| keys.check_against(&certificate.ask, &certificate.aek).is_err())
        {
            self.erase_account_keys(av).await?;
        }
        Ok(())
    }

    // The device store first and the row last, so a crash between them leaves the flow to settle again.
    async fn clean_up_lost(&self, txn: &mut dyn StateTxn, av: Version, steps: &TeamSteps) -> Result<(), SyncError> {
        let leftovers = self.candidates_at(txn, av).await?;
        let writer = leftovers
            .iter()
            .filter_map(KeyObject::wrap)
            .find(|wrap| wrap.target.purpose == WrapPurpose::Account)
            .map(|wrap| wrap.wrapper.key_device);
        self.erase_own_keys_at(txn, av).await?;
        if let Some(opened) = steps.opened {
            self.erase_account_keys(opened).await?;
        }
        // A recovery cut off before it wrote its candidates names the key device it drew.
        let writer = writer.or(steps.drawn);
        let held = self.device_keys().await?;
        if writer.is_some() && held.pending.as_ref().map(|pending| pending.key_device) == writer {
            self.store_device_keys(&HeldDeviceKeys {
                current: held.current,
                pending: None,
            })
            .await?;
        }
        self.drop_candidates(txn, ScopeName::Personal, &leftovers).await?;
        txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?;
        Ok(())
    }

    // Neither applied nor a candidate any more: nothing of the flow can still apply, so the account keys it stored at
    // `av` before a cut-off kept its candidates from committing, the keys R opened for it and the device keys a recovery
    // drew go, the device store before the row. The caller holds the serial lock.
    async fn end_gone_flow(&self, av: Version, steps: &TeamSteps) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        self.erase_own_keys_at(txn.as_mut(), av).await?;
        if let Some(opened) = steps.opened {
            self.erase_account_keys(opened).await?;
        }
        if let Some(drawn) = steps.drawn {
            let held = self.device_keys().await?;
            if held.pending.as_ref().is_some_and(|pending| pending.key_device == drawn) {
                self.store_device_keys(&HeldDeviceKeys {
                    current: held.current,
                    pending: None,
                })
                .await?;
            }
        }
        txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?;
        txn.commit().await?;
        Ok(())
    }

    // Every candidate of an account change set to `av` this device wrote and the server never took, its rings with it.
    pub(crate) async fn candidates_at(&self, txn: &mut dyn StateTxn, av: Version) -> Result<Vec<KeyObject>, SyncError> {
        let mut objects: Vec<KeyObject> = Vec::new();
        for kind in [
            KeyKind::Account,
            KeyKind::Recovery,
            KeyKind::Device,
            KeyKind::Version,
            KeyKind::Ring,
            KeyKind::Wrap,
        ] {
            for held in self.held_objects(txn, ScopeName::Personal, kind).await? {
                let ours = match held.object.id {
                    KeyRecordId::Ring(key) => objects.iter().any(|object| object.id == KeyRecordId::Version(key)),
                    _ => super::account_replace::of_rotation(&held.object, av),
                };
                if !held.applied && ours {
                    objects.push(held.object);
                }
            }
        }
        Ok(objects)
    }

    // The change set at `av` resent while its candidates have not applied, then, once this device holds the account
    // at `av`, each team of the account: this account's certificate copied in as `key.member`, and each team where it
    // held the key when the flow began rotated without the members the review marked, whether or not the server still
    // lists them. A rotation another device won at that `av` leaves nothing of this flow to do. A team the server does
    // not take yet, or whose key this device cannot reach yet, waits for a later pass; one it refuses is recorded,
    // tried again on the next pass, and holds no removal back (0056, Removing a device). A call that fails on the
    // network ends the steps with that error once the flow's row is written, so the pass backs off (0100).
    async fn team_steps(&self, flow: PendingFlow) -> Result<(), SyncError> {
        let Some((av, mut steps)) = self.steps_to_run(flow).await? else {
            return Ok(());
        };
        // Nothing to judge until a pass read the teams with this device approved; it asks for none itself, so a
        // device that waits is not woken on every pass (0100).
        let Some(teams) = self.account_teams().await? else {
            return Ok(());
        };
        let mut waiting = false;
        for (team, row) in teams {
            if steps.done.contains(&team) {
                continue;
            }
            let mut failed = None;
            match self.team_step(team, av, &steps, row).await {
                Ok(Step::Done) => {
                    steps.retry.retain(|(retried, _)| *retried != team);
                    steps.stuck.retain(|stuck| *stuck != team);
                    steps.done.push(team);
                }
                Ok(Step::Wait) => waiting = true,
                Ok(Step::Retry(version)) => {
                    steps.retry.retain(|(retried, _)| *retried != team);
                    steps.retry.push((team, version));
                    waiting = true;
                }
                Err(error @ SyncError::Transport(_)) => failed = Some(error),
                Err(
                    SyncError::Rejected { .. }
                    | SyncError::Keys(_)
                    | SyncError::NotAllowed { .. }
                    | SyncError::TeamNotRead { .. }
                    | SyncError::Locked { .. },
                ) => {
                    if !steps.stuck.contains(&team) {
                        steps.stuck.push(team);
                    }
                }
                Err(other) => return Err(other),
            }
            let _serial = self.serialized().await;
            let mut txn = self.begin().await?;
            // A later rotation of this device carried what this flow owed and ended it meanwhile: nothing is left to
            // write back.
            if txn.get(&RowKey::KeyPending(flow)).await?.is_none() {
                return Ok(());
            }
            txn.put(Row::KeyPending(KeyPendingRow {
                flow,
                state: steps.encode(),
            }))
            .await?;
            txn.commit().await?;
            if let Some(error) = failed {
                return Err(error);
            }
        }
        // A team the server refused stays recorded and goes up again on the next pass; the row holds no removal back.
        if waiting || !steps.stuck.is_empty() {
            return Ok(());
        }
        self.end_team_steps(flow).await
    }

    // The `av` and team steps of `flow` once its account change set stands as this device's own, under one hold of
    // the serial lock: a recovery retried at the same `av` meanwhile writes the row again and stores keys a lost or gone
    // flow must not erase. Steps Sign Out kept have no change set left to settle.
    async fn steps_to_run(&self, flow: PendingFlow) -> Result<Option<(Version, TeamSteps)>, SyncError> {
        let _serial = self.serialized().await;
        let steps = {
            let mut txn = self.begin().await?;
            match txn.get(&RowKey::KeyPending(flow)).await? {
                Some(Row::KeyPending(row)) => TeamSteps::decode(&row.state)?,
                _ => return Ok(None),
            }
        };
        let av = match flow {
            PendingFlow::OwedTeamSteps { av } => return Ok(Some((av, steps))),
            PendingFlow::AccountRotation { av } => av,
            PendingFlow::Approval { .. } | PendingFlow::ResetProposal { .. } | PendingFlow::StopWithdrawal { .. } => {
                return Ok(None);
            }
        };
        match self.rotation_standing_locked(av, &steps).await? {
            Standing::Theirs => {
                self.drop_lost_rotation(av, &steps).await?;
                return Ok(None);
            }
            Standing::Gone => {
                self.end_gone_flow(av, &steps).await?;
                return Ok(None);
            }
            Standing::Held => return Ok(None),
            Standing::Unsent => {
                if let Resent::Refused(code) = self.push_own_candidates(av).await? {
                    return Err(SyncError::Rejected { code });
                }
                if self.rotation_standing_locked(av, &steps).await? != Standing::Ours {
                    return Ok(None);
                }
            }
            Standing::Ours => {}
        }
        Ok(Some((av, steps)))
    }

    // The account's teams are those a scopes body read with this device approved lists, each judged once the engine's
    // pull of it caught up after such a body and its roster was read, with where this device stands on each team's
    // key. None until then: a device that just recovered, or that was approved, has read none yet (0051, `members`).
    async fn account_teams(&self) -> Result<Option<Vec<(TeamId, TeamRow)>>, SyncError> {
        let body = self.scopes_body().await?;
        let approved = body
            .scopes
            .iter()
            .any(|info| info.scope == ScopeName::Personal && info.approved == Some(true));
        let teams: Vec<TeamId> = body
            .scopes
            .iter()
            .filter_map(|info| match info.scope {
                ScopeName::Team(team) => Some(team),
                _ => None,
            })
            .collect();
        // A team's roster counts only in the epoch the device synced it in, and that is the body's; a team that
        // refills against a new epoch has none in force yet.
        let mut unread = false;
        let mut txn = self.begin().await?;
        for team in &teams {
            let roster = self.current_roster(txn.as_mut(), *team).await?;
            unread |= !roster.is_some_and(|roster| roster.epoch() == Some(body.epoch));
        }
        drop(txn);
        if !approved || unread {
            return Ok(None);
        }
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        let mut rows = Vec::with_capacity(teams.len());
        for team in teams {
            rows.push((team, self.team_row(txn.as_mut(), team).await?));
        }
        Ok(Some(rows))
    }

    async fn team_row(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<TeamRow, SyncError> {
        let account = self.account();
        Ok(
            match txn
                .get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team))
                .await?
            {
                Some(Row::KeyVersion(row)) => {
                    let holds = row.holders.iter().any(|holder| holder.account == account);
                    match row.state {
                        KeyVersionState::Ok => TeamRow::Ok { holds },
                        KeyVersionState::Stopped => TeamRow::Stopped { holds },
                        KeyVersionState::Ended => TeamRow::Ended,
                    }
                }
                _ => TeamRow::Missing,
            },
        )
    }

    // One team's step. Two holders that rotate at once are serialized: the second meets `create_only`, pulls, and
    // rotates again only if a rotation is still due (0056, Version records).
    async fn team_step(&self, team: TeamId, av: Version, steps: &TeamSteps, row: TeamRow) -> Result<Step, SyncError> {
        match self.publish_member_certificate(team).await {
            // A team this account has left takes nothing more from it.
            Err(SyncError::Transport(TransportError::SeatRequired | TransportError::NotFound)) => {
                return Ok(Step::Done);
            }
            other => other?,
        }
        let held = match &steps.held {
            Some(held) => held.contains(&team),
            // A flow an earlier build began named no teams: those whose row still names this account count.
            None => matches!(row, TeamRow::Ok { holds: true } | TeamRow::Stopped { holds: true }),
        };
        match row {
            _ if !held => return Ok(Step::Done),
            // The team's next pull brings its row back, or its stop clears: until then this device cannot rotate it,
            // and every other holder leaves the rotation to this flow (0056, A member's account keys rotate).
            TeamRow::Missing | TeamRow::Stopped { .. } => return Ok(Step::Wait),
            // The key ended here, or another holder left this account out: nothing of it is this device's to rotate.
            TeamRow::Ended | TeamRow::Ok { holds: false } => return Ok(Step::Done),
            TeamRow::Ok { holds: true } => {}
        }
        let marked = steps.removals_for(team);
        if self.owed_rotation_met(team, av, &marked).await? {
            return Ok(Step::Done);
        }
        let keys = self.team_keys(team).await?;
        if let Some((_, met_at)) = steps.retry.iter().find(|(retried, _)| *retried == team) {
            if keys.version.is_none_or(|version| version <= *met_at) {
                return Ok(Step::Wait);
            }
            if !self.rotation_still_due(team, av, &keys, &marked).await? {
                return Ok(Step::Done);
            }
        }
        match self.rotate_team_owed(team, av, &marked).await {
            Err(SyncError::Rejected {
                code: RejectedCode::CreateOnly,
            }) => Ok(Step::Retry(keys.version.unwrap_or(Version::FIRST))),
            other => other.map(|()| Step::Done),
        }
    }

    // Due unless a holder of the version in force wrapped it to this account at `av` or later, by a wrap that verifies,
    // and no member the review marked holds it. The server's `rotation_due` alone decides nothing: a version wrapped
    // to the old account key is one the lost device can open, and a server can serve a wrap with any target.
    async fn rotation_still_due(
        &self,
        team: TeamId,
        av: Version,
        keys: &TeamKeys,
        marked: &[AccountId],
    ) -> Result<bool, SyncError> {
        let Some(version) = keys.version else {
            return Ok(false);
        };
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        Ok(match self.team_holders_since(txn.as_mut(), team, version, av).await? {
            Some((holders, wrapped_since)) => !wrapped_since || marked.iter().any(|account| holders.contains(account)),
            None => true,
        })
    }

    // Right after the account rotation applied. A step the server does not take yet stays in `key_pending` for the
    // next pass; the account part is done either way.
    async fn team_steps_now(&self, av: Version) -> Result<(), SyncError> {
        match self.team_steps(PendingFlow::AccountRotation { av }).await {
            Err(SyncError::Transport(_)) => {
                self.hooks().pass_soon();
                Ok(())
            }
            other => other,
        }
    }

    // An account change set of this device that has not settled: a rotation's candidates waiting at an `av` above the
    // one the device follows, or its reset's activation. It settles before any new rotation or approval starts; team
    // steps alone hold nothing back.
    pub(crate) async fn rotation_pending(&self, txn: &mut dyn StateTxn) -> Result<bool, SyncError> {
        if self.activation_waiting(txn).await? {
            return Ok(true);
        }
        let followed = self.pin(txn, self.account()).await?.map(|pin| pin.av);
        for av in rotation_flows(txn).await? {
            if followed.is_some_and(|at| av <= at) {
                continue;
            }
            if self.rotation_candidates(txn, av).await?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // What a new rotation of this device owes its teams from the start: each team where the account holds the key
    // now, and what earlier rotations of this device that applied, or steps Sign Out kept, still owe.
    pub(crate) async fn carried_steps(&self, txn: &mut dyn StateTxn) -> Result<TeamSteps, SyncError> {
        let mut carried = TeamSteps {
            held: Some(self.held_teams(txn).await?),
            ..TeamSteps::default()
        };
        for flow in team_step_flows(txn).await? {
            let Some(Row::KeyPending(row)) = txn.get(&RowKey::KeyPending(flow)).await? else {
                continue;
            };
            let steps = TeamSteps::decode(&row.state)?;
            if let PendingFlow::AccountRotation { av } = flow {
                let applied = self.own_certificate(txn, av).await?;
                if applied.is_none_or(|certificate| steps.certificate != Some(certificate.sig)) {
                    continue;
                }
            }
            carried.carry(&steps.owed());
        }
        Ok(carried)
    }

    // Once a rotation of this device applied at `av`, the flows of earlier ones and the steps Sign Out kept end: it
    // carried what they still owed when it began, and a Sign Out since would have kept it too.
    async fn end_superseded_flows(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        for flow in team_step_flows(txn).await? {
            let superseded = match flow {
                PendingFlow::AccountRotation { av: earlier } => earlier < av,
                _ => true,
            };
            if superseded {
                txn.delete(&RowKey::KeyPending(flow)).await?;
            }
        }
        Ok(())
    }

    async fn end_team_steps(&self, flow: PendingFlow) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        txn.delete(&RowKey::KeyPending(flow)).await?;
        txn.commit().await?;
        Ok(())
    }

    // The teams where this account holds the key just before its rotation: a stopped or held team counts, since the
    // server marks every team the account held a key in, and only this flow rotates it (0056, Teams).
    async fn held_teams(&self, txn: &mut dyn StateTxn) -> Result<Vec<TeamId>, SyncError> {
        let account = self.account();
        Ok(txn
            .scan(&RowRange::Table(Table::KeyVersions))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::KeyVersion(version) => match version.scope {
                    ScopeName::Team(team)
                        if version.purpose == KeyPurpose::Team
                            && version.state != KeyVersionState::Ended
                            && version.holders.iter().any(|holder| holder.account == account) =>
                    {
                        Some(team)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect())
    }

    // Each flow's team steps as Sign Out keeps them, under the `av` it rotated to: what it has not written, with its
    // marks, and nothing else of the flow. A state this build cannot read may name more than that, so it goes.
    pub(crate) async fn owed_team_steps(&self, txn: &mut dyn StateTxn) -> Result<Vec<KeyPendingRow>, SyncError> {
        let mut kept = Vec::new();
        for flow in team_step_flows(txn).await? {
            let (Some(Row::KeyPending(row)), PendingFlow::AccountRotation { av } | PendingFlow::OwedTeamSteps { av }) =
                (txn.get(&RowKey::KeyPending(flow)).await?, flow)
            else {
                continue;
            };
            let Ok(steps) = TeamSteps::decode(&row.state) else {
                continue;
            };
            let owed = steps.owed();
            if owed.remove.is_empty() && owed.held.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            kept.push(KeyPendingRow {
                flow: PendingFlow::OwedTeamSteps { av },
                state: owed.encode(),
            });
        }
        Ok(kept)
    }

    // A replace's flow in `key_pending` as it starts: no team step done, its certificate named, and what this device
    // already owes its teams carried, the marks of an earlier removal included.
    pub(crate) async fn replace_flow_state(
        &self,
        txn: &mut dyn StateTxn,
        objects: &[KeyObject],
    ) -> Result<Vec<u8>, SyncError> {
        Ok(TeamSteps {
            certificate: certificate_signature(objects),
            ..self.carried_steps(txn).await?
        }
        .encode())
    }

    // The account change set at `av` as the server served it: applied objects only, never a candidate it did not take.
    pub(crate) async fn applied_change_set(&self, av: Version) -> Result<Vec<KeyObject>, SyncError> {
        let mut txn = self.begin().await?;
        let mut objects = Vec::new();
        for kind in [KeyKind::Account, KeyKind::Recovery, KeyKind::Device, KeyKind::Version] {
            for object in self.applied_objects(txn.as_mut(), ScopeName::Personal, kind).await? {
                if in_change_set(&object, av) {
                    objects.push(object);
                }
            }
        }
        let versions: Vec<_> = objects
            .iter()
            .filter_map(KeyObject::version_record)
            .map(|record| record.key)
            .collect();
        for object in self
            .applied_objects(txn.as_mut(), ScopeName::Personal, KeyKind::Ring)
            .await?
        {
            if let KeyRecordId::Ring(key) = object.id
                && versions.contains(&key)
            {
                objects.push(object);
            }
        }
        for object in self
            .applied_objects(txn.as_mut(), ScopeName::Personal, KeyKind::Wrap)
            .await?
        {
            if in_change_set(&object, av) {
                objects.push(object);
            }
        }
        Ok(objects)
    }

    // This device's own candidates of a rotation to `av` that was never answered, sent again as they are. Run with the
    // serial lock held.
    async fn push_own_candidates(&self, av: Version) -> Result<Resent, SyncError> {
        let objects = {
            let mut txn = self.begin().await?;
            match self.rotation_candidates(txn.as_mut(), av).await? {
                Some(objects) => objects,
                None => return Ok(Resent::Nothing),
            }
        };
        let wrapper = objects
            .iter()
            .filter_map(KeyObject::wrap)
            .find(|wrap| wrap.target.purpose == WrapPurpose::Account)
            .map(|wrap| wrap.wrapper.key_device)
            .ok_or(SyncError::Unknown {
                what: "the rotation's writing key device",
            })?;
        let held = self.device_keys().await?;
        let rotating = [held.current.clone(), held.pending.clone()]
            .into_iter()
            .flatten()
            .find(|keys| keys.key_device == wrapper)
            .ok_or(SyncError::Unknown {
                what: "the rotation's device keys",
            })?;
        let changes = objects.iter().map(create_change).collect::<Result<Vec<_>, _>>()?;
        let proof = crate::api::transport::DpopKey(std::sync::Arc::new(rotating.dsk.clone()));
        let outcomes = self.push_change_set(ScopeName::Personal, changes, proof).await?;
        match pushed(&outcomes)? {
            Pushed::Applied => {
                self.rotation_adopted(av, &objects).await?;
                Ok(Resent::Applied)
            }
            Pushed::Refused(code) => {
                let recovering = held.pending.is_some_and(|pending| pending.key_device == wrapper);
                let opened = {
                    let mut txn = self.begin().await?;
                    match txn
                        .get(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
                        .await?
                    {
                        Some(Row::KeyPending(row)) => TeamSteps::decode(&row.state)?.opened,
                        _ => None,
                    }
                };
                self.rotation_refused(av, &objects, recovering, opened).await?;
                Ok(Resent::Refused(code))
            }
        }
    }
}

// What sending a rotation's unanswered candidates again came to.
enum Resent {
    Nothing,
    Applied,
    Refused(RejectedCode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    // Its candidates have not applied and go up again.
    Unsent,
    // Neither applied nor a candidate any more: nothing of it can still apply.
    Gone,
    // Applied and adopted.
    Ours,
    // Another device's rotation holds that `av`.
    Theirs,
    // A certificate nothing verifies holds that `av`: the device is locked, and the flow waits with its keys.
    Held,
}

// Where this device stands on a team's key when a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeamRow {
    // No row: a device whose rows went has not pulled the team again.
    Missing,
    // Stopped or held; `holds` says whether this account holds the version it stopped at.
    Stopped { holds: bool },
    Ended,
    Ok { holds: bool },
}

// Where one team's step stands after this pass.
enum Step {
    Done,
    // Met `create_only` while this device held the version named: waits for a pull past it.
    Retry(Version),
    // A pull has not moved past the version a `create_only` was met at.
    Wait,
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

// The flows that still owe team steps: this device's account rotations and what Sign Out kept of them.
async fn team_step_flows(txn: &mut dyn StateTxn) -> Result<Vec<PendingFlow>, SyncError> {
    Ok(txn
        .scan(&RowRange::Table(Table::KeyPending))
        .await?
        .iter()
        .filter_map(|row| match row {
            Row::KeyPending(KeyPendingRow {
                flow: flow @ (PendingFlow::AccountRotation { .. } | PendingFlow::OwedTeamSteps { .. }),
                ..
            }) => Some(*flow),
            _ => None,
        })
        .collect())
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

// The signature of the account certificate an account change set carries.
fn certificate_signature(objects: &[KeyObject]) -> Option<Signature> {
    objects.iter().find_map(|object| match &object.body {
        KeyBody::Account(body) => Some(body.sig),
        _ => None,
    })
}

// The objects an account change set at `av` writes in the personal scope.
fn in_change_set(object: &KeyObject, av: Version) -> bool {
    match &object.id {
        KeyRecordId::Account { av: at, .. }
        | KeyRecordId::Recovery { av: at, .. }
        | KeyRecordId::Device { av: at, .. } => *at == av,
        KeyRecordId::Wrap(target) => match target.purpose {
            WrapPurpose::Account => target.version == av,
            WrapPurpose::Key(_) => target.recipient_version == av,
            WrapPurpose::Trust => false,
        },
        KeyRecordId::Version(_) => object.version_record().is_some_and(|record| record.signer_av == av),
        _ => false,
    }
}
