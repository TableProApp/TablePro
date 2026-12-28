// A person who loses a team seat and gets it back, or who starts on a new computer with the recovery key: once the
// team's key has moved on, what they and their teammates share goes up again (0056, Teams; 0100).

use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tablepro_keys::encoding::AccountId;
use tablepro_records::envelope::SecretKind;
use tablepro_sync::api::key_flows::{DeviceFlows, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecret, TeamSecrets};
use uuid::Uuid;

use super::device::Device;
use super::harness::new_account;
use super::team_library_sealed::{World, approve_all, sealed_world, unsealed_world, v};

const BEFORE: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00D1;
const AFTER: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00D2;

async fn world(sealed: bool) -> World {
    if sealed {
        sealed_world().await
    } else {
        unsealed_world().await
    }
}

async fn share(device: &Device, world: &World, id: u128, password: &str) {
    let connection = TeamConnection {
        id: Uuid::from_u128(id),
        settings: json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432,
            "database": "shop", "username": "app"}),
        secrets: TeamSecrets::Set(vec![TeamSecret {
            kind: SecretKind::Password,
            value: SecretString::from(password.to_owned()),
        }]),
    };
    let published = device
        .sync
        .publish_team_connections(world.team, vec![connection])
        .await
        .unwrap();
    assert_eq!(
        (published.unsent, &published.problem, published.secrets_left_out),
        (0, &None, None),
        "{published:?}"
    );
}

async fn password(device: &Device, world: &World, id: u128) -> Option<String> {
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
    world.owner.keys.confirm_member(world.team, account).await.unwrap();
    old.pass().await;
    share(&old, world, BEFORE, "before").await;
    (account, key)
}

async fn recovered(world: &World, account: AccountId, key: SecretString) -> Device {
    let new = Device::with_team_library(&world.server, account, "dev_new", world.dir.path()).await;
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
            .confirm_member(world.team, world.editor.account)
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
