// Approving a device (0056): the session as both people run it, and each refusal with its code.

use tablepro_keys::body::{KeyBody, KeyObject, WrapBody};
use tablepro_keys::encoding::{AccountId, TeamId, Version, WrapPurpose, random_uuid};
use tablepro_keys::keys::{DeviceKeys, Ed25519Public};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::trust::{PinHow, TrustPlaintext};
use tablepro_keys::wrap::{Wrap, Wrapper, device_target};
use tablepro_records::Kind;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{ChangeTag, KindName, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, ArrivalOrder, DeviceFlows, KeyArrival, KeyState, SessionEnd, SessionPhase, ShownAs,
    TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{ComparedNameRow, KeyPinRow, Row, RowKey, ScopeRow, Table};
use tablepro_sync::api::transport::{PulledRecord, RejectedCode, TransportError};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::key_flows::HookCall;
use tablepro_sync_testing::service::ScopeOwner;

use crate::harness::{Device, approve, new_account, owned_team, put_rows, stored, team_pass};

fn pulled(object: &KeyObject) -> PulledRecord {
    let fields = object.fields_json();
    PulledRecord {
        kind: KindName::parse(object.id.kind().name()).unwrap(),
        record_id: object.id.to_wire(),
        tag: ChangeTag::Service("tag".to_owned()),
        fields: Some(serde_json::from_str(&fields).unwrap()),
        fields_json: Some(fields),
        deleted: None,
        service: None,
    }
}

fn arrival(records: Vec<PulledRecord>) -> KeyArrival {
    KeyArrival {
        scope: ScopeName::Personal,
        records,
        order: ArrivalOrder::InOrder,
        in_force: None,
    }
}

// The server's limit holds every call back for the time it names, a request's included. The sheet reads as asking all
// the while, and the request goes up once the wait is over.
#[tokio::test]
async fn a_request_the_server_s_limit_holds_back_waits_and_goes_up() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let limited = TransportError::RateLimited {
        retry_after_ms: Some(30_000),
    };

    n.wire.fail_next_push(limited.clone());
    let request = n.service.request_approval().await.unwrap();
    n.wire.fail_next_push(limited);
    let held = n.service.approval_session(request).await.unwrap().phase;
    let id = KeyRecordId::Request { request }.to_wire();
    let sent_early = stored(&server, account, "key.request", &id).is_some();
    let sent = n.service.approval_session(request).await.unwrap().phase;

    assert_eq!((held, sent), (SessionPhase::Open, SessionPhase::Open));
    assert!(!sent_early);
    assert!(stored(&server, account, "key.request", &id).is_some());
}

// The approver's steps wait the same way. The choice and the match are saved before they are sent, so each reads as made
// and goes up at a later read of the session.
#[tokio::test]
async fn an_approver_s_steps_the_server_s_limit_holds_back_wait_and_go_up() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    let limited = TransportError::RateLimited {
        retry_after_ms: Some(30_000),
    };
    let nonce = KeyRecordId::Sas {
        request,
        step: tablepro_keys::record_id::SasStep::Nonce,
    }
    .to_wire();

    a.wire.fail_next_push(limited.clone());
    let chosen = a.service.choose_request(request).await.unwrap().phase;
    let sent_early = stored(&server, account, "key.sas", &nonce).is_some();
    a.service.approval_session(request).await.unwrap();
    let sent = stored(&server, account, "key.sas", &nonce).is_some();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.fail_next_push(limited);
    let confirmed = a.service.confirm_session(request).await.unwrap().phase;
    let approved = a.service.approval_session(request).await.unwrap().phase;

    assert_eq!((chosen, sent_early, sent), (SessionPhase::Chosen, false, true));
    assert_eq!((confirmed, approved), (SessionPhase::Confirmed, SessionPhase::Approved));
}

#[tokio::test]
async fn an_approved_device_approves_a_new_one_after_both_see_the_same_words() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;

    let request = approve(&n, &a).await;

    assert_eq!(n.av().await, 1);
    let n_device = n.service.device_keys().await.unwrap().current.unwrap();
    let a_device = a.service.device_keys().await.unwrap().current.unwrap();
    assert_eq!(
        n.device_pins()
            .await
            .iter()
            .map(|pin| pin.key_device)
            .collect::<Vec<_>>(),
        vec![a_device.key_device]
    );
    assert!(
        a.device_pins()
            .await
            .iter()
            .any(|pin| pin.key_device == n_device.key_device)
    );
    assert_eq!(n.pin(account).await.unwrap().ik, a.pin(account).await.unwrap().ik);
    let id = KeyRecordId::Device {
        account,
        key_device: n_device.key_device,
        av: tablepro_keys::encoding::Version::FIRST,
    };
    assert!(stored(&server, account, "key.device", &id.to_wire()).is_some());
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Approved
    );
}

// Each side's sheet polls every 1.5 s while its session runs, and each poll asks only for the personal scope's pull
// that brings the other side's step, never a pass over every scope (0051, Rate limits). An ended session asks for none.
#[tokio::test]
async fn a_running_session_s_poll_asks_only_for_the_personal_scope() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    let (n_before, a_before) = (n.hooks.calls().len(), a.hooks.calls().len());

    n.service.approval_session(request).await.unwrap();
    a.service.approval_session(request).await.unwrap();

    let (n_asked, a_asked) = (
        n.hooks.calls()[n_before..].to_vec(),
        a.hooks.calls()[a_before..].to_vec(),
    );
    assert_eq!(n_asked, [HookCall::ApprovalPoll]);
    assert_eq!(a_asked, [HookCall::ApprovalPoll]);
}

#[tokio::test]
async fn an_ended_session_s_poll_asks_for_no_pull() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = approve(&n, &a).await;
    let (n_before, a_before) = (n.hooks.calls().len(), a.hooks.calls().len());

    n.service.approval_session(request).await.unwrap();
    a.service.approval_session(request).await.unwrap();

    assert!(!n.hooks.calls()[n_before..].contains(&HookCall::ApprovalPoll));
    assert!(!a.hooks.calls()[a_before..].contains(&HookCall::ApprovalPoll));
}

