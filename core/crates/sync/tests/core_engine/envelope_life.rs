// How long a team keeps a connection's password (0152, Writing): as long as it has the connection, whatever a cut push,
// a lost answer, a kill or a teammate does between the two deletions.

use std::time::Duration;

use serde_json::json;
use tablepro_records::Kind;
use tablepro_storage::{TeamLibraryEnvelope, TeamLibraryKind};
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::LibraryState;
use tablepro_sync::api::team_library::{TeamItemRef, TeamLibraryControl, TeamPublish, TeamSecrets};
use tablepro_sync::api::transport::RejectedCode;

use super::device::Device;
use super::team_encryption::{answer_all, connection_world, plant_connection, pushes, settle, state, turn_on};
use super::team_library_sealed::{
    CONNECTION, LIBRARY_CONNECTION, SECOND, World, approve_all, connection, id, password, problem, publish,
    publish_connection, query, unsent,
};

fn envelope() -> String {
    format!("{LIBRARY_CONNECTION}/{}/password", id(CONNECTION))
}

fn password_lives(world: &World) -> bool {
    world.row("secret_envelope", &envelope()).deleted.is_none()
}

fn revision(world: &World) -> u64 {
    world.row(LIBRARY_CONNECTION, &id(CONNECTION)).revision
}

async fn reads_password(device: &Device, world: &World) -> bool {
    let secrets = device.sync.team_connection_secrets(world.team, id(CONNECTION)).await;
    secrets.unwrap().len() == 1
}

async fn remove(device: &Device, world: &World) -> TeamPublish {
    let shop = TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    };
    device.sync.remove_team_items(world.team, vec![shop]).await.unwrap()
}

// The team takes the connection's deletion, and the push of its password's is cut.
async fn half_removed(world: &World) {
    let before = revision(world);
    let (reached, release) = world.owner.wire.hold_next_push();
    tokio::join!(remove(&world.owner, world), async {
        reached.notified().await;
        release.notify_one();
        while revision(world) == before {
            tokio::task::yield_now().await;
        }
        world.owner.wire.cut_next_push();
    });
    assert!(password_lives(world));
}

// The connection beside another item, so the team is never empty.
async fn shop_world(encrypted: bool) -> World {
    let world = connection_world().await;
    publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
    settle(&world).await;
    if encrypted {
        turn_on(&world).await;
        settle(&world).await;
        assert_eq!(state(&world), Some(LibraryState::Sealed));
    }
    world
}

async fn everyone_catches_up(world: &World) {
    for _ in 0..3 {
        for device in [&world.owner, &world.editor, &world.viewer] {
            device.pass().await;
            approve_all(device).await;
        }
    }
}

// A connection the team removed asks once before it is sent over the deletion.
async fn keep_mine(device: &Device) {
    let mut conflicts = device.sync.conflicts().await.unwrap();
    assert_eq!(conflicts.len(), 1);
    let conflict = conflicts.remove(0);
    let mine = ConflictChoice::KeepMine;
    device
        .sync
        .resolve_conflict(conflict.key, conflict.digest, mine)
        .await
        .unwrap();
    device.pass().await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Back {
    AddedAgain,
    Kept,
}

impl Back {
    async fn prepare(self, world: &World) {
        if self == Self::Kept {
            world.editor.wire.cut_next_push();
            let edit = connection("Shop 2", 5432, TeamSecrets::Keep);
            assert_eq!(publish_connection(&world.editor, world.team, edit).await.unsent, 1);
        }
    }

    async fn bring(self, world: &World) {
        world.editor.pass().await;
        match self {
            Self::AddedAgain => {
                let again = connection("Shop 3", 5432, password());
                publish_connection(&world.editor, world.team, again).await;
            }
            Self::Kept => {}
        }
        keep_mine(&world.editor).await;
    }
}

async fn assert_everyone_reads_it(world: &World, case: &str) {
    assert!(password_lives(world), "{case}");
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert!(reads_password(device, world).await, "{case}, {:?}", device.row);
    }
}

