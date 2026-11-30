// A reset against the server's rules (0106): kind 2 under this device's own key device, the devices a reset can
// start from, the teams a finished reset reaches, and a kind 3 proposer whose reset a rotation ends.

use tablepro_keys::body::KeyBody;
use tablepro_keys::encoding::{AccountId, ResetId, TeamId, Version};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    AccountFlows, CancelWith, DeviceFlows, KeyNoticeKind, KeyState, LockCause, ResetFlows, ResetKind, ResetState,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyVersionState, Row, RowKey, StoppedCause};
use tablepro_sync::api::transport::{RejectedCode, StepUpChallenge, TransportError};
use tablepro_sync_testing::FakeServer;

use crate::harness::{
    Device, approve, arrival, new_account, owned_team, propose_reset, put_rows, stored, stored_in_team, tombstone_of,
};
use crate::rotation::rotate_keeping_only_self;

const DAY_US: i64 = 24 * 3600 * 1_000_000;

fn reset_id(account: AccountId, reset: ResetId) -> String {
    KeyRecordId::Reset { account, reset }.to_wire()
}

// The server takes kind 2 only from a row its proof makes approved, and only when the proposed device certificate
// names that proof's key (0051, Resets), so the proposal names this device's own key device, which it keeps.
#[tokio::test]
async fn a_kind_2_proposal_names_this_device_s_own_key_device_and_the_activation_keeps_it() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let own = a.service.device_keys().await.unwrap().current.unwrap();

    let proposed = propose_reset(&a, ResetKind::KeepScopeKeys).await;
    let Some(KeyBody::Reset(body)) =
        stored(&server, account, "key.reset", &reset_id(account, proposed.reset)).map(|object| object.body)
    else {
        unreachable!("no proposal stored")
    };
    server.advance_clock(7 * DAY_US);
    a.service.activate_reset(proposed.reset).await.unwrap();
    let after = a.service.device_keys().await.unwrap().current.unwrap();

    assert_eq!(body.key_device, own.key_device);
    assert_eq!(body.device.dsk, own.dsk.public().unwrap());
    assert_eq!(body.device.dek, own.dek.public().unwrap());
    assert_eq!(after.key_device, own.key_device);
    assert_eq!(a.av().await, 2);
}

async fn set_personal_state(device: &Device, state: KeyVersionState) {
    let key = RowKey::KeyVersion(ScopeName::Personal, tablepro_keys::encoding::KeyPurpose::Personal);
    let Some(Row::KeyVersion(mut row)) = device.get(key).await else {
        unreachable!("no personal key row")
    };
    match state {
        KeyVersionState::Stopped => row.stop(StoppedCause::CatchUp),
        other => row.state = other,
    }
    put_rows(device, vec![Row::KeyVersion(row)]).await;
}

// A kind 2 reset and a rotation of this device both certify its key device at the same `av`. A rotation whose push
// was never answered waits there, and the reset's end drops only what the reset's ASK signed, so the rotation goes up
// whole.
#[tokio::test]
async fn a_cancelled_kind_2_reset_leaves_a_rotation_of_this_device_whole() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let own = a.service.device_keys().await.unwrap().current.unwrap();
    let proposed = propose_reset(&a, ResetKind::KeepScopeKeys).await;
    a.wire.fail_next_push(TransportError::Network {
        detail: "offline".to_owned(),
    });
    let review = a.service.begin_removal(r, Vec::new()).await.unwrap();
    a.service
        .finish_removal(review.review, Vec::new(), Vec::new())
        .await
        .unwrap_err();

    a.service
        .cancel_reset(proposed.reset, CancelWith::ThisDevice)
        .await
        .unwrap();
    a.service.resume_rotation(Version::new(2).unwrap()).await.unwrap();
    a.server_approves().await;

    let certified = KeyRecordId::Device {
        account,
        key_device: own.key_device,
        av: Version::new(2).unwrap(),
    }
    .to_wire();
    assert!(stored(&server, account, "key.device", &certified).is_some());
    assert_eq!(a.pending_reset_state().await, Some(ResetState::Cancelled));
    assert_eq!(a.av().await, 2);
}