// The approver lists the request with the row that wrote it, which the server serves beside it and the app names.
#[tokio::test]
async fn the_approver_lists_a_request_with_the_row_that_wrote_it() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();

    a.pull().await;
    let listed = a.service.approval_requests().await.unwrap();

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].request, request);
    assert_eq!(listed[0].device, Some(n.row.clone()));
    assert_eq!(listed[0].expires_at_us, listed[0].requested_at_us + 600 * 1_000_000);
}

// N signs out: the row that asked for its key device holds none now, yet the key device stays certified until a
// removal. A lists it with no row, and with the row that asked for it, which only names it; a request A never
// approved does not rename it.
#[tokio::test]
async fn a_signed_out_device_s_key_device_keeps_the_row_that_asked_for_it() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    approve(&n, &a).await;
    let old = n.service.device_keys().await.unwrap().current.unwrap().key_device;

    n.service.sign_out().await.unwrap();
    a.pull().await;
    // Another signed-in device writes a request that names the old key device; A never approves it.
    let stranger = DeviceKeys::generate().unwrap();
    let forged = KeyObject {
        id: KeyRecordId::Request {
            request: tablepro_keys::encoding::RequestId(uuid::Uuid::from_u128(u128::MAX)),
        },
        body: KeyBody::Request(tablepro_keys::body::RequestBody {
            key_device: old,
            dek: stranger.dek.public().unwrap(),
            dsk: stranger.dsk.public().unwrap(),
            commit: [7; 32],
        }),
    };
    let mut served = pulled(&forged);
    served.service = Some(tablepro_sync::api::transport::ServiceMeta {
        version: 1,
        revision: 1,
        epoch: server.epoch(),
        updated_at_us: server.now_us(),
        taken_at_us: server.now_us(),
        held_until_us: None,
        expires_at_us: None,
        updated_by: None,
        updated_device: Some(tablepro_sync::api::ids::DeviceRowId("dev_stranger".to_owned())),
        updated_by_name: None,
    });
    a.service.apply_session_objects(arrival(vec![served])).await.unwrap();
    let listed = a.service.account_devices().await.unwrap();

    let signed_out = listed.iter().find(|device| device.key_device == old).unwrap();
    assert_eq!(signed_out.device, None);
    assert_eq!(signed_out.requested_by, Some(n.row.clone()));
    let own = listed.iter().find(|device| device.this_device).unwrap();
    assert_eq!(own.requested_by, None);
}

#[tokio::test]
async fn a_second_open_request_from_one_row_is_request_pending() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    n.service.request_approval().await.unwrap();

    let second = n.service.request_approval().await.unwrap_err();

    assert_eq!(
        second,
        SyncError::Rejected {
            code: RejectedCode::RequestPending
        }
    );
}

#[tokio::test]
async fn an_approver_that_answers_second_finds_the_session_taken() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    b.pull().await;
    a.service.choose_request(request).await.unwrap();

    let second = b.service.choose_request(request).await.unwrap();
    b.pull().await;

    assert_eq!(second.phase, SessionPhase::TakenElsewhere);
    assert!(b.service.approval_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_reveal_that_does_not_open_the_commitment_ends_the_session_with_a_commitment_cancel() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    let forged = KeyObject {
        id: KeyRecordId::Sas {
            request,
            step: tablepro_keys::record_id::SasStep::Reveal,
        },
        body: KeyBody::Sas(tablepro_keys::body::SasBody::Reveal { r: [0x5a; 32] }),
    };

    let applied = a
        .service
        .apply_session_objects(arrival(vec![pulled(&forged)]))
        .await
        .unwrap();
    a.service.resume_approval(request).await.unwrap();

    assert_eq!(
        applied
            .refused
            .iter()
            .map(|refused| refused.error.code())
            .collect::<Vec<_>>(),
        vec!["keys.commitment"]
    );
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Cancelled {
            reason: SessionEnd::Commitment
        }
    );
    let cancel = stored(&server, account, "key.sas", &format!("{}/cancel", request.to_wire())).unwrap();
    assert!(cancel.fields_json().contains("\"commitment\""));
}

#[tokio::test]
async fn words_that_differ_end_the_session_with_a_mismatch_on_both_sides() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;

    n.service.words_differ(request).await.unwrap();
    a.pull().await;

    let mismatch = SessionPhase::Cancelled {
        reason: SessionEnd::Mismatch,
    };
    assert_eq!(n.service.approval_session(request).await.unwrap().phase, mismatch);
    assert_eq!(a.service.approval_session(request).await.unwrap().phase, mismatch);
    assert_eq!(
        n.service.confirm_session(request).await.unwrap_err().code(),
        "keys.session"
    );
}

// The server purges a request whose words the approver compared and serves the same request again: the session stays
// ended, and the approver never compares it a second time.
#[tokio::test]
async fn a_compared_request_the_server_purges_and_serves_again_never_reopens() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.service.words_differ(request).await.unwrap();
    let id = KeyRecordId::Request { request }.to_wire();
    let served = stored(&server, account, "key.request", &id).unwrap();

    a.service
        .apply_session_objects(arrival(vec![crate::harness::tombstone_of("key.request", &id)]))
        .await
        .unwrap();
    a.service
        .apply_session_objects(arrival(vec![pulled(&served)]))
        .await
        .unwrap();

    let listed = a.service.approval_requests().await.unwrap();
    assert!(listed.iter().all(|listed| listed.request != request));
    assert_eq!(
        a.service.choose_request(request).await.unwrap_err().code(),
        "keys.session"
    );
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Cancelled {
            reason: SessionEnd::Mismatch
        }
    );
}

#[tokio::test]
async fn words_differ_before_any_words_is_keys_session() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();

    let error = n.service.words_differ(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.session");
}

#[tokio::test]
async fn a_session_past_expires_at_takes_no_step() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.advance(600 * 1_000_000);

    let error = a.service.choose_request(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.session");
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Expired
    );
    assert!(a.service.approval_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_cancel_from_either_side_ends_the_session_for_both() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();

    a.service.cancel_session(request).await.unwrap();
    n.pull().await;

    let user = SessionPhase::Cancelled {
        reason: SessionEnd::User,
    };
    assert_eq!(n.service.approval_session(request).await.unwrap().phase, user);
    assert_eq!(a.service.approval_session(request).await.unwrap().phase, user);
}

