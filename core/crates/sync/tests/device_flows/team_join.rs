// A device that meets a team's key history it never followed (0056, Teams, Joining and A stopped device; 0108): a new
// device or one recovered with R joins at the version its account holds now, and a catch-up stop takes a
// re-confirmation the same pull brought.

use secrecy::{ExposeSecret, SecretString};
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, random_uuid};
use tablepro_keys::envelope::{EnvelopeId, ParentKind, SecretKind};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::KeyRef;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::key_flows::{DeviceFlows, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::KeyVersionState;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::key_flows::HookCall;

use crate::harness::{Device, approve, new_account, owned_team, stored_in_team, team_pass, v};
use crate::rotation::rotate_keeping_only_self;

fn version_id(team: TeamId, number: u32) -> String {
    KeyRecordId::Version(KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(number),
    })
    .to_wire()
}

fn envelope() -> EnvelopeId {
    EnvelopeId::new(ParentKind::LibraryConnection, "warehouse", SecretKind::Password).unwrap()
}

// An owner's team and its admin, where every version after the first was signed under an `av` its signer has left
// since: the admin rotates under its first `av`, then removes a lost device, whose flow rotates the team again
// under its second. Returns the admin's device, which holds version 3.
struct History {
    server: std::sync::Arc<FakeServer>,
    team: TeamId,
    owner: AccountId,
    admin: Device,
}

async fn rotated_history(server: std::sync::Arc<FakeServer>, owner: &Device) -> History {
    let admin_id = new_account();
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner.account, Role::Owner), (admin_id, Role::Admin)]);
    team_pass(owner, team).await;
    owner.service.create_team_keys(team).await.unwrap();
    let admin = Device::new(&server, admin_id, "dev_admin").await;
    let recovery = admin.genesis().await;
    team_pass(&admin, team).await;
    team_pass(owner, team).await;
    owner
        .service
        .confirm_member(team, admin_id, ShownAs::default())
        .await
        .unwrap();
    team_pass(&admin, team).await;
    admin.service.rotate_team(team, Vec::new()).await.unwrap();
    rotate_keeping_only_self(&admin, &recovery).await;
    assert_eq!(admin.av().await, 2);
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 3)));
    History {
        server,
        team,
        owner: owner.account,
        admin,
    }
}

// The admin seals a secret under version 3, and `device` opens it: it reads the key it joined at.
async fn opens_what_the_admin_sealed(history: &History, device: &Device) {
    let fields = history
        .admin
        .service
        .seal_team_envelope(
            history.team,
            envelope(),
            SecretString::from("s3cret"),
            serde_json::from_str("{}").unwrap(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(fields["kv"], 3);
    let opened = device
        .service
        .open_team_envelope(history.team, envelope(), fields, Some(v(3)))
        .await
        .unwrap();
    assert_eq!(opened.secret.expose_secret(), "s3cret");
}

fn stopped_any(device: &Device) -> bool {
    device
        .hooks
        .calls()
        .iter()
        .any(|call| matches!(call, HookCall::Stop(..)))
}

#[tokio::test]
async fn a_device_new_to_a_team_joins_at_the_version_its_account_holds_after_its_signers_moved_on() {
    let server = FakeServer::new();
    let a = Device::new(&server, new_account(), "dev_a").await;
    a.genesis().await;
    let d = Device::new(&server, a.account, "dev_d").await;
    approve(&d, &a).await;
    let history = rotated_history(server, &a).await;

    let applied = team_pass(&d, history.team).await;

    assert!(applied.refused.is_empty(), "{applied:?}");
    let keys = d.service.team_keys(history.team).await.unwrap();
    assert_eq!(
        (keys.version, keys.state, keys.holder),
        (Some(v(3)), KeyVersionState::Ok, true)
    );
    assert!(!stopped_any(&d));
    opens_what_the_admin_sealed(&history, &d).await;
}

#[tokio::test]
async fn a_device_recovered_with_r_joins_a_team_at_the_version_its_account_holds_and_rotates_it() {
    let server = FakeServer::new();
    let a = Device::new(&server, new_account(), "dev_a").await;
    let recovery = a.genesis().await;
    let history = rotated_history(server, &a).await;
    let e = Device::new(&history.server, history.owner, "dev_e").await;
    e.pull().await;
    e.join_team(history.team, &[(history.owner, Role::Owner)]).await;

    e.service.recover(recovery).await.unwrap();
    e.server_approves().await;
    e.service.resume_rotation(v(2)).await.unwrap();
    let applied = team_pass(&e, history.team).await;

    assert_eq!(e.av().await, 2);
    assert!(applied.refused.is_empty(), "{applied:?}");
    let keys = e.service.team_keys(history.team).await.unwrap();
    assert_eq!(
        (keys.version, keys.state, keys.holder),
        (Some(v(4)), KeyVersionState::Ok, true)
    );
    assert!(!stopped_any(&e));
    opens_what_the_admin_sealed(&history, &e).await;
}

// A device approved while its account held version 1 imports that version, then meets the admin's version 2, signed
// under an `av` the admin has left since: it stops there, and the admin's version 3, a holder's rotation of version 1
// under its newest `av` with a wrap to this account, confirms it again in the same pull.
#[tokio::test]
async fn a_catch_up_stop_takes_a_re_confirmation_the_same_pull_brought() {
    let server = FakeServer::new();
    let a = Device::new(&server, new_account(), "dev_a").await;
    a.genesis().await;
    let admin_id = new_account();
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(a.account, Role::Owner), (admin_id, Role::Admin)]);
    team_pass(&a, team).await;
    a.service.create_team_keys(team).await.unwrap();
    let admin = Device::new(&server, admin_id, "dev_admin").await;
    let recovery = admin.genesis().await;
    team_pass(&admin, team).await;
    team_pass(&a, team).await;
    a.service
        .confirm_member(team, admin_id, ShownAs::default())
        .await
        .unwrap();
    let d = Device::new(&server, a.account, "dev_d").await;
    approve(&d, &a).await;
    team_pass(&admin, team).await;
    admin.service.rotate_team(team, Vec::new()).await.unwrap();
    rotate_keeping_only_self(&admin, &recovery).await;
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 3)));

    team_pass(&d, team).await;

    let keys = d.service.team_keys(team).await.unwrap();
    assert_eq!(
        (keys.version, keys.state, keys.stopped_cause, keys.holder),
        (Some(v(3)), KeyVersionState::Ok, None, true)
    );
}

// E2E W12: the approval brings a team's version before this device pulled that team's key objects, so it does not know
// yet who holds the key. It reads as no one known, not as no holder left, and it starts no key over meanwhile, which
// would replace the key its account holds. The team's pull settles it.
#[tokio::test]
async fn a_device_that_has_not_read_who_holds_a_team_key_starts_none_over() {
    let server = FakeServer::new();
    let a = Device::new(&server, new_account(), "dev_a").await;
    a.genesis().await;
    let team = owned_team(&a).await;
    let n = Device::new(&server, a.account, "dev_n").await;
    approve(&n, &a).await;
    n.join_team(team, &[(a.account, Role::Owner)]).await;

    let unread = n.service.team_keys(team).await.unwrap();
    let restart = n.service.restart_team(team, Vec::new()).await;
    team_pass(&n, team).await;
    let read = n.service.team_keys(team).await.unwrap();

    assert_eq!(
        (unread.version, unread.holders_known),
        (Some(v(1)), false),
        "{unread:?}"
    );
    assert!(matches!(restart, Err(SyncError::TeamNotRead { .. })), "{restart:?}");
    assert!(!stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(read.holders_known && read.holder, "{read:?}");
}
