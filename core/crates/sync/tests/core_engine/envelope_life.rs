// How long a team keeps a connection's password (0152, Writing): as long as it has the connection, whatever a cut push,
// a lost answer, a kill or a teammate does between the two deletions.

use std::task::Poll;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::{TeamLibraryEnvelope, TeamLibraryKind};
use tablepro_sync::api::control::{ConflictChoice, PassReason, SyncControl};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{Row, RowRange, Table};
use tablepro_sync::api::team_library::{
    TeamConnection, TeamItemRef, TeamLibraryControl, TeamPublish, TeamSecret, TeamSecrets,
};
use tablepro_sync::api::transport::RejectedCode;
use tablepro_sync_testing::service::{FakeServer, Policies};

use super::device::Device;
use super::harness::new_account;
use super::team_encryption::{answer_all, connection_world, plant_connection, pushes, settle, state, turn_on};
use super::team_library_sealed::{
    CONNECTION, LIBRARY_CONNECTION, SECOND, World, approve_all, connection, id, password, problem, publish,
    publish_connection, query, unsent,
};

pub(super) fn envelope() -> String {
    format!("{LIBRARY_CONNECTION}/{}/password", id(CONNECTION))
}

pub(super) fn password_lives(world: &World) -> bool {
    world.row("secret_envelope", &envelope()).deleted.is_none()
}

pub(super) fn revision(world: &World) -> u64 {
    world.row(LIBRARY_CONNECTION, &id(CONNECTION)).revision
}

async fn reads_password(device: &Device, world: &World) -> bool {
    let secrets = device.sync.team_connection_secrets(world.team, id(CONNECTION)).await;
    secrets.unwrap().len() == 1
}

pub(super) async fn passwords(device: &Device, world: &World) -> Vec<String> {
    let secrets = device.sync.team_connection_secrets(world.team, id(CONNECTION)).await;
    let secrets = secrets.unwrap();
    secrets
        .iter()
        .map(|secret| secret.value.expose_secret().to_owned())
        .collect()
}

pub(super) async fn remove(device: &Device, world: &World) -> TeamPublish {
    let shop = TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    };
    device.sync.remove_team_items(world.team, vec![shop]).await.unwrap()
}

// The team takes the connection's deletion, and the push of its password's is cut.
pub(super) async fn half_removed(world: &World) {
    let before = revision(world);
    let (reached, release) = world.owner.wire.hold_next_password_deletion();
    tokio::join!(remove(&world.owner, world), async {
        reached.notified().await;
        world.owner.wire.cut_next_push();
        release.notify_one();
    });
    assert!(revision(world) > before && password_lives(world));
}