// Only memory holds r_N before the reveal. N restarts after A picked its request: the session ends with N's cancel, A
// sees it end, and N asks again with a new request, which the server takes once the first is closed (0056, An ended
// session never reopens).
#[tokio::test]
async fn a_restart_before_the_reveal_ends_the_session_and_the_device_asks_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    let n = n.reopen(tablepro_sync::api::state::Opened::FRESH).await;

    n.pull().await;
    let ended = n.service.approval_session(request).await.unwrap().phase;
    a.pull().await;
    let seen = a.service.approval_session(request).await.unwrap().phase;
    let again = n.service.request_approval().await.unwrap();

    let user = SessionPhase::Cancelled {
        reason: SessionEnd::User,
    };
    assert_eq!(ended, user);
    assert_eq!(seen, user);
    assert_ne!(again, request);
    assert!(matches!(n.key_state().await, KeyState::NeedsApproval { request: Some(asked) } if asked == again));
}

// A restarts after its `nonce` step and before N's reveal: it holds no comparison to check the reveal with, so it ends
// the session with its cancel instead of showing words.
#[tokio::test]
async fn an_approver_restarted_before_the_reveal_ends_the_session() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    let a = a.reopen(tablepro_sync::api::state::Opened::FRESH).await;

    n.pull().await;
    n.service.approval_session(request).await.unwrap();
    a.pull().await;
    let ended = a.service.approval_session(request).await.unwrap().phase;
    n.pull().await;

    let user = SessionPhase::Cancelled {
        reason: SessionEnd::User,
    };
    assert_eq!(ended, user);
    assert_eq!(n.service.approval_session(request).await.unwrap().phase, user);
}

// N reads A's `nonce` step and the commit that keeps it does not land: the comparison stays where the row is, so the
// same step read again moves the session on to its reveal.
#[tokio::test]
async fn a_nonce_step_whose_commit_did_not_land_is_taken_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    let id = KeyRecordId::Sas {
        request,
        step: tablepro_keys::record_id::SasStep::Nonce,
    }
    .to_wire();
    let nonce = crate::harness::served(&stored(&server, account, "key.sas", &id).unwrap());
    n.fail_next_commit();

    let failed = n.service.apply_session_objects(arrival(vec![nonce.clone()])).await;
    let again = n.service.apply_session_objects(arrival(vec![nonce])).await.unwrap();
    let phase = n.service.approval_session(request).await.unwrap().phase;

    assert!(failed.is_err());
    assert!(again.refused.is_empty(), "{again:?}");
    assert!(matches!(phase, SessionPhase::Compare { .. }), "{phase:?}");
}

// A reads N's reveal and the commit that keeps it does not land: A's comparison stays until a row past the reveal
// commits, so the same reveal read again shows A its words instead of ending the session.
#[tokio::test]
async fn a_reveal_whose_commit_did_not_land_is_taken_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.service.approval_session(request).await.unwrap();
    let id = KeyRecordId::Sas {
        request,
        step: tablepro_keys::record_id::SasStep::Reveal,
    }
    .to_wire();
    let reveal = crate::harness::served(&stored(&server, account, "key.sas", &id).unwrap());
    a.fail_next_commit();

    let failed = a.service.apply_session_objects(arrival(vec![reveal.clone()])).await;
    let again = a.service.apply_session_objects(arrival(vec![reveal])).await.unwrap();
    let phase = a.service.approval_session(request).await.unwrap().phase;

    assert!(failed.is_err());
    assert!(again.refused.is_empty(), "{again:?}");
    assert!(matches!(phase, SessionPhase::Compare { .. }), "{phase:?}");
}

// A server-made approval: a device certificate the server replays at the new key device's id, with wraps signed by a
// key the new device never compared. N refuses it and keeps the keys it had.
#[tokio::test]
async fn an_approval_wrapped_under_a_dsk_the_new_device_did_not_compare_is_keys_not_compared() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    assert_eq!(
        n.service.confirm_session(request).await.unwrap().phase,
        SessionPhase::Confirmed
    );
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    let mut txn = a.txn().await;
    let own = a.service.own_account(txn.as_mut()).await.unwrap().unwrap();
    drop(txn);
    let certificate = tablepro_keys::cert::DeviceCertificate::sign(
        &crate::harness::origin(),
        account,
        own.av,
        pending.key_device,
        pending.dek.public().unwrap(),
        pending.dsk.public().unwrap(),
        &own.keys.ask,
    )
    .unwrap();
    let server_key = DeviceKeys::generate().unwrap();
    let wrapper = Wrapper {
        account,
        av: own.av,
        key_device: own.device.key_device,
    };
    let account_wrap = Wrap::seal_account(
        &crate::harness::origin(),
        device_target(account, WrapPurpose::Account, own.av, pending.key_device),
        &pending.dek.public().unwrap(),
        &own.keys,
        wrapper,
        &server_key.dsk,
    )
    .unwrap();
    let trust_wrap = Wrap::seal_trust(
        &crate::harness::origin(),
        device_target(account, WrapPurpose::Trust, own.av, pending.key_device),
        &pending.dek.public().unwrap(),
        &TrustPlaintext::default(),
        wrapper,
        &server_key.dsk,
    )
    .unwrap();
    let objects = [
        KeyObject {
            id: KeyRecordId::Device {
                account,
                key_device: pending.key_device,
                av: own.av,
            },
            body: KeyBody::Device(tablepro_keys::body::DeviceBody::of(&certificate)),
        },
        KeyObject {
            id: KeyRecordId::Wrap(account_wrap.target),
            body: KeyBody::Wrap(WrapBody::of(&account_wrap)),
        },
        KeyObject {
            id: KeyRecordId::Wrap(trust_wrap.target),
            body: KeyBody::Wrap(WrapBody::of(&trust_wrap)),
        },
    ];
    n.service
        .apply_account_objects(arrival(objects.iter().map(pulled).collect()))
        .await
        .unwrap();

    let error = n.service.resume_approval(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.not_compared");
    assert!(n.service.device_keys().await.unwrap().pending.is_none());
    assert!(!matches!(n.key_state().await, KeyState::Approved { .. }));
}

