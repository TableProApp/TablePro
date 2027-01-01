// A person who loses a team seat and gets it back, or who starts on a new computer with the recovery key: once the
// team's key has moved on, what they and their teammates share goes up again (0056, Teams; 0100).

use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tablepro_keys::encoding::{AccountId, TeamId, random_uuid};
use tablepro_records::envelope::SecretKind;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{DeviceFlows, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecret, TeamSecrets};
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::Device;
use super::harness::new_account;
use super::newer_suite::{held, newer_version, relabel_newer};
use super::team_library_sealed::{World, approve_all, joined, sealed_world, unsealed_world, v};

pub(super) const BEFORE: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00D1;
pub(super) const AFTER: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00D2;

async fn world(sealed: bool) -> World {
    if sealed {
        sealed_world().await
    } else {
        unsealed_world().await
    }
}

pub(super) fn shop(id: u128, password: &str) -> TeamConnection {
    TeamConnection {
        id: Uuid::from_u128(id),
        settings: json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432,
            "database": "shop", "username": "app"}),
        secrets: TeamSecrets::Set(vec![TeamSecret {
            kind: SecretKind::Password,
            value: SecretString::from(password.to_owned()),
        }]),
    }
}

pub(super) async fn share(device: &Device, world: &World, id: u128, password: &str) {
    let published = device
        .sync
        .publish_team_connections(world.team, vec![shop(id, password)])
        .await
        .unwrap();
    assert_eq!(
        (published.unsent, &published.problem, published.secrets_left_out),
        (0, &None, None),
        "{published:?}"
    );
}

pub(super) async fn password(device: &Device, world: &World, id: u128) -> Option<String> {
    device.pass().await;
    approve_all(device).await;
    let connection = Uuid::from_u128(id).hyphenated().to_string();
    let secrets = device
        .sync
        .team_connection_secrets(world.team, connection)
        .await
        .unwrap();
    secrets.first().map(|secret| secret.value.expose_secret().to_owned())
}

// An editor the owner confirmed, on the computer they then lose, and their recovery key.
async fn mover(world: &World) -> (AccountId, SecretString) {
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let old = Device::with_team_library(&world.server, account, "dev_old", world.dir.path()).await;
    let key = old.genesis().await;
    old.pass().await;
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    old.pass().await;
    share(&old, world, BEFORE, "before").await;
    (account, key)
}

async fn recovered(world: &World, account: AccountId, key: SecretString) -> Device {
    recovered_on(world, account, key, "dev_new").await
}

pub(super) async fn recovered_on(world: &World, account: AccountId, key: SecretString, row: &str) -> Device {
    let new = Device::with_team_library(&world.server, account, row, world.dir.path()).await;
    new.pass().await;
    new.keys.recover(key).await.unwrap();
    new.approve().await;
    new
}

#[tokio::test]
async fn an_editor_who_joins_again_shares_once_the_owner_confirms_them() {
    for sealed in [false, true] {
        let world = world(sealed).await;
        share(&world.editor, &world, BEFORE, "before").await;
        world.server.set_role(world.team, world.editor.account, None);
        world.editor.pass().await;
        world.owner.pass().await;

        world
            .server
            .set_role(world.team, world.editor.account, Some(Role::Editor));
        world.editor.pass().await;
        let waiting = world.editor.keys.team_keys(world.team).await.unwrap();
        world.owner.pass().await;
        world
            .owner
            .keys
            .confirm_member(world.team, world.editor.account, ShownAs::default())
            .await
            .unwrap();
        world.editor.pass().await;
        share(&world.editor, &world, AFTER, "after").await;

        assert_eq!((waiting.version, waiting.holder), (Some(v(2)), false), "{waiting:?}");
        for (id, expected) in [(BEFORE, "before"), (AFTER, "after")] {
            assert_eq!(password(&world.owner, &world, id).await.as_deref(), Some(expected));
            assert_eq!(password(&world.editor, &world, id).await.as_deref(), Some(expected));
        }
    }
}

// The recovery changes the account's keys, so the server marks the team, and every teammate leaves the rotation to the
// person's new computer, which had read no team when it began.
#[tokio::test]
async fn a_recovery_on_a_new_computer_rotates_the_team_so_its_passwords_go_up() {
    for sealed in [false, true] {
        let world = world(sealed).await;
        let (account, key) = mover(&world).await;

        let new = recovered(&world, account, key).await;
        world.server.set_rotation_due(world.team, true);
        for _ in 0..3 {
            new.pass().await;
            world.owner.pass().await;
        }
        share(&world.owner, &world, AFTER, "after").await;

        let keys = new.keys.team_keys(world.team).await.unwrap();
        assert_eq!((keys.version, keys.rotation_due), (Some(v(2)), false), "{keys:?}");
        assert_eq!(password(&new, &world, BEFORE).await.as_deref(), Some("before"));
        assert_eq!(password(&new, &world, AFTER).await.as_deref(), Some("after"));
    }
}

