// The account key's own rotation: written, refused, adopted, or lost to another device's.

use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::cert::{AccountCertificate, IkChange};
use tablepro_keys::encoding::{KeyPurpose, Version, WrapPurpose};
use tablepro_keys::keys::{AccountKeys, Signature};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};

use super::super::approval::{Pushed, pushed};
use super::super::{HeldDeviceKeys, KeyService, create_change};
use super::plan::Rotation;
use super::prune_device_pins;
use super::review::TeamSteps;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::state::{
    KeyPendingRow, KeyVersionRow, KeyVersionState, KeysSettled, PendingFlow, Row, RowKey, StateTxn,
};
use crate::api::transport::RejectedCode;

impl KeyService {
    // Pushes one rotation change set and adopts it once applied. The new account keys go to the device store and the
    // set to `key_objects` as candidates before the push, so a retry resends the same objects. The pending flow names
    // the certificate, so a resume tells this rotation from another device's at the same `av`. The caller writes the
    // flow's row before this stores the keys. From a certificate older than the last restore it changes the keys twice
    // in a row, both sets built while R is at hand (0051, Restore); the `av` it ends at comes back.
    pub(super) async fn rotate_account(
        &self,
        rotation: &Rotation<'_>,
        steps: &TeamSteps,
        recovering: Option<HeldDeviceKeys>,
        opened: Option<&AccountKeys>,
    ) -> Result<Version, SyncError> {
        let twice = self.may_repeat_an_av(rotation.av).await?;
        let built = self.build_rotation(rotation)?;
        let second = if twice {
            Some(self.write_second(rotation, &built, steps).await?)
        } else {
            None
        };
        self.store_account_keys(built.av, &built.keys).await?;
        let flow = PendingFlow::AccountRotation { av: built.av };
        let steps = TeamSteps {
            certificate: certificate_signature(&built.objects),
            ..steps.clone()
        };
        {
            let mut txn = self.begin().await?;
            // What a cut-off left at the next `av` belongs to no change now.
            if second.is_some() {
                self.drop_second_candidates(txn.as_mut(), built.av).await?;
            } else {
                self.end_second(txn.as_mut(), built.av).await?;
            }
            for object in built
                .objects
                .iter()
                .chain(second.iter().flat_map(|second| &second.objects))
            {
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
                self.second_change(built.av).await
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
                self.drop_unanchored(txn.as_mut()).await?;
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
        let still_stopped = self.stopped_personal(txn.as_mut()).await?;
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
            if !still_stopped.contains(&scope) {
                self.hooks().resume_scope(scope);
            }
        }
        self.reset_superseded_at(av).await?;
        // A device that followed this rotation before and still opens no account keys, as one whose device store lost
        // its keys, gained nothing here. The next pass adopts again, so asking for one would never end.
        if followed && !recovered {
            let mut txn = self.begin().await?;
            if self.own_account(txn.as_mut()).await?.is_none() {
                return Ok(());
            }
        }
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
        self.drop_second_candidates(txn.as_mut(), av).await?;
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
        self.end_second(txn.as_mut(), av).await?;
        txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?;
        txn.commit().await?;
        Ok(())
    }

    // Where the rotation at `av` this flow wrote stands against what the device holds, under the serial lock. The
    // certificate at `av` decides: this flow's own, named by its signature, is adopted; another that verifies is
    // another device's rotation that won, which this flow never runs as its own, a replace's included.
    pub(super) async fn rotation_standing_locked(&self, av: Version, steps: &TeamSteps) -> Result<Standing, SyncError> {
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
    pub(super) async fn drop_lost_rotation(&self, av: Version, steps: &TeamSteps) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        self.clean_up_lost(txn.as_mut(), av, steps).await?;
        txn.commit().await?;
        Ok(())
    }

    // The account keys this flow stored at `av`, unless they are those of the certificate in force there.
    pub(super) async fn erase_own_keys_at(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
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
        self.end_second(txn, av).await?;
        txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?;
        Ok(())
    }

    // Neither applied nor a candidate any more: nothing of the flow can still apply, so the account keys it stored at
    // `av` before a cut-off kept its candidates from committing, the keys R opened for it and the device keys a recovery
    // drew go, the device store before the row. The caller holds the serial lock.
    pub(super) async fn end_gone_flow(&self, av: Version, steps: &TeamSteps) -> Result<(), SyncError> {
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
        self.end_second(txn.as_mut(), av).await?;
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
                    _ => super::super::account_replace::of_rotation(&held.object, av),
                };
                if !held.applied && ours {
                    objects.push(held.object);
                }
            }
        }
        Ok(objects)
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
    pub(super) async fn push_own_candidates(&self, av: Version) -> Result<Resent, SyncError> {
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
pub(super) enum Resent {
    Nothing,
    Applied,
    Refused(RejectedCode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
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

// The signature of the account certificate an account change set carries.
pub(super) fn certificate_signature(objects: &[KeyObject]) -> Option<Signature> {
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