// A rotation that keeps A passes the `av` A built the approval at: the server refuses it, and A builds it again at
// the new `av` after its pull, which N then takes.
#[tokio::test]
async fn an_approval_built_at_an_av_a_rotation_passed_is_built_again_at_the_new_av() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.refuse_next_push(RejectedCode::BadStatement);

    let confirmed = a.service.confirm_session(request).await.unwrap();
    crate::rotation::rotate_keeping_only_self(&a, &r).await;
    a.server_approves().await;
    a.pull().await;
    a.service.resume_approval(request).await.unwrap();
    n.pull().await;
    let merged = n.service.confirm_session(request).await.unwrap();

    assert_eq!(confirmed.phase, SessionPhase::Confirmed);
    assert_eq!(merged.phase, SessionPhase::Approved);
    n.server_approves().await;
    assert_eq!(n.av().await, 2);
}

#[tokio::test]
async fn a_device_that_already_holds_the_account_s_keys_does_not_ask() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;

    let error = a.service.request_approval().await.unwrap_err();

    assert_eq!(error.code(), "sync.not_allowed");
}

// A replace changes IK, which the words covered: the session ends, and N asks again.
#[tokio::test]
async fn a_replace_during_a_session_ends_it_with_keys_session() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    let draft = a.service.begin_replace(r).await.unwrap();
    a.service
        .finish_replace(
            draft.recovery.draft,
            crate::harness::typed_back(&draft.recovery),
            Vec::new(),
        )
        .await
        .unwrap();
    a.server_approves().await;
    a.pull().await;

    let error = a.service.confirm_session(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.session");
}

// The approval applied before `expires_at`; N, offline until after it, still takes it once it pulls.
#[tokio::test]
async fn n_takes_an_approval_that_applied_in_time_however_late_it_pulls() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    n.service.confirm_session(request).await.unwrap();
    a.service.confirm_session(request).await.unwrap();
    n.advance(700 * 1_000_000);

    n.pull().await;
    let session = n.service.approval_session(request).await.unwrap();

    assert_eq!(session.phase, SessionPhase::Approved);
}

// A device a rotation left out asks again: a new key device id, its old keys kept until the approval applies, and
// the approver as its only own-device pin.
#[tokio::test]
async fn a_device_left_out_of_a_rotation_is_approved_again_under_a_new_key_device() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let before = b.service.device_keys().await.unwrap().current.unwrap().key_device;
    crate::rotation::rotate_keeping_only_self(&a, &r).await;
    a.server_approves().await;
    b.pull().await;

    approve(&b, &a).await;

    let after = b.service.device_keys().await.unwrap().current.unwrap().key_device;
    let a_device = a.service.device_keys().await.unwrap().current.unwrap().key_device;
    assert_ne!(after, before);
    assert_eq!(b.av().await, 2);
    assert_eq!(
        b.device_pins()
            .await
            .iter()
            .map(|pin| pin.key_device)
            .collect::<Vec<_>>(),
        vec![a_device]
    );
}

// A reset elsewhere leaves this device's own account under an IK it never saw endorsed, so it locks. Approved by the
// resetting device, it takes that device's pin and the lock clears.
#[tokio::test]
async fn a_device_locked_by_its_own_account_s_reset_is_approved_by_the_resetting_device() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let reset = crate::harness::propose_reset(&a, tablepro_sync::api::key_flows::ResetKind::KeepScopeKeys).await;
    server.advance_clock(7 * 24 * 3600 * 1_000_000);
    tablepro_sync::api::key_flows::ResetFlows::activate_reset(&a.service, reset.reset)
        .await
        .unwrap();
    a.server_approves().await;
    a.pull().await;
    // A restore can bring back the row an activation removed.
    server.put_back_row(&b.row);
    b.pull().await;
    let locked = b.key_state().await;

    approve(&b, &a).await;

    assert!(matches!(locked, KeyState::Locked { .. }), "{locked:?}");
    assert_eq!(b.av().await, 2);
    assert_eq!(b.pin(account).await.unwrap().ik, a.pin(account).await.unwrap().ik);
}

async fn stop_personal(device: &Device) {
    let key = tablepro_sync::api::state::RowKey::KeyVersion(
        ScopeName::Personal,
        tablepro_keys::encoding::KeyPurpose::Personal,
    );
    let Some(tablepro_sync::api::state::Row::KeyVersion(mut row)) = device.get(key).await else {
        unreachable!("no personal key row")
    };
    row.stop(tablepro_sync::api::state::StoppedCause::CatchUp);
    let mut txn = device.txn().await;
    txn.put(tablepro_sync::api::state::Row::KeyVersion(row)).await.unwrap();
    txn.commit().await.unwrap();
}

// A personal stop clears only through an approval that brings the version signed under the current `av` (0056,
// Approving a device, step 7), so a stopped device must be able to ask.
#[tokio::test]
async fn a_device_stopped_on_its_personal_key_asks_again_and_the_approval_clears_the_stop() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    stop_personal(&b).await;
    let stopped = b.key_state().await;

    approve(&b, &a).await;

    assert_eq!(
        stopped,
        KeyState::Locked {
            cause: tablepro_sync::api::key_flows::LockCause::PersonalStopped
        }
    );
    assert_eq!(b.av().await, 1);
}

// A file with no anchor handles no secret until another device approves it again (0054, A stale file).
#[tokio::test]
async fn an_unanchored_device_asks_again_and_the_approval_clears_the_lock() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let b = b
        .reopen(crate::harness::opened_with(
            tablepro_sync::api::state::KeyTrust::Unanchored,
        ))
        .await;
    let unanchored = b.key_state().await;

    approve(&b, &a).await;

    assert_eq!(
        unanchored,
        KeyState::Locked {
            cause: tablepro_sync::api::key_flows::LockCause::Unanchored
        }
    );
    assert_eq!(b.av().await, 1);
}

