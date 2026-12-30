use async_trait::async_trait;
use tablepro_keys::encoding::{ResetId, random_uuid};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::key_flows::{
    CancelWith, DraftId, KeyApplied, KeyArrival, KeyNoticeKind, KeyState, LockCause, PendingReset, RecoveryKeyDraft,
    ResetActivated, ResetFlows, ResetKind, ResetState, TypedBack,
};
use tablepro_sync::api::transport::{RejectedCode, StepUpChallenge, TransportError};

use super::{
    DraftPurpose, FakeKeyFlows, Model, RESET_HOLD_US, account::notice, check_typed_back, new_draft, same_recovery_key,
};

fn rejected(code: RejectedCode) -> SyncError {
    SyncError::Rejected { code }
}

// Seven days past `held_until` with no activation, the server ends it (0051, Resets).
fn settle(model: &mut Model) {
    let now = model.clock_us;
    let ended = match &mut model.reset {
        Some(reset) if reset.state == ResetState::Pending && now >= reset.held_until_us + RESET_HOLD_US => {
            reset.state = ResetState::Superseded;
            Some(reset.reset)
        }
        _ => None,
    };
    if let Some(reset) = ended {
        if let Some(draft) = model.reset_drafts.remove(&reset) {
            model.drafts.remove(&draft);
        }
        notice(
            model,
            KeyNoticeKind::ResetEnded {
                reset,
                state: ResetState::Superseded,
                replace_recovery_key: false,
            },
        );
    }
}

// Kind 2 comes from an approved device; kind 3 from one that needs approval or that a rotation left out, stepped up;
// any other lock refuses as itself; one pending at most. Each of these is the device's own refusal (0106).
fn may_propose(model: &Model, kind: ResetKind) -> Result<(), SyncError> {
    if pending(model).is_some() {
        return Err(SyncError::NotAllowed {
            what: "propose a reset while one is pending",
        });
    }
    match (kind, &model.key_state) {
        (ResetKind::KeepScopeKeys, KeyState::Approved { .. }) => Ok(()),
        (
            ResetKind::StartEmpty,
            KeyState::NeedsApproval { .. }
            | KeyState::Locked {
                cause: LockCause::LeftOutOfRotation,
            },
        ) => {
            if model.step_up_fresh {
                Ok(())
            } else {
                Err(SyncError::Transport(TransportError::StepUpRequired(StepUpChallenge {
                    acr_values: vec!["urn:tablepro:acr:passkey".to_owned()],
                    max_age_secs: 300,
                })))
            }
        }
        (
            _,
            KeyState::Locked {
                cause: LockCause::LeftOutOfRotation,
            },
        ) => Err(SyncError::NotAllowed {
            what: "propose a reset of that kind from this device",
        }),
        (_, KeyState::Locked { cause }) => Err(SyncError::Locked { cause: *cause }),
        _ => Err(SyncError::NotAllowed {
            what: "propose a reset of that kind from this device",
        }),
    }
}

fn pending(model: &Model) -> Option<&PendingReset> {
    model.reset.as_ref().filter(|reset| reset.state == ResetState::Pending)
}

#[async_trait]
impl ResetFlows for FakeKeyFlows {
    async fn pending_reset(&self) -> Result<Option<PendingReset>, SyncError> {
        let mut model = self.lock();
        settle(&mut model);
        Ok(model.reset.clone())
    }

    async fn begin_reset(&self, kind: ResetKind) -> Result<RecoveryKeyDraft, SyncError> {
        let mut model = self.lock();
        settle(&mut model);
        may_propose(&model, kind)?;
        let (draft, made) = new_draft(&mut model, DraftPurpose::Reset(kind))?;
        Ok(RecoveryKeyDraft {
            draft,
            text: made.text,
            check: made.check,
        })
    }

    async fn finish_reset_proposal(&self, draft: DraftId, typed: TypedBack) -> Result<PendingReset, SyncError> {
        let mut model = self.lock();
        settle(&mut model);
        let held = model
            .drafts
            .get(&draft)
            .cloned()
            .ok_or(SyncError::Unknown { what: "draft" })?;
        let DraftPurpose::Reset(kind) = held.purpose else {
            return Err(SyncError::Unknown { what: "reset draft" });
        };
        check_typed_back(&held, &typed)?;
        // What held when the draft began must hold now, and a draft proposes once.
        may_propose(&model, kind)?;
        if model.reset_drafts.values().any(|proposed| *proposed == draft) {
            return Err(rejected(RejectedCode::BadStatement));
        }
        let reset = PendingReset {
            reset: ResetId(random_uuid()?),
            kind,
            state: ResetState::Pending,
            mine: true,
            proposed_by: None,
            taken_at_us: model.clock_us,
            held_until_us: model.clock_us + RESET_HOLD_US,
        };
        // R' stays with its draft, as the reset's keys wait in the device store, until the reset activates or ends.
        model.reset_drafts.insert(reset.reset, draft);
        model.reset = Some(reset.clone());
        notice(&mut model, KeyNoticeKind::ResetPending { reset: reset.reset });
        Ok(reset)
    }

    async fn cancel_reset(&self, reset: ResetId, with: CancelWith) -> Result<(), SyncError> {
        let mut model = self.lock();
        settle(&mut model);
        if pending(&model).is_none_or(|held| held.reset != reset) {
            return Err(rejected(RejectedCode::BadStatement));
        }
        match &with {
            CancelWith::ThisDevice if !matches!(model.key_state, KeyState::Approved { .. }) => {
                return Err(SyncError::NotAllowed { what: "cancel a reset" });
            }
            CancelWith::RecoveryKey(text) => same_recovery_key(model.recovery.as_ref(), text)?,
            CancelWith::ThisDevice => {}
        }
        if let Some(held) = &mut model.reset {
            held.state = ResetState::Cancelled;
        }
        if let Some(draft) = model.reset_drafts.remove(&reset) {
            model.drafts.remove(&draft);
        }
        notice(
            &mut model,
            KeyNoticeKind::ResetEnded {
                reset,
                state: ResetState::Cancelled,
                replace_recovery_key: false,
            },
        );
        Ok(())
    }

    async fn activate_reset(&self, reset: ResetId) -> Result<ResetActivated, SyncError> {
        let mut model = self.lock();
        settle(&mut model);
        let held = model.reset.clone().filter(|held| held.reset == reset);
        let Some(held) = held else {
            return Err(rejected(RejectedCode::BadStatement));
        };
        if held.state != ResetState::Pending {
            return Err(rejected(RejectedCode::BadStatement));
        }
        if !held.mine {
            return Err(rejected(RejectedCode::WriterBound));
        }
        if model.clock_us < held.held_until_us {
            return Err(rejected(RejectedCode::ResetHeld));
        }
        // R' waits with the reset's keys; without them the activation cannot be built.
        let proposed = model
            .reset_drafts
            .remove(&reset)
            .and_then(|draft| model.drafts.remove(&draft))
            .ok_or(rejected(RejectedCode::BadStatement))?;
        model.recovery = Some(proposed.text);
        if let Some(stored) = &mut model.reset {
            stored.state = ResetState::Active;
        }
        model.av += 1;
        model.history_version = model.av;
        model.devices.retain(|device| device.this_device);
        for team in model.teams.values_mut() {
            team.holder = false;
            team.rotation_due = true;
        }
        self.approve(&mut model)?;
        Ok(ResetActivated::default())
    }

    async fn apply_reset_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = arrival;
        Ok(self.applied())
    }

    async fn resume_reset(&self, reset: ResetId) -> Result<(), SyncError> {
        let _ = reset;
        Ok(())
    }
}