#[tokio::test]
async fn a_connection_a_teammate_brings_back_keeps_its_password() {
    for encrypted in [false, true] {
        for answered in [false, true] {
            for back in [Back::AddedAgain, Back::Kept] {
                let case = format!("encrypted {encrypted}, answered {answered}, {back:?}");
                let mut world = shop_world(encrypted).await;
                back.prepare(&world).await;
                let before = revision(&world);
                let (reached, release) = world.owner.wire.hold_next_push();
                tokio::join!(remove(&world.owner, &world), async {
                    reached.notified().await;
                    release.notify_one();
                    while revision(&world) == before {
                        tokio::task::yield_now().await;
                    }
                    if answered {
                        world.owner.wire.lose_next_answer();
                    } else {
                        world.owner.wire.cut_next_push();
                    }
                });
                assert_eq!(password_lives(&world), !answered, "{case}");
                world.owner = world.owner.restarted().await;

                back.bring(&world).await;
                everyone_catches_up(&world).await;

                assert_everyone_reads_it(&world, &case).await;
            }
        }
    }
}

// The deletion of the password leaves the remover's computer while a teammate keeps the connection.
#[tokio::test]
async fn a_password_deletion_on_its_way_takes_nothing_from_a_connection_that_came_back() {
    for encrypted in [false, true] {
        for back in [Back::AddedAgain, Back::Kept] {
            let world = shop_world(encrypted).await;
            back.prepare(&world).await;
            let before = revision(&world);
            let (reached, release) = world.owner.wire.hold_next_push();
            let removing = async {
                remove(&world.owner, &world).await;
            };
            let keeping = async {
                reached.notified().await;
                release.notify_one();
                while revision(&world) == before {
                    tokio::task::yield_now().await;
                }
                let (reached, release) = world.owner.wire.hold_next_push();
                reached.notified().await;
                assert!(password_lives(&world));
                back.bring(&world).await;
                release.notify_one();
            };
            let both = async { tokio::join!(removing, keeping) };
            tokio::time::timeout(Duration::from_secs(60), both).await.unwrap();
            everyone_catches_up(&world).await;

            assert_everyone_reads_it(&world, &format!("encrypted {encrypted}, {back:?}")).await;
        }
    }
}

// The teammate's Keep Mine has not left their computer when another one deletes what the removal left of the password.
#[tokio::test]
async fn a_connection_kept_but_not_sent_yet_keeps_the_last_copy_of_its_password() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        Back::Kept.prepare(&world).await;
        half_removed(&world).await;
        let removed = revision(&world);
        world.editor.pass().await;
        let conflict = world.editor.sync.conflicts().await.unwrap().remove(0);
        let mine = ConflictChoice::KeepMine;
        world
            .editor
            .sync
            .resolve_conflict(conflict.key, conflict.digest, mine)
            .await
            .unwrap();
        assert!(world.editor.sync.conflicts().await.unwrap().is_empty());
        world.owner.pass().await;
        assert_eq!((revision(&world), password_lives(&world)), (removed, false));

        everyone_catches_up(&world).await;

        assert_everyone_reads_it(&world, &format!("encrypted {encrypted}")).await;
    }
}

// What a kill between the team's answer and the store leaves, once a teammate gave the connection another password.
#[tokio::test]
async fn a_password_left_behind_goes_over_no_newer_one() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        let old = TeamLibraryEnvelope {
            id: envelope(),
            fields: world.row("secret_envelope", &envelope()).fields.unwrap(),
        };
        remove(&world.owner, &world).await;
        assert!(!password_lives(&world));
        let store = world.owner.store.as_ref().unwrap();
        store
            .put_envelopes_blocking(&ScopeName::Team(world.team).wire(), vec![old])
            .unwrap();

        Back::AddedAgain.bring(&world).await;
        let newer = world.row("secret_envelope", &envelope()).fields;
        everyone_catches_up(&world).await;

        assert_eq!(world.row("secret_envelope", &envelope()).fields, newer);
        assert_everyone_reads_it(&world, &format!("encrypted {encrypted}")).await;
    }
}