// The envelope floors a file with no anchor holds were never verified, so the approval that starts it over from the
// approver's view drops them with its own pins and versions (0054, A stale file).
#[tokio::test]
async fn an_approval_of_an_unanchored_file_drops_the_envelope_floors_it_held() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let b = b
        .reopen(crate::harness::opened_with(
            tablepro_sync::api::state::KeyTrust::Unanchored,
        ))
        .await;
    let planted = tablepro_sync::api::state::KeyEnvelopeRow {
        scope: ScopeName::Personal,
        record_id: "connection/planted/password".to_owned(),
        kv: tablepro_keys::encoding::Version::new(9).unwrap(),
    };
    crate::harness::put_rows(&b, vec![tablepro_sync::api::state::Row::KeyEnvelope(planted)]).await;
    let held = b.rows(tablepro_sync::api::state::Table::KeyEnvelopes).await.len();

    approve(&b, &a).await;

    assert_eq!(held, 1);
    assert!(b.rows(tablepro_sync::api::state::Table::KeyEnvelopes).await.is_empty());
    assert!(matches!(b.key_state().await, KeyState::Approved { .. }));
}

#[tokio::test]
async fn an_approver_with_no_anchor_or_still_rebuilding_does_not_approve() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    let a = a
        .reopen(crate::harness::opened_with(
            tablepro_sync::api::state::KeyTrust::Unanchored,
        ))
        .await;
    a.pull().await;

    let unanchored = a.service.choose_request(request).await.unwrap_err();
    let listed = a.service.approval_requests().await.unwrap_err();
    let a = a
        .reopen(crate::harness::opened_with(
            tablepro_sync::api::state::KeyTrust::Rebuild {
                checkpoint: Box::default(),
            },
        ))
        .await;
    let rebuilding = a.service.choose_request(request).await.unwrap_err();

    assert_eq!(unanchored.code(), "sync.locked");
    assert_eq!(listed.code(), "sync.locked");
    assert_eq!(rebuilding.code(), "sync.not_allowed");
}

// The server applied the approval and its answer was lost: the retry sends the same objects, sealed once, and A
// keeps N as an own-device pin.
#[tokio::test]
async fn an_approval_whose_answer_was_lost_goes_up_again_unchanged_and_pins_the_new_device() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.lose_next_answer();

    let lost = a.service.confirm_session(request).await.unwrap();
    let first = a.wire.last_push_by_id();
    a.service.resume_approval(request).await.unwrap();
    let second = a.wire.last_push_by_id();
    n.pull().await;
    let merged = n.service.confirm_session(request).await.unwrap();

    assert_eq!(lost.phase, SessionPhase::Confirmed);
    assert_eq!(first, second);
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Approved
    );
    let pending = n.service.device_keys().await.unwrap().current.unwrap();
    assert!(
        a.device_pins()
            .await
            .iter()
            .any(|pin| pin.key_device == pending.key_device)
    );
    assert_eq!(merged.phase, SessionPhase::Approved);
}

async fn compared_session(n: &Device, a: &Device) -> tablepro_keys::encoding::RequestId {
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.service.confirm_session(request).await.unwrap();
    n.pull().await;
    request
}

// N's tables and its device keys cannot change in one write: whichever lands first, the merge finishes on resume.
#[tokio::test]
async fn a_merge_whose_commit_did_not_land_resumes() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    n.service.confirm_session(request).await.unwrap();
    a.service.confirm_session(request).await.unwrap();
    n.pull().await;
    n.fail_next_commit();

    let failed = n.service.resume_approval(request).await;
    n.service.resume_approval(request).await.unwrap();
    n.server_approves().await;

    assert!(failed.is_err());
    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Approved
    );
    assert_eq!(n.av().await, 1);
}

#[tokio::test]
async fn a_merge_whose_device_key_switch_did_not_land_resumes() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    n.fail_next_device_keys_write();

    let failed = n.service.confirm_session(request).await;
    n.service.resume_approval(request).await.unwrap();
    n.server_approves().await;

    assert!(failed.is_err());
    assert_eq!(n.av().await, 1);
}

// An approval replaces the device keys and the account keys a device held (0056, Keys, Erasing).
#[tokio::test]
async fn an_approval_erases_the_account_keys_the_device_held_before() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    crate::rotation::rotate_keeping_only_self(&a, &r).await;
    a.server_approves().await;
    b.pull().await;
    let old = tablepro_sync::api::device_store::DeviceItem::AccountKeys {
        origin: crate::harness::origin(),
        account,
        av: tablepro_keys::encoding::Version::FIRST,
    };
    let held_before = b.store.inner.holds(&old);

    approve(&b, &a).await;

    assert!(held_before);
    assert!(!b.store.inner.holds(&old));
    assert_eq!(b.av().await, 2);
}

// The server purges the request once the session ended; N, its device key switch still owed, keeps what it needs.
#[tokio::test]
async fn a_purge_after_the_merge_keeps_the_owed_device_key_switch() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    n.fail_next_device_keys_write();
    n.service.confirm_session(request).await.unwrap_err();
    let id = KeyRecordId::Request { request };

    n.service
        .apply_session_objects(crate::harness::arrival(vec![crate::harness::tombstone_of(
            "key.request",
            &id.to_wire(),
        )]))
        .await
        .unwrap();
    n.service.resume_approval(request).await.unwrap();
    n.server_approves().await;

    assert_eq!(n.av().await, 1);
}

// The approver's push met another copy at its ids: it waits for the pull instead of sealing again, and sends the same
// objects when it goes up again.
#[tokio::test]
async fn an_approval_refused_create_only_is_not_sealed_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.refuse_next_push(RejectedCode::CreateOnly);

    let refused = a.service.confirm_session(request).await.unwrap();
    let first = a.wire.last_push_by_id();
    a.service.resume_approval(request).await.unwrap();
    let second = a.wire.last_push_by_id();

    assert_eq!(refused.phase, SessionPhase::Confirmed);
    assert_eq!(first, second);
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Approved
    );
}