// The connection beside another item, so the team is never empty.
pub(super) async fn shop_world(encrypted: bool) -> World {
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

pub(super) async fn everyone_catches_up(world: &World) {
    for _ in 0..3 {
        for device in [&world.owner, &world.editor, &world.viewer] {
            device.pass().await;
            approve_all(device).await;
        }
    }
}

// A connection the team removed asks once before it is sent over the deletion.
pub(super) async fn keep_mine(device: &Device) {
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
                let (reached, release) = world.owner.wire.hold_next_password_deletion();
                tokio::join!(remove(&world.owner, &world), async {
                    reached.notified().await;
                    assert!(revision(&world) > before && password_lives(&world), "{case}");
                    if answered {
                        world.owner.wire.lose_next_answer();
                    } else {
                        world.owner.wire.cut_next_push();
                    }
                    release.notify_one();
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
            let (reached, release) = world.owner.wire.hold_next_password_deletion();
            let removing = async {
                remove(&world.owner, &world).await;
            };
            let keeping = async {
                reached.notified().await;
                assert!(revision(&world) > before && password_lives(&world));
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Killed {
    // The app knew the team took the connection's deletion.
    Answered,
    Unanswered,
}

const KILLED: [Killed; 2] = [Killed::Answered, Killed::Unanswered];

// The app dies with the connection's deletion taken and its password's not sent.
async fn killed_removing(world: &mut World, killed: Killed) {
    let before = revision(world);
    match killed {
        Killed::Answered => {
            let (reached, _) = world.owner.wire.hold_next_password_deletion();
            tokio::select! {
                _ = remove(&world.owner, world) => panic!("the removal ended"),
                () = reached.notified() => {}
            }
        }
        Killed::Unanswered => {
            world.owner.wire.lose_next_answer();
            remove(&world.owner, world).await;
        }
    }
    assert!(revision(world) > before && password_lives(world), "{killed:?}");
}

pub(super) fn untouched() -> TeamSecrets {
    TeamSecrets::Edit {
        set: Vec::new(),
        cleared: Vec::new(),
    }
}

pub(super) async fn answer(device: &Device, choice: ConflictChoice) {
    for conflict in device.sync.conflicts().await.unwrap() {
        let (key, digest) = (conflict.key, conflict.digest);
        device.sync.resolve_conflict(key, digest, choice).await.unwrap();
    }
}

async fn nobody_reads_it(world: &World) -> bool {
    let mut read = false;
    for device in [&world.owner, &world.editor, &world.viewer] {
        read |= reads_password(device, world).await;
    }
    !read
}

// A teammate's change of the connection meets the half sent removal: waiting on their computer before it, or published
// before their computer heard of it.
async fn a_change_meets_a_killed_removal(waiting: bool) {
    for encrypted in [false, true] {
        for killed in KILLED {
            for (port, secrets) in [(5432, TeamSecrets::Keep), (6000, untouched())] {
                for remover_first in [false, true] {
                    let case = format!("encrypted {encrypted}, {killed:?}, {port}, remover first {remover_first}");
                    let mut world = shop_world(encrypted).await;
                    let change = connection("Shop 2", port, secrets.clone());
                    if waiting {
                        world.editor.wire.cut_next_push();
                        publish_connection(&world.editor, world.team, change.clone()).await;
                    }
                    killed_removing(&mut world, killed).await;
                    world.owner = world.owner.restarted().await;
                    if waiting {
                        world.editor.pass().await;
                    } else {
                        publish_connection(&world.editor, world.team, change).await;
                    }
                    if remover_first {
                        world.owner.pass().await;
                        assert!(!password_lives(&world), "{case}");
                        world.editor.pass().await;
                    }
                    keep_mine(&world.editor).await;
                    everyone_catches_up(&world).await;
                    answer(&world.owner, ConflictChoice::KeepTheirs).await;
                    everyone_catches_up(&world).await;

                    assert_everyone_reads_it(&world, &case).await;
                }
            }
        }
    }
}

#[tokio::test]
async fn an_edit_waiting_through_a_killed_removal_keeps_the_password() {
    a_change_meets_a_killed_removal(true).await;
}

#[tokio::test]
async fn a_connection_published_over_a_killed_removal_keeps_the_password() {
    a_change_meets_a_killed_removal(false).await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Meant {
    NobodyChangesIt,
    TeammateGivesWay,
    RemoverInsists,
}

#[tokio::test]
async fn a_killed_removal_the_team_stands_by_takes_the_connection_and_its_password() {
    for encrypted in [false, true] {
        for killed in KILLED {
            for meant in [Meant::NobodyChangesIt, Meant::TeammateGivesWay, Meant::RemoverInsists] {
                let case = format!("encrypted {encrypted}, {killed:?}, {meant:?}");
                let mut world = shop_world(encrypted).await;
                killed_removing(&mut world, killed).await;
                world.owner = world.owner.restarted().await;
                if meant != Meant::NobodyChangesIt {
                    publish_connection(&world.editor, world.team, connection("Shop 2", 6000, untouched())).await;
                    assert!(password_lives(&world), "{case}");
                }
                match meant {
                    Meant::NobodyChangesIt => {}
                    Meant::TeammateGivesWay => answer(&world.editor, ConflictChoice::KeepTheirs).await,
                    Meant::RemoverInsists => {
                        keep_mine(&world.editor).await;
                        everyone_catches_up(&world).await;
                        answer(&world.owner, ConflictChoice::KeepMine).await;
                        remove(&world.owner, &world).await;
                    }
                }
                everyone_catches_up(&world).await;

                assert!(!password_lives(&world), "{case}");
                for device in [&world.owner, &world.editor, &world.viewer] {
                    let store = device.store.as_ref().unwrap();
                    let team = store
                        .team_blocking(&ScopeName::Team(world.team).wire())
                        .unwrap()
                        .unwrap();
                    assert!(team.envelopes.is_empty(), "{case}, {:?}", device.row);
                    assert!(
                        team.items.iter().all(|item| item.kind != TeamLibraryKind::Connection),
                        "{case}"
                    );
                }
            }
        }
    }
}

// The app asks for a password the team keeps none of that opens for the connection.
#[tokio::test]
async fn a_password_that_went_with_the_removal_is_asked_for_and_can_be_saved_again() {
    for encrypted in [false, true] {
        for killed in KILLED {
            let mut world = shop_world(encrypted).await;
            killed_removing(&mut world, killed).await;
            world.owner = world.owner.restarted().await;
            world.editor.pass().await;
            assert!(!password_lives(&world), "the teammate's computer ended the removal");
            publish_connection(&world.editor, world.team, connection("Shop 2", 5432, untouched())).await;
            keep_mine(&world.editor).await;
            everyone_catches_up(&world).await;
            answer(&world.owner, ConflictChoice::KeepTheirs).await;
            everyone_catches_up(&world).await;
            assert!(nobody_reads_it(&world).await);

            publish_connection(&world.editor, world.team, connection("Shop 2", 5432, password())).await;
            everyone_catches_up(&world).await;

            assert_everyone_reads_it(&world, &format!("encrypted {encrypted}, {killed:?}")).await;
        }
    }
}

// The first save has sealed the password for its own server, which only the open question knows.
#[tokio::test]
async fn a_connection_saved_again_before_the_answer_keeps_the_password() {
    for encrypted in [false, true] {
        for secrets in [untouched(), TeamSecrets::Set(Vec::new())] {
            for (first, second) in [(5432, 6000), (6000, 6000), (6000, 7000)] {
                for at_once in [false, true] {
                    let case = format!("encrypted {encrypted}, {secrets:?}, {first} then {second}, at once {at_once}");
                    let mut world = shop_world(encrypted).await;
                    killed_removing(&mut world, Killed::Answered).await;
                    world.owner = world.owner.restarted().await;
                    let save = |port| {
                        let change = connection("Shop 2", port, secrets.clone());
                        publish_connection(&world.editor, world.team, change)
                    };
                    if at_once {
                        tokio::join!(save(first), save(second));
                    } else {
                        save(first).await;
                        save(second).await;
                    }
                    keep_mine(&world.editor).await;
                    everyone_catches_up(&world).await;
                    answer(&world.owner, ConflictChoice::KeepTheirs).await;
                    everyone_catches_up(&world).await;

                    assert_everyone_reads_it(&world, &case).await;
                }
            }
        }
    }
}

pub(super) fn copies_here(device: &Device, world: &World) -> usize {
    let scope = ScopeName::Team(world.team).wire();
    let store = device.store.as_ref().unwrap();
    let held = store
        .team_blocking(&scope)
        .unwrap()
        .map_or(0, |team| team.envelopes.len());
    held + store.local_blocking(&scope).unwrap().kept_envelopes.len()
}

// The teammate's computer has not heard of the removal, so it holds the last copy of the password.
#[tokio::test]
async fn a_connection_saved_over_an_ended_removal_follows_the_answer() {
    let clears = |secrets: &TeamSecrets| matches!(secrets, TeamSecrets::Edit { cleared, .. } if !cleared.is_empty());
    for encrypted in [false, true] {
        for cut in [false, true] {
            for (port, secrets) in [
                (5432, TeamSecrets::Keep),
                (5432, untouched()),
                (6000, untouched()),
                (5432, clearing()),
            ] {
                for choice in [ConflictChoice::KeepMine, ConflictChoice::KeepTheirs] {
                    let case = format!("encrypted {encrypted}, cut {cut}, {port}, {secrets:?}, {choice:?}");
                    let mut world = shop_world(encrypted).await;
                    if cut {
                        killed_removing(&mut world, Killed::Answered).await;
                        world.owner = world.owner.restarted().await;
                        world.owner.pass().await;
                    } else {
                        remove(&world.owner, &world).await;
                    }
                    assert!(!password_lives(&world), "{case}");
                    let change = connection("Shop 2", port, secrets.clone());
                    publish_connection(&world.editor, world.team, change).await;
                    assert!(!password_lives(&world), "nothing goes up before the answer: {case}");
                    answer(&world.editor, choice).await;
                    everyone_catches_up(&world).await;

                    if choice == ConflictChoice::KeepMine && !clears(&secrets) {
                        assert_everyone_reads_it(&world, &case).await;
                    } else {
                        assert!(!password_lives(&world), "{case}");
                        for device in [&world.owner, &world.editor, &world.viewer] {
                            assert_eq!(copies_here(device, &world), 0, "{case}, {:?}", device.row);
                        }
                    }
                }
            }
        }
    }
}

// The remover's app never returns, so this device alone ends what it left half sent.
#[tokio::test]
async fn removing_a_connection_still_asked_about_takes_its_password_too() {
    for encrypted in [false, true] {
        for ended in [false, true] {
            for (port, secrets) in [(5432, TeamSecrets::Keep), (6000, untouched()), (6000, password())] {
                let case = format!("encrypted {encrypted}, ended {ended}, {port}");
                let mut world = shop_world(encrypted).await;
                if ended {
                    remove(&world.owner, &world).await;
                } else {
                    killed_removing(&mut world, Killed::Answered).await;
                }
                publish_connection(&world.editor, world.team, connection("Shop 2", port, secrets)).await;
                assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), 1, "{case}");

                let removed = remove(&world.editor, &world).await;

                assert_eq!((removed.unsent, removed.problem), (0, None), "{case}");
                assert!(world.editor.sync.conflicts().await.unwrap().is_empty(), "{case}");
                assert!(!password_lives(&world), "{case}");
                assert_eq!(copies_here(&world.editor, &world), 0, "{case}");
                for device in [&world.viewer, &world.editor] {
                    device.pass().await;
                    assert_eq!(copies_here(device, &world), 0, "{case}, {:?}", device.row);
                }
                publish_connection(&world.editor, world.team, connection("Shop 3", 5432, untouched())).await;
                assert_eq!(copies_here(&world.editor, &world), 0, "no password comes back: {case}");
            }
        }
    }
}

// No pass has ended since the removal, so nothing but the removal itself has dropped the kept copy.
#[tokio::test]
async fn a_connection_removed_and_added_again_offline_brings_no_password_back() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        remove(&world.owner, &world).await;
        publish_connection(&world.editor, world.team, connection("Shop 2", 5432, untouched())).await;
        assert_eq!(copies_here(&world.editor, &world), 1, "it waits for the answer");

        world.editor.wire.set_offline(true);
        remove(&world.editor, &world).await;
        publish_connection(&world.editor, world.team, connection("Shop 3", 5432, untouched())).await;
        world.editor.wire.set_offline(false);
        keep_mine(&world.editor).await;
        everyone_catches_up(&world).await;

        assert!(!password_lives(&world), "encrypted {encrypted}");
        for device in [&world.owner, &world.editor, &world.viewer] {
            assert_eq!(
                copies_here(device, &world),
                0,
                "encrypted {encrypted}, {:?}",
                device.row
            );
        }
    }
}

pub(super) fn clearing() -> TeamSecrets {
    TeamSecrets::Edit {
        set: Vec::new(),
        cleared: vec![SecretKind::Password],
    }
}

// The teammate cleared the password first, so the removal took none and Keep Mine has none to send back.
#[tokio::test]
async fn keep_mine_brings_back_no_password_a_teammate_cleared_before_the_removal() {
    for encrypted in [false, true] {
        for saved_between in [false, true] {
            let case = format!("encrypted {encrypted}, saved between {saved_between}");
            let world = shop_world(encrypted).await;
            publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
            if saved_between {
                world.editor.wire.cut_next_push();
                publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 7")]).await;
                world.editor.wire.cut_next_push();
                publish_connection(&world.editor, world.team, connection("Shop", 5432, untouched())).await;
                assert_eq!(copies_here(&world.editor, &world), 0, "{case}");
            }
            remove(&world.owner, &world).await;

            publish_connection(&world.editor, world.team, connection("Shop 2", 5432, untouched())).await;
            keep_mine(&world.editor).await;
            everyone_catches_up(&world).await;

            assert!(!password_lives(&world), "{case}");
            assert!(nobody_reads_it(&world).await, "{case}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unasked {
    TurnedDownBefore,
    NoLongerWrites,
    LeftTheTeam,
}

#[tokio::test]
async fn a_save_that_asks_nothing_keeps_no_copy_of_the_password() {
    for encrypted in [false, true] {
        for why in [Unasked::TurnedDownBefore, Unasked::NoLongerWrites, Unasked::LeftTheTeam] {
            let case = format!("encrypted {encrypted}, {why:?}");
            let world = shop_world(encrypted).await;
            let mine = || connection("Mine", 5432, TeamSecrets::Keep);
            if why == Unasked::TurnedDownBefore {
                world.editor.wire.cut_next_push();
                publish_connection(&world.editor, world.team, mine()).await;
                publish_connection(&world.owner, world.team, connection("Theirs", 5432, TeamSecrets::Keep)).await;
                world.editor.pass().await;
                answer(&world.editor, ConflictChoice::KeepTheirs).await;
                everyone_catches_up(&world).await;
            }
            remove(&world.owner, &world).await;
            let editor = world.editor.account;
            match why {
                Unasked::TurnedDownBefore => {}
                Unasked::NoLongerWrites => world.server.set_role(world.team, editor, Some(Role::Member)),
                Unasked::LeftTheTeam => world.server.set_role(world.team, editor, None),
            }

            let saved = world
                .editor
                .sync
                .publish_team_connections(world.team, vec![mine()])
                .await;

            assert_eq!(saved.is_ok(), why == Unasked::TurnedDownBefore, "{case}");
            assert!(world.editor.sync.conflicts().await.unwrap().is_empty(), "{case}");
            assert_eq!(copies_here(&world.editor, &world), 0, "{case}");
        }
    }
}

// The first save died before it could ask, and the team has had another password since.
#[tokio::test]
async fn a_save_uses_no_copy_an_unfinished_one_left() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        world.editor.wire.cut_next_push();
        publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 7")]).await;
        remove(&world.owner, &world).await;
        let (reached, _) = world.editor.wire.hold_next_push();
        tokio::select! {
            _ = publish_connection(&world.editor, world.team, connection("Shop 2", 5432, untouched())) => {
                panic!("the save ended")
            }
            () = reached.notified() => {}
        }
        assert_eq!(copies_here(&world.editor, &world), 1, "encrypted {encrypted}");
        publish_connection(&world.owner, world.team, connection("Shop 3", 5432, password())).await;
        keep_mine(&world.owner).await;
        assert!(password_lives(&world), "encrypted {encrypted}");
        remove(&world.owner, &world).await;

        publish_connection(&world.editor, world.team, connection("Shop 2", 5432, untouched())).await;
        keep_mine(&world.editor).await;
        everyone_catches_up(&world).await;

        assert!(!password_lives(&world), "encrypted {encrypted}");
        assert!(nobody_reads_it(&world).await, "encrypted {encrypted}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Meets {
    Nothing,
    // The team removed the connection, and this computer hears of it in the save.
    Removal,
    OpenRemovalQuestion,
    OpenPortQuestion,
}

impl Meets {
    async fn prepare(self, world: &World) {
        let saved = |port| publish_connection(&world.editor, world.team, connection("Shop 2", port, untouched()));
        match self {
            Self::Nothing => {}
            Self::Removal => {
                remove(&world.owner, world).await;
            }
            Self::OpenRemovalQuestion => {
                remove(&world.owner, world).await;
                saved(5999).await;
            }
            Self::OpenPortQuestion => {
                world.editor.wire.cut_next_push();
                saved(5999).await;
                let theirs = connection("Shop", 7777, untouched());
                publish_connection(&world.owner, world.team, theirs).await;
                world.editor.pass().await;
            }
        }
        let open = usize::from(matches!(self, Self::OpenRemovalQuestion | Self::OpenPortQuestion));
        assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), open, "{self:?}");
    }
}

pub(super) const SAVED_PORT: u16 = 6000;

pub(super) fn setting(value: &str) -> TeamSecrets {
    TeamSecrets::Edit {
        set: vec![TeamSecret {
            kind: SecretKind::Password,
            value: SecretString::from(value.to_owned()),
        }],
        cleared: Vec::new(),
    }
}

async fn wrote_the_save(device: &Device, world: &World) -> bool {
    let port = |fields: &serde_json::Value| fields["port"] == SAVED_PORT;
    let scope = ScopeName::Team(world.team);
    let store = device.store.as_ref().unwrap();
    let held = store.team_blocking(&scope.wire()).unwrap();
    let claims = store.local_blocking(&scope.wire()).unwrap().claims;
    if held.is_some_and(|team| team.items.iter().any(|item| port(&item.fields)))
        || claims.iter().any(|claim| port(&claim.fields))
    {
        return true;
    }
    // Nothing polls the save here, so a transaction it holds or is next in line for would never be free. It has its
    // next step first, and the rows are read after that.
    let mut begin = device.state.begin();
    let Poll::Ready(txn) = std::future::poll_fn(|cx| Poll::Ready(begin.as_mut().poll(cx))).await else {
        return false;
    };
    let rows = txn
        .unwrap()
        .scan(&RowRange::Scope(Table::Conflicts, scope))
        .await
        .unwrap();
    rows.iter()
        .any(|row| matches!(row, Row::Conflict(row) if row.mine.as_ref().is_some_and(port)))
}

// The app dies `later` steps after the save's first trace on the disk.
async fn killed_saving(device: &Device, world: &World, secrets: TeamSecrets, later: usize) {
    let mut save = Box::pin(publish_connection(
        device,
        world.team,
        connection("Shop 3", SAVED_PORT, secrets),
    ));
    let mut left = None;
    while left != Some(0) {
        let done = std::future::poll_fn(|cx| Poll::Ready(save.as_mut().poll(cx).is_ready())).await;
        assert!(!done, "the save ended");
        // What it handed to another thread has landed by its next step.
        device.store.as_ref().unwrap().settled().await;
        tokio::time::sleep(Duration::from_millis(1)).await;
        left = match left {
            Some(left) => Some(left - 1),
            None if wrote_the_save(device, world).await => Some(later),
            None => None,
        };
    }
}

#[tokio::test]
async fn a_save_the_app_died_in_leaves_a_password_everyone_reads() {
    for encrypted in [false, true] {
        for meets in [
            Meets::Nothing,
            Meets::Removal,
            Meets::OpenRemovalQuestion,
            Meets::OpenPortQuestion,
        ] {
            for (secrets, value) in [(untouched(), "s3cret"), (setting("newer"), "newer")] {
                for later in [0, 3] {
                    let case = format!("encrypted {encrypted}, {meets:?}, {value}, {later} steps later");
                    let mut world = shop_world(encrypted).await;
                    meets.prepare(&world).await;

                    killed_saving(&world.editor, &world, secrets.clone(), later).await;
                    world.editor = world.editor.restarted().await;
                    world.editor.pass().await;
                    let asked = world.editor.sync.conflicts().await.unwrap().len();
                    assert_eq!(asked, usize::from(meets != Meets::Nothing), "{case}");
                    answer(&world.editor, ConflictChoice::KeepMine).await;
                    everyone_catches_up(&world).await;

                    let row = world.owner.store.as_ref().unwrap();
                    let items = row
                        .team_blocking(&ScopeName::Team(world.team).wire())
                        .unwrap()
                        .unwrap()
                        .items;
                    assert!(items.iter().any(|item| item.fields["port"] == SAVED_PORT), "{case}");
                    for device in [&world.owner, &world.editor, &world.viewer] {
                        assert_eq!(passwords(device, &world).await, [value], "{case}, {:?}", device.row);
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn a_connection_removed_while_password_sync_was_off_leaves_no_copy_of_its_password() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        world.server.set_policies(Policies {
            password_sync: false,
            ..Policies::default()
        });
        remove(&world.owner, &world).await;
        everyone_catches_up(&world).await;
        world.server.set_policies(Policies::default());
        everyone_catches_up(&world).await;

        for device in [&world.owner, &world.editor, &world.viewer] {
            let case = format!("encrypted {encrypted}, {:?}", device.row);
            assert_eq!(copies_here(device, &world), 0, "{case}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    WaitedForTheRemoval,
    SavedOverIt,
    SavedOverItTwice,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Heard {
    BeforeTheAnswer,
    AfterTheAnswer,
    // The server turned the connection down in between, so a whole pass ended with it still to send.
    AfterARefusal,
}

// The teammate removes the connection and adds it back with a new password, and this computer picks Keep Mine.
async fn keep_mine_meets_a_newer_password(encrypted: bool, change: Change, ended: bool, heard: Heard, there: u16) {
    for (port, secrets, value) in [
        (5432, untouched(), "newer"),
        (SAVED_PORT, untouched(), "newer"),
        (SAVED_PORT, setting("mine"), "mine"),
        (SAVED_PORT, password(), "s3cret"),
    ] {
        // Retyping the old password into an edit that waited reads as no change of it.
        if change == Change::WaitedForTheRemoval && value == "s3cret" {
            continue;
        }
        let case = format!("encrypted {encrypted}, {change:?}, ended {ended}, {heard:?}, {there}, {port}, {value}");
        let mut world = shop_world(encrypted).await;
        let save = connection("Shop 2", port, secrets);
        if change == Change::WaitedForTheRemoval {
            world.editor.wire.cut_next_push();
            publish_connection(&world.editor, world.team, save.clone()).await;
        }
        if ended {
            remove(&world.owner, &world).await;
        } else {
            killed_removing(&mut world, Killed::Answered).await;
            world.owner = world.owner.restarted().await;
        }
        if change == Change::SavedOverItTwice {
            publish_connection(&world.editor, world.team, connection("Shop 2", 5999, untouched())).await;
        }
        if change == Change::WaitedForTheRemoval {
            world.editor.pass().await;
        } else {
            publish_connection(&world.editor, world.team, save).await;
        }
        if heard == Heard::AfterARefusal {
            world.editor.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
            keep_mine(&world.editor).await;
            world.editor.wire.refuse_items(None);
        }
        let theirs = connection("Shop", there, setting("newer"));
        publish_connection(&world.owner, world.team, theirs).await;
        keep_mine(&world.owner).await;
        if heard == Heard::BeforeTheAnswer {
            world.editor.pass().await;
        }
        for _ in 0..2 {
            answer(&world.editor, ConflictChoice::KeepMine).await;
            everyone_catches_up(&world).await;
        }

        for device in [&world.owner, &world.editor, &world.viewer] {
            assert_eq!(passwords(device, &world).await, [value], "{case}, {:?}", device.row);
            assert_eq!(copies_here(device, &world), 1, "{case}, {:?}", device.row);
        }
    }
}

#[tokio::test]
async fn keep_mine_puts_no_old_password_over_one_the_team_set_since() {
    for encrypted in [false, true] {
        for change in [Change::WaitedForTheRemoval, Change::SavedOverIt] {
            for ended in [false, true] {
                for heard in [Heard::BeforeTheAnswer, Heard::AfterTheAnswer] {
                    keep_mine_meets_a_newer_password(encrypted, change, ended, heard, 5432).await;
                }
            }
        }
    }
}

#[tokio::test]
async fn keep_mine_puts_no_old_password_over_a_newer_one_after_a_second_save_or_a_refusal() {
    for encrypted in [false, true] {
        for (change, heard) in [
            (Change::SavedOverItTwice, Heard::BeforeTheAnswer),
            (Change::SavedOverItTwice, Heard::AfterTheAnswer),
            (Change::SavedOverIt, Heard::AfterARefusal),
        ] {
            keep_mine_meets_a_newer_password(encrypted, change, true, heard, 5432).await;
        }
    }
}

#[tokio::test]
async fn keep_mine_over_a_connection_added_back_elsewhere_leaves_a_password_for_the_place_kept() {
    for encrypted in [false, true] {
        for change in [Change::WaitedForTheRemoval, Change::SavedOverIt] {
            for heard in [Heard::BeforeTheAnswer, Heard::AfterTheAnswer] {
                keep_mine_meets_a_newer_password(encrypted, change, true, heard, 8888).await;
            }
        }
    }
}

// A teammate removed the connection, this computer saved over that with no password of its own, and the teammate added it
// back at 5432 with `back`. `then` happens before Keep Mine.
async fn keep_mine_over_one_added_back(
    encrypted: bool,
    (name, port): (&'static str, u16),
    back: TeamSecrets,
    then: Option<TeamConnection>,
) -> World {
    let world = shop_world(encrypted).await;
    remove(&world.owner, &world).await;
    publish_connection(&world.editor, world.team, connection(name, port, untouched())).await;
    added_back(&world, connection("Shop", 5432, back)).await;
    asked_and_unsent(&world, "added back").await;
    if let Some(then) = then {
        publish_connection(&world.owner, world.team, then).await;
        world.editor.pass().await;
    }
    answer(&world.editor, ConflictChoice::KeepMine).await;
    everyone_catches_up(&world).await;
    world
}

// What the teammate does after adding the connection back, and the password everyone reads for the place kept.
#[tokio::test]
async fn keep_mine_sends_the_password_the_team_has_when_it_is_picked() {
    let at = |port, secrets| Some(connection("Shop", port, secrets));
    for encrypted in [false, true] {
        for (name, port) in [("Mine", 5432), ("Mine", SAVED_PORT)] {
            for (back, then, value) in [
                (untouched(), at(5432, setting("newer")), "newer"),
                (setting("newer"), at(7777, untouched()), "newer"),
                (setting("newer"), at(5432, setting("newest")), "newest"),
                (setting("newer"), at(7777, setting("newest")), "newest"),
            ] {
                let case = format!("encrypted {encrypted}, {port}, {back:?}, {then:?}");
                let world = keep_mine_over_one_added_back(encrypted, (name, port), back, then).await;
                everyone_has(&world, name, port, value, &case).await;
            }
        }
    }
}

#[tokio::test]
async fn keep_mine_sends_no_password_when_the_team_has_none_since_the_connection_came_back() {
    for encrypted in [false, true] {
        for (name, port) in [("Mine", 5432), ("Mine", SAVED_PORT)] {
            for (back, then) in [
                (untouched(), None),
                (setting("newer"), Some(connection("Shop", 5432, clearing()))),
            ] {
                let case = format!("encrypted {encrypted}, {port}, {back:?}, {then:?}");
                let world = keep_mine_over_one_added_back(encrypted, (name, port), back, then).await;
                nobody_has_a_password(&world, "Mine", &case).await;
            }
        }
    }
}

pub(super) async fn nobody_has_a_password(world: &World, name: &str, case: &str) {
    assert!(!password_lives(world), "{case}");
    assert!(nobody_reads_it(world).await, "{case}");
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(
            held_here(device, world).unwrap()["name"],
            json!(name),
            "{case}, {:?}",
            device.row
        );
        assert_eq!(copies_here(device, world), 0, "{case}, {:?}", device.row);
    }
}

// This computer saw the connection come back, then its second removal: Keep Mine sends the password the team had last,
// which may be none.
#[tokio::test]
async fn keep_mine_after_a_second_removal_sends_the_team_s_last_password() {
    for encrypted in [false, true] {
        for port in [5432, SAVED_PORT] {
            for (back, value) in [(untouched(), None), (setting("newer"), Some("newer"))] {
                let case = format!("encrypted {encrypted}, {port}, {value:?}");
                let world = shop_world(encrypted).await;
                remove(&world.owner, &world).await;
                publish_connection(&world.editor, world.team, connection("Mine", port, untouched())).await;
                added_back(&world, connection("Shop", 5432, back)).await;
                asked_and_unsent(&world, &case).await;
                remove(&world.owner, &world).await;
                asked_and_unsent(&world, &case).await;

                answer(&world.editor, ConflictChoice::KeepMine).await;
                everyone_catches_up(&world).await;

                match value {
                    Some(value) => everyone_has(&world, "Mine", port, value, &case).await,
                    None => nobody_has_a_password(&world, "Mine", &case).await,
                }
            }
        }
    }
}

// The team takes the editor's new port, and the push of its password is cut. A teammate moves the connection on.
#[tokio::test]
async fn a_password_left_behind_by_a_cut_push_goes_over_none_set_for_a_later_move() {
    for (encrypted, secrets, approves) in [
        (false, setting("mine"), true),
        (false, setting("mine"), false),
        (false, untouched(), true),
        (true, setting("mine"), true),
        (true, setting("mine"), false),
        (true, untouched(), true),
    ] {
        let case = format!("encrypted {encrypted}, {secrets:?}, approves {approves}");
        let world = shop_world(encrypted).await;
        let before = revision(&world);
        let sealed = world.row("secret_envelope", &envelope()).revision;
        let (reached, release) = world.editor.wire.hold_next_push();
        let mine = vec![connection("Shop", SAVED_PORT, secrets)];
        tokio::join!(
            async { world.editor.sync.publish_team_connections(world.team, mine).await.ok() },
            async {
                reached.notified().await;
                release.notify_one();
                while revision(&world) == before {
                    tokio::task::yield_now().await;
                }
                world.editor.wire.cut_next_push();
            }
        );
        assert_eq!(world.row("secret_envelope", &envelope()).revision, sealed, "{case}");

        world.owner.pass().await;
        approve_all(&world.owner).await;
        publish_connection(&world.owner, world.team, connection("Shop", 8888, setting("newer"))).await;
        world.editor.pass().await;
        if approves {
            everyone_catches_up(&world).await;
        }
        for device in [&world.owner, &world.viewer] {
            device.pass().await;
            approve_all(device).await;
            assert_eq!(passwords(device, &world).await, ["newer"], "{case}, {:?}", device.row);
        }
        if approves {
            assert_eq!(passwords(&world.editor, &world).await, ["newer"], "{case}");
        }
    }
}

// Damaged, or written by a newer app.
#[tokio::test]
async fn a_team_library_file_that_does_not_read_stops_no_personal_sync() {
    for bytes in ["{", r#"{"kind":"team_library","version":99}"#] {
        let server = FakeServer::new();
        let dir = tempfile::tempdir().unwrap();
        let device = Device::with_team_library(&server, new_account(), "alone", dir.path()).await;
        device.genesis().await;
        let whole = device.try_pass().await.unwrap();
        let poll = device.sync.run_pass(PassReason::ApprovalPoll).await.unwrap();
        let file = device.store.as_ref().unwrap().path().to_owned();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();

        let passed = device.try_pass().await.unwrap();
        let polled = device.sync.run_pass(PassReason::ApprovalPoll).await.unwrap();

        assert!(passed.reached.contains(&ScopeName::Personal), "{bytes}");
        assert_eq!(passed.reached, whole.reached, "{bytes}");
        assert_eq!(polled.reached, poll.reached, "{bytes}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), bytes);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Renames,
    Moves,
    SetsAPassword,
    Removes,
    RemovesAndAdds,
    // Nothing new, and the server serves what it has once more.
    ServedAgain,
}

impl Next {
    // What the teammate has in the end: a name, a port and the password.
    fn theirs(self) -> Option<(&'static str, u16, &'static str)> {
        match self {
            Self::Renames => Some(("Again", 5432, "newer")),
            Self::Moves => Some(("Shop", 7777, "newer")),
            Self::SetsAPassword => Some(("Shop", 5432, "newest")),
            Self::Removes => None,
            Self::RemovesAndAdds => Some(("Again", 5432, "newest")),
            Self::ServedAgain => Some(("Shop", 5432, "newer")),
        }
    }

    async fn happen(self, world: &World) {
        if matches!(self, Self::Removes | Self::RemovesAndAdds) {
            remove(&world.owner, world).await;
            asked_and_unsent(world, "removed again").await;
        }
        match self.theirs() {
            _ if self == Self::ServedAgain => world.server.expire_cursors(),
            Some((name, port, value)) => added_back(world, connection(name, port, setting(value))).await,
            None => {}
        }
    }
}

pub(super) async fn added_back(world: &World, copy: TeamConnection) {
    publish_connection(&world.owner, world.team, copy).await;
    answer(&world.owner, ConflictChoice::KeepMine).await;
    world.owner.pass().await;
}

async fn asked_and_unsent(world: &World, case: &str) {
    world.editor.pass().await;
    assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), 1, "{case}");
    assert_eq!(unsent(&world.editor).await, 1, "{case}");
}

pub(super) fn held_here(device: &Device, world: &World) -> Option<serde_json::Value> {
    let store = device.store.as_ref().unwrap();
    let team = store.team_blocking(&ScopeName::Team(world.team).wire()).unwrap()?;
    let mut items = team.items.into_iter();
    items.find(|item| item.id == id(CONNECTION)).map(|item| item.fields)
}

pub(super) async fn everyone_has(world: &World, name: &str, port: u16, value: &str, case: &str) {
    for device in [&world.owner, &world.editor, &world.viewer] {
        let held = held_here(device, world).unwrap_or_default();
        assert_eq!(
            (&held["name"], &held["port"]),
            (&json!(name), &json!(port)),
            "{case}, {:?}",
            device.row
        );
        assert_eq!(passwords(device, world).await, [value], "{case}, {:?}", device.row);
    }
}

async fn a_question_outlives(encrypted: bool, next: Next, choice: ConflictChoice) {
    let case = format!("encrypted {encrypted}, {next:?}, {choice:?}");
    let world = shop_world(encrypted).await;
    remove(&world.owner, &world).await;
    publish_connection(
        &world.editor,
        world.team,
        connection("Mine", SAVED_PORT, setting("own")),
    )
    .await;
    added_back(&world, connection("Shop", 5432, setting("newer"))).await;
    asked_and_unsent(&world, &case).await;

    next.happen(&world).await;
    asked_and_unsent(&world, &case).await;
    answer(&world.editor, choice).await;
    world.editor.pass().await;
    let gone = choice == ConflictChoice::KeepTheirs && next == Next::Removes;
    let deleted = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).deleted.is_some();
    assert_eq!(deleted, gone, "{case}");
    everyone_catches_up(&world).await;

    match (choice, next.theirs()) {
        (ConflictChoice::KeepMine, _) => everyone_has(&world, "Mine", SAVED_PORT, "own", &case).await,
        (ConflictChoice::KeepTheirs, Some((name, port, value))) => {
            everyone_has(&world, name, port, value, &case).await;
        }
        (ConflictChoice::KeepTheirs, None) => assert!(nobody_reads_it(&world).await, "{case}"),
    }
}

// The person saved over a teammate's removal, the teammate added the connection back, and does one more thing before
// the answer.
#[tokio::test]
async fn a_question_over_a_removed_connection_outlives_the_teammate_s_next_change() {
    for next in [
        Next::Renames,
        Next::Moves,
        Next::SetsAPassword,
        Next::Removes,
        Next::RemovesAndAdds,
        Next::ServedAgain,
    ] {
        for choice in [ConflictChoice::KeepMine, ConflictChoice::KeepTheirs] {
            a_question_outlives(false, next, choice).await;
        }
    }
    for next in [Next::Renames, Next::Removes] {
        a_question_outlives(true, next, ConflictChoice::KeepMine).await;
    }
}

// Nothing the teammate added back differs from it, so there is nothing to ask, and the edit goes up.
#[tokio::test]
async fn an_edit_over_a_removal_that_meets_no_other_goes_up_once_the_connection_is_back() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        remove(&world.owner, &world).await;
        let mut save = connection("Shop", 5432, untouched());
        save.settings["sshConfig"] = json!({"enabled": true, "host": "bastion.internal", "port": 22,
            "username": "ops", "authMethod": "Password"});
        publish_connection(&world.editor, world.team, save.clone()).await;
        added_back(&world, connection("Shop", 5432, setting("newer"))).await;
        world.editor.pass().await;

        assert!(
            world.editor.sync.conflicts().await.unwrap().is_empty(),
            "encrypted {encrypted}"
        );
        everyone_catches_up(&world).await;
        for device in [&world.owner, &world.editor, &world.viewer] {
            let held = held_here(device, &world).unwrap();
            assert_eq!(
                held["sshConfig"], save.settings["sshConfig"],
                "encrypted {encrypted}, {:?}",
                device.row
            );
        }
        everyone_has(&world, "Shop", 5432, "newer", &format!("encrypted {encrypted}")).await;
    }
}

// Every member that says where the connection goes is asked about, so none of it waits in the review.
#[tokio::test]
async fn a_connection_asked_about_whole_lands_whole() {
    for choice in [ConflictChoice::KeepMine, ConflictChoice::KeepTheirs] {
        let world = shop_world(false).await;
        remove(&world.owner, &world).await;
        let mut save = connection("Mine", SAVED_PORT, setting("own"));
        for (member, value) in [
            ("type", "MySQL"),
            ("host", "else.internal"),
            ("database", "other"),
            ("username", "root"),
        ] {
            save.settings[member] = json!(value);
        }
        publish_connection(&world.editor, world.team, save.clone()).await;
        let theirs = connection("Shop", 5432, setting("newer"));
        added_back(&world, theirs.clone()).await;
        asked_and_unsent(&world, &format!("{choice:?}")).await;
        assert_eq!(
            held_here(&world.editor, &world),
            None,
            "nothing lands before the answer: {choice:?}"
        );

        answer(&world.editor, choice).await;
        everyone_catches_up(&world).await;

        let (kept, value) = match choice {
            ConflictChoice::KeepMine => (&save, "own"),
            ConflictChoice::KeepTheirs => (&theirs, "newer"),
        };
        for device in [&world.owner, &world.editor, &world.viewer] {
            let held = held_here(device, &world).unwrap();
            for member in ["name", "type", "host", "port", "database", "username"] {
                assert_eq!(
                    held[member], kept.settings[member],
                    "{choice:?}, {member}, {:?}",
                    device.row
                );
            }
            assert_eq!(passwords(device, &world).await, [value], "{choice:?}, {:?}", device.row);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Typed {
    BeforeTheRemoval,
    AfterIt,
}

// The team had no password this computer knows of. A teammate sets one, removes the connection and adds it back.
#[tokio::test]
async fn a_password_typed_where_the_team_had_none_gives_way_to_no_teammate_s() {
    for encrypted in [false, true] {
        for typed in [Typed::BeforeTheRemoval, Typed::AfterIt] {
            for port in [5432, SAVED_PORT] {
                let case = format!("encrypted {encrypted}, {typed:?}, {port}");
                let world = shop_world(encrypted).await;
                publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
                everyone_catches_up(&world).await;
                assert!(!password_lives(&world), "{case}");
                let save = connection("Mine", port, setting("own"));
                if typed == Typed::BeforeTheRemoval {
                    world.editor.wire.cut_next_push();
                    publish_connection(&world.editor, world.team, save.clone()).await;
                }
                publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("theirs"))).await;
                remove(&world.owner, &world).await;
                if typed == Typed::BeforeTheRemoval {
                    world.editor.pass().await;
                } else {
                    publish_connection(&world.editor, world.team, save).await;
                }
                added_back(&world, connection("Shop", 5432, setting("later"))).await;
                world.editor.pass().await;
                for _ in 0..2 {
                    answer(&world.editor, ConflictChoice::KeepMine).await;
                    everyone_catches_up(&world).await;
                }

                for device in [&world.owner, &world.editor, &world.viewer] {
                    assert_eq!(passwords(device, &world).await, ["own"], "{case}, {:?}", device.row);
                }
            }
        }
    }
}

// The teammate's copy goes through a tunnel the person never saw. Nothing is asked over the edit, and the tunnel waits for
// approval as any other does.
#[tokio::test]
async fn a_tunnel_a_teammate_adds_with_the_connection_waits_beside_the_edit() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        remove(&world.owner, &world).await;
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("own"))).await;
        let mut theirs = connection("Shop", 5432, setting("newer"));
        theirs.settings["sshConfig"] = json!({"enabled": true, "host": "elsewhere", "port": 22, "username": "ops",
            "authMethod": "Password"});
        added_back(&world, theirs).await;
        world.editor.pass().await;
        world.editor.pass().await;

        assert!(
            world.editor.sync.conflicts().await.unwrap().is_empty(),
            "encrypted {encrypted}"
        );
        let waits = world.editor.sync.approvals().await.unwrap();
        let mut fields = waits.iter().flat_map(|one| &one.fields).map(|field| &field.field);
        assert_eq!(waits.len(), 1, "encrypted {encrypted}");
        assert!(
            fields.all(|field| field.starts_with("/sshConfig")),
            "encrypted {encrypted}, {waits:?}"
        );
        let held = held_here(&world.editor, &world).unwrap();
        assert!(held["sshConfig"]["host"].is_null(), "encrypted {encrypted}, {held}");
        let owners = held_here(&world.owner, &world);
        world.owner.pass().await;
        assert_eq!(
            held_here(&world.owner, &world),
            owners,
            "the team keeps it, encrypted {encrypted}"
        );
    }
}

pub(super) async fn refuse_all(device: &Device) {
    for one in device.sync.approvals().await.unwrap() {
        device
            .sync
            .decide_record_approval(one.key, one.digest, false)
            .await
            .unwrap();
    }
}

// The person refused the review of a connection a teammate added back, then took the teammate's side of the question
// about it. The review asks again, or the connection would stay out with nothing left to answer.
#[tokio::test]
async fn keep_theirs_after_a_refusal_asks_about_the_connection_again() {
    for encrypted in [false, true] {
        for (saved, moves) in [(SAVED_PORT, true), (SAVED_PORT, false), (5432, false)] {
            let case = format!("encrypted {encrypted}, saved {saved}, moves {moves}");
            let world = shop_world(encrypted).await;
            remove(&world.owner, &world).await;
            publish_connection(&world.editor, world.team, connection("Mine", saved, setting("own"))).await;
            added_back(&world, connection("Shop", 5432, setting("newer"))).await;
            asked_and_unsent(&world, &case).await;
            refuse_all(&world.editor).await;
            let mut theirs = connection("Shop", 5432, setting("newer"));
            if moves {
                theirs = connection("Shop", 7777, setting("newest"));
                theirs.settings["host"] = json!("moved.internal");
                publish_connection(&world.owner, world.team, theirs.clone()).await;
                asked_and_unsent(&world, &case).await;
                refuse_all(&world.editor).await;
            }

            answer(&world.editor, ConflictChoice::KeepTheirs).await;
            world.editor.pass().await;
            assert_eq!(world.editor.sync.approvals().await.unwrap().len(), 1, "{case}");
            assert_eq!(held_here(&world.editor, &world), None, "{case}");
            everyone_catches_up(&world).await;

            let (port, value) = if moves { (7777, "newest") } else { (5432, "newer") };
            everyone_has(&world, "Shop", port, value, &case).await;
            for device in [&world.owner, &world.editor, &world.viewer] {
                let held = held_here(device, &world).unwrap();
                assert_eq!(held["host"], theirs.settings["host"], "{case}, {:?}", device.row);
            }
        }
    }
}

// An unencrypted team's server keeps a removed item's fields and writes one added back over them, so a tunnel or a
// driver's field it no longer has must not come back for the others. A member a newer build wrote stays (0152, Writing).
#[tokio::test]
async fn a_connection_added_back_brings_nothing_of_the_removed_one() {
    let tunnel = json!({"enabled": true, "host": "bastion.internal", "port": 22, "username": "ops",
        "authMethod": "Password", "remoteFilePath": "/srv/shop.db", "newer": 1});
    let bare = json!({"enabled": true, "host": "bastion.internal", "port": 22, "username": "ops",
        "authMethod": "Password"});
    for encrypted in [false, true] {
        for kept_tunnel in [None, Some(&bare)] {
            for by_teammate in [false, true] {
                let case = format!("encrypted {encrypted}, {kept_tunnel:?}, by a teammate {by_teammate}");
                let world = shop_world(encrypted).await;
                let mut old = connection("Old", 5432, setting("old"));
                old.settings["sshConfig"] = tunnel.clone();
                old.settings["additionalFields"] = json!({"region": "eu", "schema": "old"});
                old.settings["newer"] = json!({"a": 1});
                publish_connection(&world.owner, world.team, old).await;
                everyone_catches_up(&world).await;
                remove(&world.owner, &world).await;
                let mut back = connection("Shop", 5432, setting("new"));
                back.settings["additionalFields"] = json!({"schema": "new"});
                if let Some(kept) = kept_tunnel {
                    back.settings["sshConfig"] = kept.clone();
                }
                let sharer = if by_teammate { &world.editor } else { &world.owner };
                sharer.pass().await;
                publish_connection(sharer, world.team, back.clone()).await;
                answer(sharer, ConflictChoice::KeepMine).await;
                everyone_catches_up(&world).await;

                for device in [&world.owner, &world.editor, &world.viewer] {
                    let held = held_here(device, &world).unwrap();
                    let mut team_s = back.settings.clone();
                    // The sharer's own copy never had it.
                    if device.row != sharer.row || !held["newer"].is_null() {
                        team_s["newer"] = json!({"a": 1});
                    }
                    assert_eq!(held, team_s, "{case}, {:?}", device.row);
                }
                everyone_has(&world, "Shop", 5432, "new", &case).await;
            }
        }
    }
}

fn tunneled(copy: TeamConnection) -> TeamConnection {
    let mut copy = copy;
    copy.settings["sshConfig"] = json!({"enabled": true, "host": "bastion.internal", "port": 22, "username": "ops",
        "authMethod": "Password"});
    copy
}

// The question names a tunnel only one side has, and the answer decides it with the rest: beside the other side's
// password it would leave one that opens for nobody.
async fn the_answer_decides_the_tunnel(world: &World, choice: ConflictChoice, kept: (&str, u16, &str), case: &str) {
    let conflicts = world.editor.sync.conflicts().await.unwrap();
    assert_eq!(conflicts.len(), 1, "{case}");
    assert!(
        conflicts[0].fields.contains(&"sshConfig".to_owned()),
        "{case}: {:?}",
        conflicts[0].fields
    );
    answer(&world.editor, choice).await;
    everyone_catches_up(world).await;

    let (name, port, value) = kept;
    everyone_has(world, name, port, value, case).await;
    for device in [&world.owner, &world.editor, &world.viewer] {
        let held = held_here(device, world).unwrap();
        assert!(held["sshConfig"].is_null(), "{case}, {:?}: {held}", device.row);
    }
}

#[tokio::test]
async fn a_question_over_a_connection_added_back_decides_a_tunnel_only_one_side_has() {
    for encrypted in [false, true] {
        for renamed in [false, true] {
            for choice in [ConflictChoice::KeepMine, ConflictChoice::KeepTheirs] {
                let case = format!("encrypted {encrypted}, renamed {renamed}, {choice:?}");
                let world = shop_world(encrypted).await;
                remove(&world.owner, &world).await;
                let mine = connection("Mine", SAVED_PORT, setting("own"));
                let theirs = |name| connection(name, 5432, setting("newer"));
                // The side the person turns down has the tunnel.
                let (mine, tunnel_there) = match choice {
                    ConflictChoice::KeepMine => (mine, true),
                    ConflictChoice::KeepTheirs => (tunneled(mine), false),
                };
                let theirs = |name| {
                    if tunnel_there {
                        tunneled(theirs(name))
                    } else {
                        theirs(name)
                    }
                };
                publish_connection(&world.editor, world.team, mine).await;
                added_back(&world, theirs("Shop")).await;
                world.editor.pass().await;
                if renamed {
                    publish_connection(&world.owner, world.team, theirs("Again")).await;
                    world.editor.pass().await;
                }

                let kept = match choice {
                    ConflictChoice::KeepMine => ("Mine", SAVED_PORT, "own"),
                    ConflictChoice::KeepTheirs if renamed => ("Again", 5432, "newer"),
                    ConflictChoice::KeepTheirs => ("Shop", 5432, "newer"),
                };
                the_answer_decides_the_tunnel(&world, choice, kept, &case).await;
            }
        }
    }
}

// A save over an open question keeps no base, and neither does what the teammate does next.
#[tokio::test]
async fn a_save_over_an_open_question_decides_a_tunnel_only_one_side_has() {
    for encrypted in [false, true] {
        for renamed in [false, true] {
            let case = format!("encrypted {encrypted}, renamed {renamed}");
            let world = shop_world(encrypted).await;
            world.editor.wire.cut_next_push();
            publish_connection(
                &world.editor,
                world.team,
                connection("Shop", SAVED_PORT, setting("own")),
            )
            .await;
            publish_connection(
                &world.owner,
                world.team,
                tunneled(connection("Shop", 7777, setting("newer"))),
            )
            .await;
            asked_and_unsent(&world, &case).await;
            publish_connection(&world.editor, world.team, connection("Mine", 6001, setting("last"))).await;
            if renamed {
                publish_connection(
                    &world.owner,
                    world.team,
                    tunneled(connection("Again", 7777, setting("newer"))),
                )
                .await;
                asked_and_unsent(&world, &case).await;
            }

            the_answer_decides_the_tunnel(&world, ConflictChoice::KeepMine, ("Mine", 6001, "last"), &case).await;
        }
    }
}
