// The rotation that removes a device.

use tablepro_keys::encoding::{KeyDeviceId, Version};
use tablepro_keys::recovery::RecoveryKey;

use super::super::KeyService;
use super::account_rotation::Resent;
use super::plan::{Rotation, check_recovery_key, kept_devices};
use super::review::TeamSteps;
use crate::api::error::SyncError;
use crate::api::key_flows::{DraftId, ReviewedMember};
use crate::api::state::{KeyPendingRow, PendingFlow, Row, RowKey};

// What a removal holds between the review and the rotation: R, the lost devices, those it offered to keep and the
// members it listed.
pub(super) struct RemovalDraft {
    pub(super) recovery: RecoveryKey,
    pub(super) lost: Vec<KeyDeviceId>,
    pub(super) keepable: Vec<KeyDeviceId>,
    pub(super) members: Vec<ReviewedMember>,
}

impl KeyService {
    // The account part of a removal, under the serial lock; the team steps take it themselves around each write, so
    // the team flows they call can take it too.
    pub(super) async fn removal_rotation(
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
                return self.second_change(earlier).await;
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
}