// A recovery whose change set never went up still needs the device keys it drew: the device asks for no approval
// until it settles.
#[tokio::test]
async fn a_device_whose_rotation_still_settles_does_not_ask_for_approval() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    n.wire
        .fail_next_push(tablepro_sync::api::transport::TransportError::Network {
            detail: "offline".to_owned(),
        });
    tablepro_sync::api::key_flows::DeviceFlows::recover(&n.service, r)
        .await
        .unwrap_err();

    let error = n.service.request_approval().await.unwrap_err();

    assert_eq!(error.code(), "sync.not_allowed");
}

// A and N compared words; then an approval for N's key device arrives with its `account` and `trust` wraps signed by
// a DSK of the server's own, which N never compared. Returns N, the request and the DSK N's request drew.
async fn approval_under_an_uncompared_dsk(
    server: &std::sync::Arc<FakeServer>,
    account: tablepro_keys::encoding::AccountId,
    on_disk: bool,
) -> (Device, tablepro_keys::encoding::RequestId, [u8; 32]) {
    let device = |row| async move {
        if on_disk {
            Device::on_disk(server, account, row).await
        } else {
            Device::new(server, account, row).await
        }
    };
    let a = device("dev_a").await;
    a.genesis().await;
    let n = device("dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    assert_eq!(
        n.service.confirm_session(request).await.unwrap().phase,
        SessionPhase::Confirmed
    );
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    let mut txn = a.txn().await;
    let own = a.service.own_account(txn.as_mut()).await.unwrap().unwrap();
    drop(txn);
    let certificate = tablepro_keys::cert::DeviceCertificate::sign(
        &crate::harness::origin(),
        account,
        own.av,
        pending.key_device,
        pending.dek.public().unwrap(),
        pending.dsk.public().unwrap(),
        &own.keys.ask,
    )
    .unwrap();
    let server_key = DeviceKeys::generate().unwrap();
    let wrapper = Wrapper {
        account,
        av: own.av,
        key_device: own.device.key_device,
    };
    let account_wrap = Wrap::seal_account(
        &crate::harness::origin(),
        device_target(account, WrapPurpose::Account, own.av, pending.key_device),
        &pending.dek.public().unwrap(),
        &own.keys,
        wrapper,
        &server_key.dsk,
    )
    .unwrap();
    let trust_wrap = Wrap::seal_trust(
        &crate::harness::origin(),
        device_target(account, WrapPurpose::Trust, own.av, pending.key_device),
        &pending.dek.public().unwrap(),
        &TrustPlaintext::default(),
        wrapper,
        &server_key.dsk,
    )
    .unwrap();
    let objects = [
        KeyObject {
            id: KeyRecordId::Device {
                account,
                key_device: pending.key_device,
                av: own.av,
            },
            body: KeyBody::Device(tablepro_keys::body::DeviceBody::of(&certificate)),
        },
        KeyObject {
            id: KeyRecordId::Wrap(account_wrap.target),
            body: KeyBody::Wrap(WrapBody::of(&account_wrap)),
        },
        KeyObject {
            id: KeyRecordId::Wrap(trust_wrap.target),
            body: KeyBody::Wrap(WrapBody::of(&trust_wrap)),
        },
    ];
    n.service
        .apply_account_objects(arrival(objects.iter().map(pulled).collect()))
        .await
        .unwrap();
    let dsk = pending.dsk.public().unwrap().0;
    (n, request, dsk)
}

// N refuses an approval the server applied: it ends the session with no cancel step and revokes the key device the
// server bound to its row, so the row holds none (0064).
#[tokio::test]
async fn n_refusing_an_approval_the_server_applied_revokes_the_key_device() {
    let server = FakeServer::new();
    let account = new_account();
    let (n, request, dsk) = approval_under_an_uncompared_dsk(&server, account, false).await;
    server.approve(&n.row, dsk);
    let pushes = n.wire.pushed.lock().unwrap().len();

    let error = n.service.resume_approval(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.not_compared");
    assert!(!server.is_approved(&n.row));
    assert_eq!(n.wire.pushed.lock().unwrap().len(), pushes);
    assert!(n.service.device_keys().await.unwrap().pending.is_none());
}

// The row the refused key device was bound to is gone already: the revoke is met and the device may ask again.
#[tokio::test]
async fn a_revoke_answered_device_removed_is_met() {
    let server = FakeServer::new();
    let account = new_account();
    let (n, request, dsk) = approval_under_an_uncompared_dsk(&server, account, false).await;
    server.approve(&n.row, dsk);
    let key_device = n.service.device_keys().await.unwrap().pending.unwrap().key_device;
    server.plant(
        ScopeOwner::Personal(account),
        Kind::KeyDevice,
        &format!("{}/{}/1", account.to_wire(), key_device.to_wire()),
        serde_json::Value::Null,
    );
    n.wire
        .fail_next_revoke(tablepro_sync::api::transport::TransportError::DeviceRemoved);

    n.service.resume_approval(request).await.unwrap_err();

    assert!(n.service.device_keys().await.unwrap().pending.is_none());
    n.service.request_approval().await.unwrap();
}

// The real state file has one connection, so a flow that begins a transaction while it holds one waits out sqlx's
// acquire timeout and fails with `sync.state.io`. Each side of the session runs here on that file.

#[tokio::test]
async fn both_sides_of_a_session_finish_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;

    let request = approve(&n, &a).await;

    assert_eq!(n.av().await, 1);
    assert_eq!(
        a.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Approved
    );
}

#[tokio::test]
async fn a_cancel_and_words_that_differ_end_sessions_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;
    n.pull().await;
    let cancelled = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(cancelled).await.unwrap();
    a.service.cancel_session(cancelled).await.unwrap();
    n.pull().await;
    let differs = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(differs).await.unwrap();
    n.pull().await;
    n.words(differs).await;

    n.service.words_differ(differs).await.unwrap();
    a.pull().await;

    let user = SessionPhase::Cancelled {
        reason: SessionEnd::User,
    };
    let mismatch = SessionPhase::Cancelled {
        reason: SessionEnd::Mismatch,
    };
    assert_eq!(n.service.approval_session(cancelled).await.unwrap().phase, user);
    assert_eq!(a.service.approval_session(differs).await.unwrap().phase, mismatch);
}

