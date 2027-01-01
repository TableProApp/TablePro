// After a restore the engine pushes back what the device's own account signed before anything else goes up, judged by
// the bases its pulls and pushes kept (0051, After a restore; 0054, A pass).

use secrecy::SecretString;
use serde_json::json;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, TeamId, Version};
use tablepro_keys::envelope::{EnvelopeId, ParentKind, SecretKind};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_sync::api::control::{HeldRecordReason, PassReason, SyncControl};
use tablepro_sync::api::ids::{IdempotencyKey, KindName, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, KeyState, SessionPhase, ShownAs, TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{HeldReason, KeyVersionRow, KeyVersionState, Row, RowKey, StoppedCause};
use tablepro_sync::api::transport::{Change, ChangeOp, ChangeOutcome, Proof, PushBatch, Transport};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::harness::new_account;

fn v(value: u32) -> Version {
    Version::new(value).unwrap()
}

#[tokio::test]
async fn a_rotation_the_restore_lost_goes_back_on_the_next_pass_and_the_device_takes_the_new_epoch() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    let recovery = mac.genesis().await;
    mac.pass().await;
    let backup = server.backup();
    mac.replace(recovery).await;
    mac.pass().await;
    let certificate = KeyRecordId::Account { account, av: v(2) }.to_wire();
    let lost = server.stored(ScopeOwner::Personal(account), "key.account", &certificate);

    let epoch = server.restore(&backup);
    let gone = server.stored(ScopeOwner::Personal(account), "key.account", &certificate);
    mac.pass().await;

    assert!(lost.is_some());
    assert!(gone.is_none());
    let back = server.stored(ScopeOwner::Personal(account), "key.account", &certificate);
    assert!(back.is_some_and(|record| record.deleted.is_none()));
    let row = mac.scope(ScopeName::Personal).await;
    assert_eq!((row.epoch, row.refill), (Some(epoch), false));
    assert!(matches!(mac.key_state().await, KeyState::Approved { av, .. } if av == v(2)));
    let Some(Row::KeyVersion(personal)) = mac
        .state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::KeyVersion(ScopeName::Personal, KeyPurpose::Personal))
        .await
        .unwrap()
    else {
        panic!("no personal key row");
    };
    assert_eq!(personal.state, KeyVersionState::Ok);
}

// N asks, A picks the request, both confirm the same words: the approval as two people run it, each step after a pass.
async fn approve(n: &Device, a: &Device) -> KeyDeviceId {
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    let words = n.keys.approval_session(request).await.unwrap().phase;
    a.pass().await;
    assert_eq!(a.keys.approval_session(request).await.unwrap().phase, words);
    a.keys.confirm_session(request).await.unwrap();
    n.pass().await;
    let session = n.keys.confirm_session(request).await.unwrap();
    assert_eq!(session.phase, SessionPhase::Approved);
    n.approve().await;
    n.pass().await;
    n.keys.device_keys().await.unwrap().current.unwrap().key_device
}

// A rotation from `a` that keeps `kept` beside itself, as a removal of no device does.
async fn rotate_keeping(a: &Device, recovery: &SecretString, kept: KeyDeviceId) {
    let review = a.keys.begin_removal(recovery.clone(), Vec::new()).await.unwrap();
    a.keys
        .finish_removal(review.review, vec![kept], Vec::new())
        .await
        .unwrap();
    a.pass().await;
}

fn kept_certificate(server: &FakeServer, account: AccountId, key_device: KeyDeviceId) -> bool {
    let id = KeyRecordId::Device {
        account,
        key_device,
        av: v(2),
    };
    server
        .stored(ScopeOwner::Personal(account), "key.device", &id.to_wire())
        .is_some()
}

// The phone signs out between the restore and the Mac's push-back: the server would refuse a rotation that kept the
// phone's key device, which would end the account on the Mac, so it goes back without it.
#[tokio::test]
async fn a_rotation_goes_back_without_a_kept_device_that_signed_out_after_the_restore() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    let recovery = mac.genesis().await;
    mac.pass().await;
    let phone = Device::new(&server, account, "dev_phone").await;
    let phone_key_device = approve(&phone, &mac).await;
    let backup = server.backup();
    rotate_keeping(&mac, &recovery, phone_key_device).await;
    let kept = kept_certificate(&server, account, phone_key_device);

    server.restore(&backup);
    phone.keys.sign_out().await.unwrap();
    mac.pass().await;

    assert!(kept);
    let certificate = KeyRecordId::Account { account, av: v(2) }.to_wire();
    assert!(
        server
            .stored(ScopeOwner::Personal(account), "key.account", &certificate)
            .is_some()
    );
    assert!(!kept_certificate(&server, account, phone_key_device));
    assert!(matches!(mac.key_state().await, KeyState::Approved { av, .. } if av == v(2)));
}