#[tokio::test]
async fn a_connection_the_team_does_not_take_back_sends_no_password() {
    let world = shop_world(true).await;
    Back::Kept.prepare(&world).await;
    half_removed(&world).await;
    world.editor.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
    let held = world.row("secret_envelope", &envelope()).fields;
    Back::Kept.bring(&world).await;
    let pushed = pushes(&world.editor, &world);
    world.editor.pass().await;
    world.editor.pass().await;
    assert_eq!(pushes(&world.editor, &world), pushed);
    assert_eq!(world.row("secret_envelope", &envelope()).fields, held);
}

// Before its deletion of the password went, the person adds the connection again and leaves the password as it is.
#[tokio::test]
async fn adding_a_removed_connection_again_keeps_the_password_the_team_still_has() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        half_removed(&world).await;
        assert!(password_lives(&world));

        world.owner.wire.cut_next_push();
        publish_connection(&world.owner, world.team, connection("Shop", 5432, TeamSecrets::Keep)).await;
        keep_mine(&world.owner).await;
        everyone_catches_up(&world).await;

        assert_everyone_reads_it(&world, &format!("encrypted {encrypted}")).await;
    }
}

// Any device that writes the library ends what the remover's never finished.
#[tokio::test]
async fn a_removed_connection_s_password_goes_though_the_remover_never_returns() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        half_removed(&world).await;
        let pushed = pushes(&world.viewer, &world);
        world.viewer.pass().await;
        assert_eq!(pushes(&world.viewer, &world), pushed, "a viewer deletes nothing");
        assert!(password_lives(&world));
        world.editor.pass().await;
        assert!(!password_lives(&world));
    }
}

// One under a key this device was not given is held by id, and goes under the tag the server serves.
#[tokio::test]
async fn a_password_this_device_cannot_open_goes_with_its_connection_too() {
    let world = shop_world(true).await;
    let mut fields = world.row("secret_envelope", &envelope()).fields.unwrap();
    fields["kv"] = json!(9);
    world
        .server
        .plant(world.scope(), Kind::SecretEnvelope, &envelope(), fields);
    everyone_catches_up(&world).await;

    let removed = remove(&world.owner, &world).await;

    assert_eq!(removed.problem, None);
    assert!(!password_lives(&world));
}

#[tokio::test]
async fn the_last_connection_of_a_team_that_is_not_encrypted_takes_its_password_along() {
    let world = connection_world().await;

    let removed = remove(&world.owner, &world).await;

    assert_eq!((removed.unsent, removed.problem), (0, None));
    assert!(!password_lives(&world));
    world.owner.pass().await;
    assert_eq!(problem(&world.owner, world.team).await, None);
    assert_eq!(unsent(&world.owner).await, 0);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lost {
    RemovalAnswer,
    PasswordPush,
    PasswordAnswer,
}

// The owner's Remove during a conversion, whose two deletions go up one after the other.
#[tokio::test]
async fn a_remove_during_the_conversion_takes_the_password_whatever_is_lost() {
    for lost in [Lost::RemovalAnswer, Lost::PasswordPush, Lost::PasswordAnswer] {
        let mut world = shop_world(false).await;
        let changed = json!({"name": "Shop", "type": "PostgreSQL", "host": "elsewhere", "port": 5432});
        plant_connection(&world, &id(CONNECTION), changed);
        turn_on(&world).await;
        world.owner.pass().await;
        answer_all(&world, false).await;
        assert!(password_lives(&world));
        let before = revision(&world);
        if lost == Lost::RemovalAnswer {
            world.owner.wire.lose_next_answer();
        }
        world.owner.try_pass().await.ok();
        assert_ne!(revision(&world), before, "{lost:?}");
        assert!(password_lives(&world), "{lost:?}");
        match lost {
            Lost::RemovalAnswer => {}
            Lost::PasswordPush => world.owner.wire.cut_next_push(),
            Lost::PasswordAnswer => world.owner.wire.lose_next_answer(),
        }
        world.owner.try_pass().await.ok();
        world.owner = world.owner.restarted().await;

        world.owner.pass().await;
        assert!(!password_lives(&world), "{lost:?}");
        world.owner.sync.resume_team_conversion(world.team).await.ok();
        settle(&world).await;
        assert_eq!(state(&world), Some(LibraryState::Sealed), "{lost:?}");
    }
}