// A lock a new sign-in clears starts no reset of either kind from this sign-in: the refusal is the lock, the device's
// own, and nothing goes up (0106).
#[tokio::test]
async fn a_device_whose_personal_keys_stopped_or_ended_starts_no_reset_and_says_it_is_locked() {
    for (state, cause) in [
        (KeyVersionState::Stopped, LockCause::PersonalStopped),
        (KeyVersionState::Ended, LockCause::AccountEnded),
    ] {
        let server = FakeServer::new();
        let account = new_account();
        let a = Device::new(&server, account, "dev_a").await;
        a.genesis().await;
        set_personal_state(&a, state).await;
        let pushes = a.wire.pushed.lock().unwrap().len();

        for kind in [ResetKind::KeepScopeKeys, ResetKind::StartEmpty] {
            let refused = a.service.begin_reset(kind).await.unwrap_err();
            assert_eq!(refused, SyncError::Locked { cause }, "{kind:?}");
        }
        assert_eq!(a.key_state().await, KeyState::Locked { cause });
        assert_eq!(a.wire.pushed.lock().unwrap().len(), pushes);
    }
}

// A rotation left this device out, and its row no longer holds a key device certified at the current `av`: a reset
// that starts empty is the one it can propose.
#[tokio::test]
async fn a_device_a_rotation_left_out_proposes_a_reset_that_starts_empty() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    rotate_keeping_only_self(&a, &r).await;
    server.unapprove(&b.row);
    b.pull().await;

    let keeping = b.service.begin_reset(ResetKind::KeepScopeKeys).await.unwrap_err();
    let proposed = propose_reset(&b, ResetKind::StartEmpty).await;

    assert!(matches!(keeping, SyncError::NotAllowed { .. }), "{keeping:?}");
    assert_eq!(
        (proposed.kind, proposed.state),
        (ResetKind::StartEmpty, ResetState::Pending)
    );
    assert!(stored(&server, account, "key.reset", &reset_id(account, proposed.reset)).is_some());
}

// One team that refuses the new certificate, as one this account lost its seat in, stops no other team from taking
// it. The reset reads as done, that team is listed with why, and a later pass sends it there once it can (0106).
#[tokio::test]
async fn a_finished_reset_reaches_every_team_it_can_and_lists_the_one_that_waits() {
    for lost in [0, 1] {
        let server = FakeServer::new();
        let account = new_account();
        let a = Device::new(&server, account, "dev_a").await;
        a.genesis().await;
        let teams: [TeamId; 2] = [owned_team(&a).await, owned_team(&a).await];
        let (seatless, kept) = (teams[lost], teams[1 - lost]);
        let proposed = propose_reset(&a, ResetKind::KeepScopeKeys).await;
        server.advance_clock(7 * DAY_US);
        server.set_role(seatless, account, None);
        let member = KeyRecordId::Member {
            account,
            av: Version::new(2).unwrap(),
        }
        .to_wire();

        let activated = a.service.activate_reset(proposed.reset).await.unwrap();
        let reached = stored_in_team(&server, kept, "key.member", &member);
        server.set_role(seatless, account, Some(Role::Owner));
        a.service.resume_reset(proposed.reset).await.unwrap();

        let waiting: Vec<(TeamId, &str)> = activated
            .teams_waiting
            .iter()
            .map(|waiting| (waiting.team, waiting.error.code()))
            .collect();
        assert_eq!(waiting, [(seatless, "sync.seat_required")]);
        assert!(reached);
        assert_eq!(a.pending_reset_state().await, Some(ResetState::Active));
        assert!(stored_in_team(&server, seatless, "key.member", &member));
    }
}