#[tokio::test]
async fn a_replace_during_a_session_sends_the_cancel_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    let draft = a.service.begin_replace(r).await.unwrap();
    a.service
        .finish_replace(
            draft.recovery.draft,
            crate::harness::typed_back(&draft.recovery),
            Vec::new(),
        )
        .await
        .unwrap();
    a.server_approves().await;
    a.pull().await;

    let error = a.service.confirm_session(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.session");
    let cancel = format!("{}/cancel", request.to_wire());
    let sent = a
        .wire
        .pushed
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .any(|change| change.kind.as_str() == "key.sas" && change.record_id == cancel);
    assert!(sent);
}

// The server applied the approval and its answer was lost; the pull then serves the objects A holds as candidates, and
// the next step finds them applied.
#[tokio::test]
async fn an_approval_whose_answer_was_lost_finishes_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.lose_next_answer();

    let lost = a.service.confirm_session(request).await.unwrap();
    a.pull().await;
    let applied = a.service.approval_session(request).await.unwrap();
    n.pull().await;
    let merged = n.service.confirm_session(request).await.unwrap();

    assert_eq!(lost.phase, SessionPhase::Confirmed);
    assert_eq!(applied.phase, SessionPhase::Approved);
    assert_eq!(merged.phase, SessionPhase::Approved);
}

#[tokio::test]
async fn an_approval_a_rotation_passed_is_built_again_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.wire.refuse_next_push(RejectedCode::BadStatement);

    let confirmed = a.service.confirm_session(request).await.unwrap();
    let waiting = a.service.approval_session(request).await.unwrap();
    crate::rotation::rotate_keeping_only_self(&a, &r).await;
    a.server_approves().await;
    a.pull().await;
    a.service.resume_approval(request).await.unwrap();
    n.pull().await;
    let merged = n.service.confirm_session(request).await.unwrap();

    assert_eq!(confirmed.phase, SessionPhase::Confirmed);
    assert_eq!(waiting.phase, SessionPhase::Confirmed);
    assert_eq!(merged.phase, SessionPhase::Approved);
}

#[tokio::test]
async fn n_refusing_an_approval_ends_its_session_on_the_real_state_file() {
    let server = FakeServer::new();
    let account = new_account();
    let (n, request, dsk) = approval_under_an_uncompared_dsk(&server, account, true).await;
    server.approve(&n.row, dsk);

    let error = n.service.resume_approval(request).await.unwrap_err();

    assert_eq!(error.code(), "keys.not_compared");
    assert!(!server.is_approved(&n.row));
    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Refused {
            code: "keys.not_compared"
        }
    );
}

// A's confirm landed and the commit of the approval it sealed did not: the person confirms again and the session
// finishes, where it used to end on `keys.session`.
#[tokio::test]
async fn a_confirm_whose_step_failed_finishes_when_taken_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::on_disk(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::on_disk(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.fail_commit_after(1);

    let failed = a.service.confirm_session(request).await.unwrap_err();
    let again = a.service.confirm_session(request).await.unwrap();
    n.pull().await;
    let merged = n.service.confirm_session(request).await.unwrap();

    assert_eq!(failed.code(), "sync.state.io");
    assert_eq!(again.phase, SessionPhase::Approved);
    assert_eq!(merged.phase, SessionPhase::Approved);
}

// N's person says the words differ after A's approval applied: the request is closed, so the cancel is refused
// `request_closed`, and N revokes the key device the server bound to its row, as a refused approval does (0102).
#[tokio::test]
async fn words_that_differ_after_the_approval_applied_take_the_approval_back() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    server.approve(&n.row, pending.dsk.public().unwrap().0);
    n.wire.refuse_next_push(RejectedCode::RequestClosed);

    n.service.words_differ(request).await.unwrap();

    assert!(!server.is_approved(&n.row));
    assert!(n.service.device_keys().await.unwrap().pending.is_none());
    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Withdrawn {
            reason: SessionEnd::Mismatch
        }
    );
    assert!(matches!(n.key_state().await, KeyState::NeedsApproval { .. }));
}

#[tokio::test]
async fn a_cancel_after_the_approval_applied_takes_the_approval_back() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    server.approve(&n.row, pending.dsk.public().unwrap().0);
    n.wire.refuse_next_push(RejectedCode::RequestClosed);

    n.service.cancel_session(request).await.unwrap();

    assert!(!server.is_approved(&n.row));
    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Withdrawn {
            reason: SessionEnd::User
        }
    );
}

// The request closed some other way, as by A's cancel: no approval bound anything, so nothing is taken back.
#[tokio::test]
async fn a_cancel_refused_for_a_request_that_ended_without_an_approval_takes_nothing_back() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    n.wire.refuse_next_push(RejectedCode::RequestClosed);

    n.service.words_differ(request).await.unwrap();

    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Cancelled {
            reason: SessionEnd::Mismatch
        }
    );
    assert!(n.service.device_keys().await.unwrap().pending.is_some());
}

// Rows that do not load leave the approval a pull brought to say it applied; the key device is revoked either way,
// and the server clears only a row that holds it.
#[tokio::test]
async fn a_closed_request_whose_rows_did_not_load_still_revokes_the_key_device() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    server.approve(&n.row, pending.dsk.public().unwrap().0);
    n.wire.refuse_next_push(RejectedCode::RequestClosed);
    n.wire
        .fail_next_rows(tablepro_sync::api::transport::TransportError::Network {
            detail: "offline".to_owned(),
        });

    n.service.words_differ(request).await.unwrap();

    assert!(!server.is_approved(&n.row));
    assert!(n.service.device_keys().await.unwrap().pending.is_none());
    assert_eq!(
        n.service.approval_session(request).await.unwrap().phase,
        SessionPhase::Withdrawn {
            reason: SessionEnd::Mismatch
        }
    );
}

// A refused approval reads as refused with its reason, not as one the person cancelled (0102).
#[tokio::test]
async fn a_refused_approval_reads_as_refused_with_its_reason() {
    let server = FakeServer::new();
    let account = new_account();
    let (n, request, dsk) = approval_under_an_uncompared_dsk(&server, account, false).await;
    server.approve(&n.row, dsk);
    n.service.resume_approval(request).await.unwrap_err();

    let session = n.service.approval_session(request).await.unwrap();

    assert_eq!(
        session.phase,
        SessionPhase::Refused {
            code: "keys.not_compared"
        }
    );
}