// The recovery ran while the person had no seat, so its flow ended with no team to rotate, and nobody else synced.
#[tokio::test]
async fn a_person_who_recovers_while_out_of_the_team_rotates_it_once_they_are_back() {
    let world = world(false).await;
    let (account, key) = mover(&world).await;
    world.server.set_role(world.team, account, None);

    let new = recovered(&world, account, key).await;
    for _ in 0..2 {
        new.pass().await;
    }
    world.server.set_role(world.team, account, Some(Role::Editor));
    for _ in 0..3 {
        new.pass().await;
        world.owner.pass().await;
    }
    share(&new, &world, AFTER, "after").await;

    assert_eq!(password(&world.owner, &world, AFTER).await.as_deref(), Some("after"));
}

// The computer in between never synced, so nothing wrapped the team's key to the keys the last one has. That one asks,
// and the owner's app rotates the team at its next sync.
#[tokio::test]
async fn two_recoveries_in_a_row_leave_the_team_s_passwords_readable_on_the_last_computer() {
    for sealed in [false, true] {
        let world = world(sealed).await;
        let (account, key) = mover(&world).await;

        recovered_on(&world, account, key.clone(), "dev_between").await;
        world.server.set_rotation_due(world.team, true);
        let last = recovered_on(&world, account, key, "dev_last").await;
        last.pass().await;
        let asked = world.server.stop_reports(world.team);
        for _ in 0..3 {
            last.pass().await;
            world.owner.pass().await;
        }
        share(&world.owner, &world, AFTER, "after").await;

        let keys = last.keys.team_keys(world.team).await.unwrap();
        assert_eq!((keys.version, keys.rotation_due), (Some(v(2)), false), "{keys:?}");
        assert_eq!(
            asked
                .iter()
                .map(|report| (report.account, report.version))
                .collect::<Vec<_>>(),
            [(account, v(1))]
        );
        assert_eq!(password(&last, &world, BEFORE).await.as_deref(), Some("before"));
        assert_eq!(password(&last, &world, AFTER).await.as_deref(), Some("after"));
        assert!(world.server.stop_reports(world.team).is_empty());
    }
}

// The person who created the team made every wrap of its first version under the keys they left. Their last computer
// still takes the version another owner's app writes for it, and does not stop there.
#[tokio::test]
async fn a_team_s_creator_who_recovers_twice_gets_its_passwords_back_from_an_admin() {
    // The creator may have rotated the team before, so their keys signed more than its first version.
    for (sealed, rotated) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("sealed {sealed}, rotated {rotated}");
        let world = world(sealed).await;
        let (creator, admin) = (new_account(), new_account());
        let team = TeamId(random_uuid().unwrap());
        let roster = [(creator, Role::Owner), (admin, Role::Admin)];
        world.server.add_team(team, &roster);
        world.server.set_library(team, sealed.then_some(LibraryState::Sealed));
        let old = Device::with_team_library(&world.server, creator, "dev_old", world.dir.path()).await;
        let key = old.genesis().await;
        old.pass().await;
        old.keys.create_team_keys(team).await.unwrap();
        let admin = joined(&world.server, admin, "dev_admin", world.dir.path()).await;
        old.pass().await;
        old.keys
            .confirm_member(team, admin.account, ShownAs::default())
            .await
            .unwrap();
        admin.pass().await;
        if rotated {
            world.server.set_rotation_due(team, true);
            old.pass().await;
            admin.pass().await;
            let keys = admin.keys.team_keys(team).await.unwrap();
            assert_eq!(
                (keys.version, keys.rotation_due),
                (Some(v(2)), false),
                "{case}, {keys:?}"
            );
        }
        let world = World { team, ..world };
        share(&old, &world, BEFORE, "before").await;
        admin.pass().await;

        recovered_on(&world, creator, key.clone(), "dev_between").await;
        world.server.set_rotation_due(team, true);
        let last = recovered_on(&world, creator, key, "dev_last").await;
        for _ in 0..3 {
            last.pass().await;
            admin.pass().await;
        }
        share(&admin, &world, AFTER, "after").await;

        let keys = last.keys.team_keys(team).await.unwrap();
        let version = v(if rotated { 3 } else { 2 });
        assert_eq!(
            (keys.version, keys.rotation_due),
            (Some(version), false),
            "{case}, {keys:?}"
        );
        assert_eq!(password(&last, &world, BEFORE).await.as_deref(), Some("before"));
        assert_eq!(password(&last, &world, AFTER).await.as_deref(), Some("after"));
        assert!(world.server.stop_reports(team).is_empty());
    }
}