// A kind 3 proposer holds no pin, so no chain verifies the rotation that took its reset's `av`. The certificate there,
// which its own IK signs, ends the reset, as a verified one does on a device with a pin, before the server's
// tombstone could leave it waiting with nothing to finish (0106).
#[tokio::test]
async fn a_kind_3_proposer_sees_a_rotation_end_its_reset() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let d = Device::new(&server, account, "dev_d").await;
    d.pull().await;
    let proposed = propose_reset(&d, ResetKind::StartEmpty).await;
    a.pull().await;

    rotate_keeping_only_self(&a, &r).await;
    d.pull().await;
    d.service
        .apply_reset_objects(arrival(vec![tombstone_of(
            "key.reset",
            &reset_id(account, proposed.reset),
        )]))
        .await
        .unwrap();
    server.advance_clock(7 * DAY_US);
    let finish = d.service.activate_reset(proposed.reset).await.unwrap_err();

    assert_eq!(d.pending_reset_state().await, Some(ResetState::Superseded));
    assert!(d.service.reset_keys(proposed.reset).await.unwrap().is_none());
    assert_eq!(
        finish,
        SyncError::Rejected {
            code: RejectedCode::BadStatement
        }
    );
}

// A certificate at the reset's `av` that the proposal's own IK signs is the proposal's, never another's: it ends
// nothing, whoever serves it.
#[tokio::test]
async fn a_kind_3_proposal_s_own_certificate_served_back_ends_nothing() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let d = Device::new(&server, account, "dev_d").await;
    d.pull().await;
    let proposed = propose_reset(&d, ResetKind::StartEmpty).await;
    let Some(KeyBody::Reset(body)) =
        stored(&server, account, "key.reset", &reset_id(account, proposed.reset)).map(|object| object.body)
    else {
        unreachable!("no proposal stored")
    };
    let own = tablepro_keys::body::KeyObject {
        id: KeyRecordId::Account {
            account,
            av: Version::new(2).unwrap(),
        },
        body: KeyBody::Account(body.account.clone()),
    };

    d.service
        .apply_account_objects(arrival(vec![crate::harness::served(&own)]))
        .await
        .unwrap();

    assert_eq!(d.pending_reset_state().await, Some(ResetState::Pending));
    assert!(d.service.reset_keys(proposed.reset).await.unwrap().is_some());
}

fn step_up_challenge() -> TransportError {
    TransportError::StepUpRequired(StepUpChallenge {
        acr_values: vec!["urn:tablepro:acr:passkey".to_owned()],
        max_age_secs: 300,
    })
}

// A kind 3 proposal a restore lost waits for a step-up, and its notice asks the person once. Dismissed, it stays
// dismissed while every later pass meets the same challenge, until another restore loses the proposal again (0106).
#[tokio::test]
async fn a_dismissed_step_up_notice_comes_back_only_after_another_restore() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let d = Device::new(&server, account, "dev_d").await;
    d.pull().await;
    let backup = server.backup();
    let proposed = propose_reset(&d, ResetKind::StartEmpty).await;
    server.restore(&backup);
    d.pull().await;
    let waits = KeyNoticeKind::ResetWaitsForStepUp { reset: proposed.reset };
    let asking = |device: &Device| {
        device
            .service
            .held_notices()
            .into_iter()
            .filter(|notice| notice.kind == waits)
            .collect::<Vec<_>>()
    };

    d.wire.fail_next_push(step_up_challenge());
    d.service.resume_reset(proposed.reset).await.unwrap_err();
    let asked = asking(&d);
    d.service.dismiss_notice(asked[0].id).await.unwrap();
    d.wire.fail_next_push(step_up_challenge());
    d.service.resume_reset(proposed.reset).await.unwrap_err();
    let after_dismissal = asking(&d).len();
    server.restore(&backup);
    d.pull().await;
    d.wire.fail_next_push(step_up_challenge());
    d.service.resume_reset(proposed.reset).await.unwrap_err();
    let after_another_restore = asking(&d).len();

    assert_eq!(asked.len(), 1);
    assert_eq!(after_dismissal, 0);
    assert_eq!(after_another_restore, 1);
}