// A take-back whose revoke the network keeps failing still reads as taken back; the revoke goes on the next pass.
#[tokio::test]
async fn a_late_cancel_whose_revoke_keeps_failing_still_reads_withdrawn() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    let request = compared_session(&n, &a).await;
    let pending = n.service.device_keys().await.unwrap().pending.unwrap();
    server.approve(&n.row, pending.dsk.public().unwrap().0);
    let offline = || tablepro_sync::api::transport::TransportError::Network {
        detail: "offline".to_owned(),
    };
    n.wire.refuse_next_push(RejectedCode::RequestClosed);
    n.wire.fail_next_revoke(offline());
    n.service.words_differ(request).await.unwrap();
    n.wire.fail_next_revoke(offline());

    let read = n.service.approval_session(request).await.unwrap();

    assert_eq!(
        read.phase,
        SessionPhase::Withdrawn {
            reason: SessionEnd::Mismatch
        }
    );
    assert!(server.is_approved(&n.row));
    n.service.resume_approval(request).await.unwrap();
    assert!(!server.is_approved(&n.row));
}

// More people than a trust wrap holds, all replaced their key once. Those on no team go, but only once this device has
// read the roster of every team it is in; the team it left and still holds the key of has none. A teammate, an alert
// and a comparison stay.
#[tokio::test]
async fn an_approver_who_met_too_many_people_leaves_out_those_who_left_every_team() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let (teammate, alerted, compared) = (new_account(), new_account(), new_account());
    let left = owned_team(&a).await;
    let mut txn = a.txn().await;
    txn.delete(&RowKey::Scope(ScopeName::Team(left))).await.unwrap();
    txn.commit().await.unwrap();
    let team = owned_team(&a).await;
    a.join_team(team, &[(account, Role::Owner), (teammate, Role::Member)])
        .await;
    let person = |account: AccountId, how: PinHow, alert: bool| {
        Row::KeyPin(KeyPinRow {
            account,
            ik: Ed25519Public([7; 32]),
            av: Version::FIRST,
            how,
            alert,
            replaced: Vec::new(),
        })
    };
    let mut rows = vec![
        person(teammate, PinHow::Replaced, false),
        person(alerted, PinHow::FirstUse, true),
        person(compared, PinHow::Compared, false),
    ];
    for _ in 0..7_000 {
        rows.push(person(new_account(), PinHow::Replaced, false));
    }
    rows.push(Row::ComparedName(ComparedNameRow {
        account: compared,
        shown: ShownAs {
            name: Some("Ana".to_owned()),
            email: None,
        },
    }));
    put_rows(&a, rows).await;
    let unread = ScopeName::Team(TeamId(random_uuid().unwrap()));
    put_rows(&a, vec![Row::Scope(ScopeRow::new(unread))]).await;

    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    let refused = a.service.confirm_session(request).await;
    let mut txn = a.txn().await;
    txn.delete(&RowKey::Scope(unread)).await.unwrap();
    txn.commit().await.unwrap();
    a.service.confirm_session(request).await.unwrap();
    n.pull().await;
    let session = n.service.confirm_session(request).await.unwrap();

    assert_eq!(
        refused.unwrap_err(),
        SyncError::Rejected {
            code: RejectedCode::TooLarge
        }
    );
    assert_eq!(session.phase, SessionPhase::Approved);
    assert!(n.pin(teammate).await.is_some());
    assert!(n.pin(alerted).await.unwrap().alert);
    assert_eq!(n.pin(compared).await.unwrap().how, PinHow::Compared);
    // Names stay on the computer that compared: a new one asks once.
    assert_eq!(n.service.fingerprint(compared).await.unwrap().compared_as, None);
}

// A server fills the wrap with people it made up, on the roster and first in line to stay. The owner who signed the
// team's key keeps their place, so the new device takes the key on the owner's word and nobody else's.
#[tokio::test]
async fn a_flood_of_made_up_people_never_pushes_out_whoever_signed_a_held_key() {
    let server = FakeServer::new();
    let account = new_account();
    let owner = Device::new(&server, new_account(), "dev_owner").await;
    owner.genesis().await;
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner.account, Role::Owner), (account, Role::Editor)]);
    team_pass(&owner, team).await;
    owner.service.create_team_keys(team).await.unwrap();
    team_pass(&a, team).await;
    team_pass(&owner, team).await;
    owner
        .service
        .confirm_member(team, account, ShownAs::default())
        .await
        .unwrap();
    team_pass(&a, team).await;
    let signer = a.pin(owner.account).await.unwrap();
    let made_up: Vec<AccountId> = (1..=7_000).map(|id| AccountId(uuid::Uuid::from_u128(id))).collect();
    let rows = made_up.iter().map(|account| {
        Row::KeyPin(KeyPinRow {
            account: *account,
            ik: Ed25519Public([7; 32]),
            av: Version::FIRST,
            how: PinHow::FirstUse,
            alert: false,
            replaced: Vec::new(),
        })
    });
    put_rows(&a, rows.collect()).await;
    let mut roster = vec![(owner.account, Role::Owner), (account, Role::Editor)];
    roster.extend(made_up.iter().map(|account| (*account, Role::Member)));
    a.join_team(team, &roster).await;

    let n = Device::new(&server, account, "dev_n").await;
    n.pull().await;
    let request = n.service.request_approval().await.unwrap();
    a.pull().await;
    a.service.choose_request(request).await.unwrap();
    n.pull().await;
    n.words(request).await;
    a.pull().await;
    a.words(request).await;
    a.service.confirm_session(request).await.unwrap();
    n.pull().await;
    let session = n.service.confirm_session(request).await.unwrap();

    assert_eq!(session.phase, SessionPhase::Approved);
    assert_eq!((signer.how, signer.alert), (PinHow::FirstUse, false));
    assert_eq!(n.pin(owner.account).await.unwrap().ik, signer.ik);
    let pinned = n.rows(Table::KeyPins).await.len();
    assert!(pinned < 7_000, "{pinned} pins");
}