// The phone signs out after the Mac's plan read the rows and before its push: the refused set goes again without the
// phone in the same pass, and the account does not end.
#[tokio::test]
async fn a_kept_device_released_after_the_plan_read_the_rows_goes_out_on_a_second_plan() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    let recovery = mac.genesis().await;
    mac.pass().await;
    let phone = Device::new(&server, account, "dev_phone").await;
    let phone_key_device = approve(&phone, &mac).await;
    let backup = server.backup();
    rotate_keeping(&mac, &recovery, phone_key_device).await;
    server.restore(&backup);

    let (reached, release) = mac.wire.hold_next_push();
    let ((), report) = tokio::join!(
        async {
            reached.notified().await;
            phone.keys.sign_out().await.unwrap();
            release.notify_one();
        },
        mac.sync.run_pass(PassReason::Person),
    );

    assert!(report.is_ok(), "{report:?}");
    let certificate = KeyRecordId::Account { account, av: v(2) }.to_wire();
    assert!(
        server
            .stored(ScopeOwner::Personal(account), "key.account", &certificate)
            .is_some()
    );
    assert!(!kept_certificate(&server, account, phone_key_device));
    assert!(matches!(mac.key_state().await, KeyState::Approved { av, .. } if av == v(2)));
}

async fn team_row(device: &Device, team: TeamId) -> KeyVersionRow {
    let row = device
        .state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team))
        .await
        .unwrap();
    row.and_then(|row| match row {
        Row::KeyVersion(row) => Some(row),
        _ => None,
    })
    .unwrap()
}

// The member waits for the owner's version as `restore_wait` and resumes on its own pass once the owner's device put it
// back, with no person involved (0062).
#[tokio::test]
async fn a_member_waits_for_the_owner_s_lost_version_and_resumes_once_the_owner_pushed_it_back() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Member)]);
    let owner = Device::new(&server, owner_id, "dev_owner").await;
    owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let member = Device::new(&server, member_id, "dev_member").await;
    member.genesis().await;
    member.pass().await;
    owner.pass().await;
    owner
        .keys
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    member.pass().await;
    let backup = server.backup();
    owner.keys.rotate_team(team, Vec::new()).await.unwrap();
    member.pass().await;
    let before = team_row(&member, team).await;

    server.restore(&backup);
    member.pass().await;
    let waiting = team_row(&member, team).await;
    owner.pass().await;
    member.pass().await;

    assert_eq!((before.version, before.state), (v(2), KeyVersionState::Ok));
    assert_eq!(
        (waiting.state, waiting.stopped_cause),
        (KeyVersionState::Stopped, Some(StoppedCause::RestoreWait))
    );
    let resumed = team_row(&member, team).await;
    assert_eq!(
        (resumed.version, resumed.state, resumed.stopped_cause),
        (v(2), KeyVersionState::Ok, None)
    );
    let version = KeyRecordId::Version(tablepro_keys::scope_key::KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(2),
    })
    .to_wire();
    assert!(server.stored(ScopeOwner::Team(team), "key.version", &version).is_some());
}

