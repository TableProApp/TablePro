// Two account key changes in a row (0051, Restore). A restore may have lost a key change a teammate already follows, and
// the next one takes its `av` again under other keys, which that teammate refuses for good. A second change right after
// it has an `av` nobody saw, so every teammate follows it, and only then are the teams rotated.

use tablepro_keys::encoding::Version;
use tablepro_keys::recovery::RecoveryKey;

use super::super::{KeptDevice, KeyService, OwnAccount};
use super::account_rotation::{Resent, certificate_signature};
use super::plan::{Built, Rotation};
use super::review::TeamSteps;
use super::rotation_flows;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::state::{KeyPendingRow, PendingFlow, Row, RowKey, StateTxn};
use crate::api::transport::RejectedCode;

async fn steps_at(txn: &mut dyn StateTxn, av: Version) -> Result<Option<TeamSteps>, SyncError> {
    Ok(
        match txn
            .get(&RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await?
        {
            Some(Row::KeyPending(row)) => Some(TeamSteps::decode(&row.state)?),
            _ => None,
        },
    )
}

impl KeyService {
    // The change after `first`, built from it. Its flow is named before its account keys are stored, as the first one's
    // is; the caller writes its candidates with the first one's.
    pub(super) async fn write_second(
        &self,
        rotation: &Rotation<'_>,
        first: &Built,
        steps: &TeamSteps,
    ) -> Result<Built, SyncError> {
        let second = self.build_rotation(&Rotation {
            av: first.av,
            current: &first.current,
            ..*rotation
        })?;
        let steps = TeamSteps {
            certificate: certificate_signature(&second.objects),
            after: certificate_signature(&first.objects),
            opened: None,
            drawn: None,
            ..steps.clone()
        };
        let mut txn = self.begin().await?;
        txn.put(Row::KeyPending(KeyPendingRow {
            flow: PendingFlow::AccountRotation { av: second.av },
            state: steps.encode(),
        }))
        .await?;
        txn.commit().await?;
        self.store_account_keys(second.av, &second.keys).await?;
        Ok(second)
    }

    // The flow of the change that comes right after the one at `av`, None when that one stands alone.
    pub(super) async fn second_steps(
        &self,
        txn: &mut dyn StateTxn,
        av: Version,
    ) -> Result<Option<TeamSteps>, SyncError> {
        Ok(steps_at(txn, av.next()?).await?.filter(|steps| steps.after.is_some()))
    }

    // Sends the second change once the first applied at `av`, and answers the `av` the team steps run at. What the person
    // asked for is done with the first, so nothing here fails it. A second that didn't get through goes up again on the
    // next pass. One the server refuses is over: another device's change took its `av`, which does as well, or the
    // teammates it was for stop, and the team page says what helps them.
    pub(super) async fn second_change(&self, av: Version) -> Result<Version, SyncError> {
        {
            let mut txn = self.begin().await?;
            if self.second_steps(txn.as_mut(), av).await?.is_none() {
                return Ok(av);
            }
        }
        let next = av.next()?;
        match self.push_own_candidates(next).await {
            Ok(Resent::Refused(code)) => {
                self.second_refused(&code);
                Ok(av)
            }
            Ok(Resent::Applied | Resent::Nothing) => Ok(next),
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    "the second key change after a restore waits for the next pass"
                );
                self.hooks().pass_soon();
                Ok(next)
            }
        }
    }

    pub(super) fn second_refused(&self, code: &RejectedCode) {
        tracing::warn!(
            code = code.as_str(),
            "the second key change after a restore was refused"
        );
        self.hooks().pass_soon();
    }

    // Whether the change at `av` may go up: a second one waits for the first and ends when another device's change took
    // the first one's place. The caller holds the serial lock.
    pub(super) async fn comes_next(&self, av: Version, steps: &TeamSteps) -> Result<bool, SyncError> {
        let (Some(after), Some(before)) = (steps.after, av.previous()) else {
            return Ok(true);
        };
        let mut txn = self.begin().await?;
        let waits = match self.own_certificate(txn.as_mut(), before).await? {
            Some(certificate) if certificate.sig == after => return Ok(true),
            Some(_) => false,
            None => steps_at(txn.as_mut(), before).await?.is_some(),
        };
        if !waits {
            drop(txn);
            self.drop_lost_rotation(av, steps).await?;
        }
        Ok(false)
    }

    pub(super) async fn drop_second_candidates(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        if self.second_steps(txn, av).await?.is_some() {
            let candidates = self.candidates_at(txn, av.next()?).await?;
            self.drop_candidates(txn, ScopeName::Personal, &candidates).await?;
        }
        Ok(())
    }

    // The first change at `av` never applies, so neither does the second.
    pub(crate) async fn end_second(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        if self.second_steps(txn, av).await?.is_some() {
            let next = av.next()?;
            self.drop_second_candidates(txn, av).await?;
            self.erase_own_keys_at(txn, next).await?;
            txn.delete(&RowKey::KeyPending(PendingFlow::AccountRotation { av: next }))
                .await?;
        }
        Ok(())
    }

    // The first change stands and the second has not applied: what this account signs for a team now, a teammate who
    // follows another certificate at this `av` refuses for good.
    pub(crate) async fn second_change_waits(&self, txn: &mut dyn StateTxn) -> Result<bool, SyncError> {
        let followed = self.pin(txn, self.account()).await?.map(|pin| pin.av);
        for av in rotation_flows(txn).await? {
            if av.previous().is_some_and(|before| followed == Some(before))
                && steps_at(txn, av).await?.is_some_and(|steps| steps.after.is_some())
                && self.rotation_candidates(txn, av).await?.is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) async fn no_second_change_waiting(&self, txn: &mut dyn StateTxn) -> Result<(), SyncError> {
        if self.second_change_waits(txn).await? {
            self.hooks().pass_soon();
            return Err(SyncError::NotAllowed {
                what: "write to a team before the account's second key change after a restore",
            });
        }
        Ok(())
    }

    // Both changes, for a replace. What comes after them is an ordinary replace.
    pub(crate) async fn change_keys_before_replace(
        &self,
        recovery: &RecoveryKey,
        own: &OwnAccount,
        kept: &[KeptDevice],
    ) -> Result<(), SyncError> {
        if !self.may_repeat_an_av(own.av).await? {
            return Ok(());
        }
        let mut txn = self.begin().await?;
        // A change still waiting for its answer is settled first, and the replace says so.
        if self.rotation_pending(txn.as_mut()).await? {
            return Ok(());
        }
        let mut steps = self.carried_steps(txn.as_mut()).await?;
        steps.ik = Some(own.ik);
        let current = self.current_keys(txn.as_mut()).await?;
        txn.put(Row::KeyPending(KeyPendingRow {
            flow: PendingFlow::AccountRotation { av: own.av.next()? },
            state: steps.encode(),
        }))
        .await?;
        txn.commit().await?;
        let rotation = Rotation {
            av: own.av,
            recovery,
            rotating: &own.device,
            kept,
            current: &current,
        };
        let reached = self.rotate_account(&rotation, &steps, None, None).await?;
        // Another device's change may have taken the second's `av`, so the person starts again from the keys as they are
        // now. Teammates would follow the replace even so.
        if reached != own.av.next()?.next()? {
            return Err(SyncError::EarlierChangeApplied);
        }
        Ok(())
    }
}
