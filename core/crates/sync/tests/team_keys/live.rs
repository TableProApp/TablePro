// The keys live editing asks for (0164, Encryption): each version of a vault's key this account can read, and an answer
// for each one it can't.

use tablepro_keys::encoding::{LiveLogId, LiveSessionId, TeamId};
use tablepro_keys::live::{BatchHead, LiveChain, LiveLog, Opened, Sender, VaultKey};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::key_flows::{ShownAs, TeamFlows, VaultKeyAt};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::transport::RejectedCode;
use tablepro_sync_testing::service::FakeServer;
use uuid::Uuid;

use super::flows::{new_team, team_pass, team_pass_read, v};
use super::harness::{Device, new_account, origin};

async fn said(device: &Device, team: TeamId, version: u32) -> &'static str {
    match device.service.vault_key_at(team, v(version)).await.unwrap() {
        VaultKeyAt::Held(key) => {
            assert_eq!(key.version(), v(version));
            key.version_key().unwrap();
            "held"
        }
        VaultKeyAt::NotYet => "not yet",
        VaultKeyAt::NeedsUpdate => "needs update",
    }
}

#[tokio::test]
async fn each_version_an_account_was_given_opens_and_the_rest_wait() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = new_team();
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Editor)]);
    let owner = Device::new(&server, owner_id, "owner-row").await;
    owner.genesis().await;
    team_pass(&owner, team).await;
    let member = Device::new(&server, member_id, "member-row").await;
    member.genesis().await;
    team_pass(&member, team).await;
    assert_eq!(said(&owner, team, 1).await, "not yet");

    owner.service.create_team_keys(team).await.unwrap();
    team_pass(&owner, team).await;
    member.service.publish_member_certificate(team).await.unwrap();
    team_pass(&member, team).await;
    team_pass(&owner, team).await;
    assert_eq!(said(&owner, team, 1).await, "held");
    assert_eq!(said(&member, team, 1).await, "not yet");

    owner
        .service
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    team_pass(&member, team).await;
    owner.service.rotate_team(team, Vec::new()).await.unwrap();
    assert_eq!(said(&member, team, 1).await, "held");
    assert_eq!(said(&member, team, 2).await, "not yet");

    team_pass(&member, team).await;
    for version in [1, 2] {
        assert_eq!(said(&member, team, version).await, "held", "{version}");
    }
    assert_eq!(said(&member, team, 3).await, "not yet");
}

#[tokio::test]
async fn a_batch_sealed_by_one_person_opens_with_the_key_the_other_asks_for() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = new_team();
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Editor)]);
    let owner = Device::new(&server, owner_id, "owner-row").await;
    owner.genesis().await;
    team_pass(&owner, team).await;
    let member = Device::new(&server, member_id, "member-row").await;
    member.genesis().await;
    team_pass(&member, team).await;
    owner.service.create_team_keys(team).await.unwrap();
    team_pass(&owner, team).await;
    member.service.publish_member_certificate(team).await.unwrap();
    team_pass(&member, team).await;
    team_pass(&owner, team).await;
    owner
        .service
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    team_pass(&member, team).await;

    let log = LiveLog::new(
        &origin(),
        team,
        "library_query",
        "a query",
        LiveLogId(Uuid::from_u128(1)),
        1,
    )
    .unwrap();
    let head = BatchHead {
        from: Sender {
            account: owner_id,
            session: LiveSessionId(Uuid::from_u128(2)),
        },
        count: 1,
        after: 0,
        mark: false,
        adopts: None,
    };
    let sealing = owner.service.vault_sealing_key(team).await.unwrap();
    assert_eq!(sealing.version(), v(1));
    let VaultKeyAt::Held(opening) = member.service.vault_key_at(team, v(1)).await.unwrap() else {
        panic!("the member has it");
    };
    let writer = LiveChain::start(log.clone(), "SELECT 1", v(1)).unwrap();
    let sealed = writer
        .seal_batch(sealing.version_key().unwrap(), &head, b"an edit")
        .unwrap();

    let mut reader = LiveChain::start(log, "SELECT 1", v(1)).unwrap();
    let opened = reader
        .open_batch(|_| VaultKey::Held(opening.version_key().unwrap()), 1, &head, &sealed)
        .unwrap();

    assert!(matches!(opened, Opened::Batch(plaintext) if *plaintext == *b"an edit"));
}

#[tokio::test]
async fn what_only_reads_or_is_due_a_rotation_opens_and_does_not_seal() {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = new_team();
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Editor)]);
    let owner = Device::new(&server, owner_id, "owner-row").await;
    owner.genesis().await;
    team_pass(&owner, team).await;
    let member = Device::new(&server, member_id, "member-row").await;
    member.genesis().await;
    team_pass(&member, team).await;
    owner.service.create_team_keys(team).await.unwrap();
    team_pass(&owner, team).await;
    member.service.publish_member_certificate(team).await.unwrap();
    team_pass(&member, team).await;
    assert!(member.service.vault_sealing_key(team).await.is_err());
    team_pass(&owner, team).await;
    owner
        .service
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    team_pass(&member, team).await;
    assert_eq!(member.service.vault_sealing_key(team).await.unwrap().version(), v(1));

    server.set_role(team, member_id, Some(Role::Member));
    team_pass(&member, team).await;
    let refused = member.service.vault_sealing_key(team).await.unwrap_err();
    assert_eq!(
        refused,
        SyncError::Rejected {
            code: RejectedCode::Role
        }
    );
    assert_eq!(said(&member, team, 1).await, "held");

    server.set_role(team, member_id, None);
    // Its pass would run the rotation at once.
    owner.transport.refuse_next_push(RejectedCode::TeamFull);
    let _ = team_pass_read(&owner, team).await;
    let refused = owner.service.vault_sealing_key(team).await.unwrap_err();
    assert_eq!(
        refused,
        SyncError::Rejected {
            code: RejectedCode::RotationDue
        }
    );
    assert_eq!(said(&owner, team, 1).await, "held");

    owner.service.rotate_team(team, Vec::new()).await.unwrap();
    team_pass(&owner, team).await;
    assert_eq!(owner.service.vault_sealing_key(team).await.unwrap().version(), v(2));
}