// A member the owner has not confirmed yet holds no team key: the team's envelopes wait for it, and the pass, with
// every other scope, goes on.
#[tokio::test]
async fn a_member_not_yet_confirmed_keeps_the_team_s_envelopes_waiting_and_syncs_on() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Member)]);
    let owner = Device::new(&server, owner_id, "dev_owner").await;
    owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let parent = tablepro_keys::encoding::uuid_to_wire(tablepro_keys::encoding::random_uuid().unwrap()).to_lowercase();
    let envelope = EnvelopeId::new(ParentKind::LibraryConnection, &parent, SecretKind::Password).unwrap();
    let sealed = owner
        .keys
        .seal_team_envelope(team, envelope.clone(), SecretString::from("s3cret"), json!({}), None)
        .await
        .unwrap();
    let pushed = server
        .client(owner_id, owner.row.clone())
        .push(PushBatch {
            scope: ScopeName::Team(team),
            epoch: Some(server.epoch()),
            idempotency_key: Some(IdempotencyKey(uuid::Uuid::new_v4().to_string())),
            changes: vec![Change {
                kind: KindName::parse("secret_envelope").unwrap(),
                record_id: envelope.to_wire(),
                base: None,
                op: ChangeOp::Write {
                    fields: sealed.clone(),
                    patch: sealed,
                },
                keep_replaced: false,
            }],
            proof: Proof::Dpop(owner.keys.dpop_key().await.unwrap()),
        })
        .await
        .unwrap();
    let member = Device::new(&server, member_id, "dev_member").await;
    member.genesis().await;

    let pass = member.sync.run_pass(PassReason::Person).await;

    assert!(
        matches!(pushed.outcomes[0], ChangeOutcome::Applied { .. }),
        "{pushed:?}"
    );
    assert!(pass.is_ok(), "{pass:?}");
    let held = member.sync.held_records().await.unwrap();
    assert!(held.iter().any(|held| held.key.record_id == envelope.to_wire()
        && held.reason == HeldRecordReason::Held(HeldReason::AwaitingDeviceApproval)));
}

pub(super) async fn push_envelope(owner: &Device, team: TeamId, secret: &str) -> EnvelopeId {
    let parent = tablepro_keys::encoding::uuid_to_wire(tablepro_keys::encoding::random_uuid().unwrap()).to_lowercase();
    let envelope = EnvelopeId::new(ParentKind::LibraryConnection, &parent, SecretKind::Password).unwrap();
    let sealed = owner
        .keys
        .seal_team_envelope(
            team,
            envelope.clone(),
            SecretString::from(secret.to_owned()),
            json!({}),
            None,
        )
        .await
        .unwrap();
    let pushed = owner
        .server
        .client(owner.keys.account(), owner.row.clone())
        .push(PushBatch {
            scope: ScopeName::Team(team),
            epoch: Some(owner.server.epoch()),
            idempotency_key: Some(IdempotencyKey(uuid::Uuid::new_v4().to_string())),
            changes: vec![Change {
                kind: KindName::parse("secret_envelope").unwrap(),
                record_id: envelope.to_wire(),
                base: None,
                op: ChangeOp::Write {
                    fields: sealed.clone(),
                    patch: sealed,
                },
                keep_replaced: false,
            }],
            proof: Proof::Dpop(owner.keys.dpop_key().await.unwrap()),
        })
        .await
        .unwrap();
    assert!(
        matches!(pushed.outcomes[0], ChangeOutcome::Applied { .. }),
        "{pushed:?}"
    );
    envelope
}

pub(super) async fn waits(device: &Device, envelope: &EnvelopeId) -> bool {
    device.sync.held_records().await.unwrap().iter().any(|held| {
        held.key.record_id == envelope.to_wire()
            && held.reason == HeldRecordReason::Held(HeldReason::AwaitingDeviceApproval)
    })
}

// A member the owner's rotation left out holds the version in force but not its key, so the team's envelope under it
// waits. It is read again once in a snapshot, then only after the keys change: the next confirmation opens it, and the
// passes between refill nothing.
#[tokio::test]
async fn an_envelope_under_a_key_the_member_was_not_given_waits_without_refilling_its_team_every_pass() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Member)]);
    let owner = Device::new(&server, owner_id, "dev_owner").await;
    owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let member = Device::new(&server, member_id, "dev_member").await;
    member.genesis().await;
    member.pass().await;
    owner.pass().await;
    owner
        .keys
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    member.pass().await;
    owner.keys.rotate_team(team, vec![member_id]).await.unwrap();
    let envelope = push_envelope(&owner, team, "s3cret").await;

    member.pass().await;
    assert!(waits(&member, &envelope).await);
    member.pass().await;
    let quiet = [member.pass().await.pulled, member.pass().await.pulled];

    assert_eq!(quiet, [0, 0]);
    assert!(waits(&member, &envelope).await);
    owner.pass().await;
    owner
        .keys
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    member.pass().await;
    member.pass().await;
    assert!(!waits(&member, &envelope).await);
}