// Only owners and admins read the report, so an editor's app leaves the rotation where it was.
#[tokio::test]
async fn a_teammate_who_manages_no_keys_rotates_nothing_for_a_computer_that_asks() {
    let world = world(false).await;
    let (account, key) = mover(&world).await;

    recovered_on(&world, account, key.clone(), "dev_between").await;
    world.server.set_rotation_due(world.team, true);
    let last = recovered_on(&world, account, key, "dev_last").await;
    for _ in 0..3 {
        last.pass().await;
        world.editor.pass().await;
    }

    let keys = world.editor.keys.team_keys(world.team).await.unwrap();
    assert_eq!((keys.version, keys.rotation_due), (Some(v(1)), true), "{keys:?}");
    assert!(keys.stopped.is_empty());
}

// A computer that lost the team's key and also holds a newer one it cannot read asks for nothing: no rotation gives it a
// version it reads before it is updated. It asks once nothing newer is served.
#[tokio::test]
async fn a_computer_that_waits_for_an_update_asks_for_no_rotation() {
    for (version, suite) in [(2, "tp2"), (2_147_483_647, "tp65535")] {
        let world = world(false).await;
        let (account, key) = mover(&world).await;
        recovered_on(&world, account, key.clone(), "dev_between").await;
        let last = recovered_on(&world, account, key, "dev_last").await;
        let planted = newer_version(&world.server, account, world.team, version, suite);
        world.server.set_rotation_due(world.team, true);
        for _ in 0..3 {
            last.pass().await;
            world.owner.pass().await;
        }

        assert!(last.keys.team_keys(world.team).await.unwrap().needs_update);
        assert_eq!(world.server.stop_reports(world.team), Vec::new(), "{suite}");
        let keys = world.owner.keys.team_keys(world.team).await.unwrap();
        assert_eq!(keys.version, Some(v(1)), "{suite}");

        world.server.lose(world.scope(), "key.version", &planted);
        world.server.expire_cursors();
        let _ = (last.try_pass().await, world.owner.try_pass().await);
        for _ in 0..3 {
            last.pass().await;
            world.owner.pass().await;
        }
        let keys = last.keys.team_keys(world.team).await.unwrap();
        assert_eq!(
            (keys.version, keys.rotation_due),
            (Some(v(2)), false),
            "{suite}, {keys:?}"
        );
        assert!(world.server.stop_reports(world.team).is_empty());
    }
}

// The account moved to a newer suite on another computer, and the team's key went to its new keys. The computer left
// behind keeps the version it opens, so the team rotates no more for it, also once an owner leaves the person out.
#[tokio::test]
async fn an_outdated_computer_never_makes_the_team_rotate_again() {
    let world = world(false).await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let old = Device::with_team_library(&world.server, account, "dev_old", world.dir.path()).await;
    let key = old.genesis().await;
    old.pass().await;
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    old.pass().await;
    let before = world.server.horizon(ScopeOwner::Personal(account));
    let updated = recovered(&world, account, key).await;
    world.server.set_rotation_due(world.team, true);
    for _ in 0..2 {
        updated.pass().await;
        world.owner.pass().await;
    }
    let version = world.owner.keys.team_keys(world.team).await.unwrap().version;
    assert_eq!(version, Some(v(2)));
    relabel_newer(&world.server, ScopeOwner::Personal(account), |record| {
        record.revision > before
    });
    let certificate = format!("{}/2", account.to_wire());
    relabel_newer(&world.server, world.scope(), |record| record.record_id == certificate);

    for left_out in [false, true] {
        if left_out {
            world.owner.keys.rotate_team(world.team, vec![account]).await.unwrap();
        }
        let version = world.owner.keys.team_keys(world.team).await.unwrap().version;
        for _ in 0..3 {
            old.pass().await;
            world.owner.pass().await;
        }

        assert!(!held(&old, ScopeName::Personal).await.is_empty());
        assert!(old.keys.team_keys(world.team).await.unwrap().needs_update);
        assert_eq!(world.server.stop_reports(world.team), Vec::new(), "left out {left_out}");
        let keys = world.owner.keys.team_keys(world.team).await.unwrap();
        assert_eq!(
            (keys.version, keys.rotation_due),
            (version, false),
            "left out {left_out}"
        );
    }
}
