// A password that waits with the review of its connection's move, and what an answer makes of it (0152, Writing): it
// goes up only for a place this computer's person accepted, and none is lost without a word.

use secrecy::SecretString;
use serde_json::json;
use tablepro_records::envelope::SecretKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::team_library::{TeamConnection, TeamSecret, TeamSecrets};
use tablepro_sync::api::transport::RejectedCode;
use tablepro_sync_testing::service::Policies;
use uuid::Uuid;

use super::device::Device;
use super::envelope_life::{
    SAVED_PORT, added_back, answer, clearing, copies_here, envelope, everyone_catches_up, everyone_has, half_removed,
    held_here, nobody_has_a_password, password_lives, passwords, refuse_all, remove, revision, setting, shop_world,
    untouched,
};
use super::team_library_sealed::{World, approve_all, connection, publish_connection, unsent};

const MOVED: u16 = 7000;
const ANOTHER: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00E1;

// The save stays on this computer.
async fn saved_offline(device: &Device, world: &World, copy: TeamConnection) {
    device.wire.cut_next_push();
    assert!(publish_connection(device, world.team, copy).await.unsent > 0);
}

fn sealed_in_the_team(world: &World) -> Option<serde_json::Value> {
    world.row("secret_envelope", &envelope()).fields
}

// The editor typed a password offline, a teammate moved the connection, and the editor's computer asks about the move.
async fn typed_before_a_move(encrypted: bool, theirs: TeamConnection) -> World {
    let world = shop_world(encrypted).await;
    saved_offline(&world.editor, &world, connection("Shop", 5432, setting("typed"))).await;
    publish_connection(&world.owner, world.team, theirs).await;
    world.editor.pass().await;
    assert_eq!(world.editor.sync.approvals().await.unwrap().len(), 1);
    world
}

#[tokio::test]
async fn a_password_typed_before_a_teammate_s_move_stays_here_once_the_move_is_refused() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = typed_before_a_move(encrypted, connection("Shop", MOVED, untouched())).await;
        let theirs = sealed_in_the_team(&world);
        assert_eq!(
            passwords(&world.editor, &world).await,
            ["typed"],
            "{case}, while the move waits"
        );

        refuse_all(&world.editor).await;
        for _ in 0..3 {
            for device in [&world.editor, &world.owner, &world.viewer] {
                device.pass().await;
            }
        }
        for device in [&world.owner, &world.viewer] {
            approve_all(device).await;
            assert_eq!(passwords(device, &world).await, ["s3cret"], "{case}, {:?}", device.row);
        }

        assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
        assert_eq!(held_here(&world.editor, &world).unwrap()["port"], 5432, "{case}");
        assert_eq!(sealed_in_the_team(&world), theirs, "{case}");
    }
}

// The person moves on from the refusal, and their connection goes up with the password they typed.
#[tokio::test]
async fn a_password_kept_through_a_refusal_goes_up_with_the_person_s_own_next_move() {
    for encrypted in [false, true] {
        let world = typed_before_a_move(encrypted, connection("Shop", MOVED, untouched())).await;
        refuse_all(&world.editor).await;
        world.editor.pass().await;

        publish_connection(&world.editor, world.team, connection("Shop", SAVED_PORT, untouched())).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", SAVED_PORT, "typed", &format!("encrypted {encrypted}")).await;
    }
}

#[tokio::test]
async fn a_password_typed_before_a_teammate_s_move_goes_with_the_approved_move() {
    for encrypted in [false, true] {
        for offline in [false, true] {
            let case = format!("encrypted {encrypted}, offline {offline}");
            let world = typed_before_a_move(encrypted, connection("Shop", MOVED, untouched())).await;

            world.editor.wire.set_offline(offline);
            approve_all(&world.editor).await;
            assert_eq!(
                passwords(&world.editor, &world).await,
                ["typed"],
                "{case}, once approved"
            );
            world.editor.wire.set_offline(false);
            everyone_catches_up(&world).await;

            everyone_has(&world, "Shop", MOVED, "typed", &case).await;
            for device in [&world.owner, &world.editor, &world.viewer] {
                assert_eq!(copies_here(device, &world), 1, "{case}, {:?}", device.row);
            }
        }
    }
}

// What the teammate does before and after the editor's computer first asks, and the password everyone reads at the
// place approved.
#[tokio::test]
async fn an_approved_move_keeps_the_password_that_someone_typed_last_for_it() {
    let at = |port, secrets| connection("Shop", port, secrets);
    for encrypted in [false, true] {
        for (then, value) in [
            (vec![at(7777, untouched())], "typed"),
            (vec![at(7777, untouched()), at(7778, untouched())], "typed"),
            (vec![at(MOVED, setting("newer"))], "newer"),
            (vec![at(7777, setting("newer")), at(7778, untouched())], "newer"),
        ] {
            let case = format!("encrypted {encrypted}, {then:?}");
            let port = then.last().unwrap().settings["port"].clone();
            let world = typed_before_a_move(encrypted, at(MOVED, untouched())).await;
            for copy in then {
                publish_connection(&world.owner, world.team, copy).await;
                world.editor.pass().await;
            }

            everyone_catches_up(&world).await;

            let port = u16::try_from(port.as_u64().unwrap()).unwrap();
            everyone_has(&world, "Shop", port, value, &case).await;
        }
    }
}

// The person approves one of two values that say where the connection goes.
#[tokio::test]
async fn a_password_goes_up_only_once_every_value_of_its_place_is_answered() {
    for encrypted in [false, true] {
        for approves in [true, false] {
            let case = format!("encrypted {encrypted}, approves {approves}");
            let mut theirs = connection("Shop", MOVED, untouched());
            theirs.settings["host"] = json!("moved.internal");
            let world = typed_before_a_move(encrypted, theirs).await;
            let sealed = sealed_in_the_team(&world);

            let review = world.editor.sync.approvals().await.unwrap().remove(0);
            let host = review.fields.iter().find(|field| field.field == "/host").unwrap();
            world
                .editor
                .sync
                .decide_approval(review.key.clone(), host.field.clone(), host.digest, true)
                .await
                .unwrap();
            assert_eq!(
                passwords(&world.editor, &world).await,
                ["typed"],
                "{case}, half answered"
            );
            for _ in 0..2 {
                world.editor.pass().await;
            }
            assert_eq!(sealed_in_the_team(&world), sealed, "{case}, half answered");

            if approves {
                approve_all(&world.editor).await;
                everyone_catches_up(&world).await;
                everyone_has(&world, "Shop", MOVED, "typed", &case).await;
            } else {
                refuse_all(&world.editor).await;
                world.editor.pass().await;
                let held = held_here(&world.editor, &world).unwrap();
                assert_eq!(
                    (&held["host"], &held["port"]),
                    (&json!("moved.internal"), &json!(5432)),
                    "{case}"
                );
                assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
                assert_eq!(sealed_in_the_team(&world), sealed, "{case}");
            }
        }
    }
}

// Both renamed it, the editor moved its port and the teammate its host and user. The editor approves the host, keeps the
// teammate's name and then approves the rest, so the password is sealed for a place neither side had.
#[tokio::test]
async fn a_password_no_one_changed_follows_both_moves_when_the_name_is_answered_between_two_approvals() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        saved_offline(&world.editor, &world, connection("Mine", SAVED_PORT, untouched())).await;
        let mut theirs = connection("Theirs", 5432, untouched());
        theirs.settings["host"] = json!("moved.internal");
        theirs.settings["username"] = json!("moved");
        publish_connection(&world.owner, world.team, theirs).await;
        world.editor.pass().await;

        let review = world.editor.sync.approvals().await.unwrap().remove(0);
        let host = review.fields.iter().find(|field| field.field == "/host").unwrap();
        world
            .editor
            .sync
            .decide_approval(review.key.clone(), host.field.clone(), host.digest, true)
            .await
            .unwrap();
        answer(&world.editor, ConflictChoice::KeepTheirs).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Theirs", SAVED_PORT, "s3cret", &case).await;
    }
}

// The person types another password while the move waits.
#[tokio::test]
async fn a_password_typed_while_a_move_waits_waits_with_it() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = typed_before_a_move(encrypted, connection("Shop", MOVED, untouched())).await;
        let sealed = sealed_in_the_team(&world);

        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("last"))).await;
        world.editor.pass().await;
        assert_eq!(passwords(&world.editor, &world).await, ["last"], "{case}");
        assert_eq!(sealed_in_the_team(&world), sealed, "{case}");
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", MOVED, "last", &case).await;
    }
}

// The editor moves the connection offline and leaves its password alone. The teammate sets a new one meanwhile.
#[tokio::test]
async fn a_move_that_leaves_the_password_alone_puts_no_old_one_over_a_teammate_s() {
    for encrypted in [false, true] {
        for renamed in [false, true] {
            let case = format!("encrypted {encrypted}, renamed {renamed}");
            let world = shop_world(encrypted).await;
            saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, untouched())).await;
            publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
            let name = if renamed { "Again" } else { "Shop" };
            if renamed {
                publish_connection(&world.owner, world.team, connection(name, 5432, untouched())).await;
            }

            everyone_catches_up(&world).await;

            everyone_has(&world, name, SAVED_PORT, "newer", &case).await;
        }
    }
}

// The owner adds a removed connection back with a new password, whose push is cut. The editor's Keep Mine, at another
// port, goes up first.
async fn kept_elsewhere_before_the_password(encrypted: bool) -> World {
    let world = shop_world(encrypted).await;
    remove(&world.owner, &world).await;
    publish_connection(&world.editor, world.team, connection("Mine", SAVED_PORT, untouched())).await;
    publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
    let removed = revision(&world);
    let conflict = world.owner.sync.conflicts().await.unwrap().remove(0);
    let mine = ConflictChoice::KeepMine;
    world
        .owner
        .sync
        .resolve_conflict(conflict.key, conflict.digest, mine)
        .await
        .unwrap();
    let (reached, release) = world.owner.wire.hold_next_push();
    tokio::join!(
        async {
            world.owner.try_pass().await.ok();
        },
        async {
            reached.notified().await;
            release.notify_one();
            while revision(&world) == removed {
                tokio::task::yield_now().await;
            }
            world.owner.wire.cut_next_push();
        }
    );
    assert!(!password_lives(&world));

    world.editor.pass().await;
    answer(&world.editor, ConflictChoice::KeepMine).await;
    world.editor.pass().await;
    assert!(!password_lives(&world));
    world.owner.pass().await;
    assert_eq!(world.owner.sync.approvals().await.unwrap().len(), 1);
    assert_eq!(passwords(&world.owner, &world).await, ["newer"]);
    world
}

#[tokio::test]
async fn a_new_password_follows_the_place_a_teammate_kept_once_it_is_approved() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = kept_elsewhere_before_the_password(encrypted).await;
        assert!(
            !password_lives(&world),
            "{case}: sealed for a port the team no longer has"
        );
        everyone_catches_up(&world).await;
        everyone_has(&world, "Mine", SAVED_PORT, "newer", &case).await;
    }
}

#[tokio::test]
async fn a_new_password_stays_with_the_place_its_person_kept() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = kept_elsewhere_before_the_password(encrypted).await;
        refuse_all(&world.owner).await;
        for _ in 0..2 {
            world.owner.pass().await;
            world.editor.pass().await;
        }
        assert!(!password_lives(&world), "{case}");
        assert_eq!(passwords(&world.owner, &world).await, ["newer"], "{case}");
        assert_eq!(held_here(&world.owner, &world).unwrap()["port"], 5432, "{case}");
    }
}

// Between two syncs of the editor's computer the teammate adds the connection back and removes it again.
#[tokio::test]
async fn keep_mine_sends_no_password_from_before_a_removal_it_only_heard_the_second_of() {
    for encrypted in [false, true] {
        for port in [5432, SAVED_PORT] {
            for back in [setting("newer"), untouched(), clearing()] {
                for (mine, value) in [(untouched(), None), (setting("own"), Some("own"))] {
                    let case = format!("encrypted {encrypted}, {port}, {back:?}, {value:?}");
                    let world = shop_world(encrypted).await;
                    remove(&world.owner, &world).await;
                    publish_connection(&world.editor, world.team, connection("Mine", port, mine)).await;
                    added_back(&world, connection("Shop", 5432, back.clone())).await;
                    remove(&world.owner, &world).await;
                    world.editor.pass().await;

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
}

// One removal alone still leaves the team's last password to Keep Mine, whatever serves its deletion again.
#[tokio::test]
async fn keep_mine_after_one_removal_served_twice_still_sends_the_last_password() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        remove(&world.owner, &world).await;
        publish_connection(&world.editor, world.team, connection("Mine", 5432, untouched())).await;
        world.server.expire_cursors();
        world.editor.pass().await;

        answer(&world.editor, ConflictChoice::KeepMine).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Mine", 5432, "s3cret", &format!("encrypted {encrypted}")).await;
        assert_eq!(unsent(&world.editor).await, 0);
    }
}

// The server took the password and its answer was lost. The person then goes back to the one before.
#[tokio::test]
async fn the_last_password_typed_wins_over_one_whose_answer_was_lost() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        world.editor.wire.lose_next_answer();
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;

        world.editor.wire.set_offline(true);
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("s3cret"))).await;
        world.editor.wire.set_offline(false);
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", 5432, "s3cret", &format!("encrypted {encrypted}")).await;
    }
}

// The server takes no more of the library, the person's move among it, and their computer keeps the password for it.
#[tokio::test]
async fn a_password_for_a_move_the_server_refuses_waits_for_the_next_move_it_takes() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        let sealed = sealed_in_the_team(&world);
        world.editor.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
        publish_connection(&world.editor, world.team, connection("Shop", MOVED, setting("typed"))).await;
        for _ in 0..2 {
            world.editor.pass().await;
        }
        assert_eq!(sealed_in_the_team(&world), sealed, "{case}");
        assert_eq!(passwords(&world.viewer, &world).await, ["s3cret"], "{case}");
        assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");

        world.editor.wire.refuse_items(None);
        publish_connection(&world.editor, world.team, connection("Shop", SAVED_PORT, untouched())).await;
        everyone_catches_up(&world).await;
        everyone_has(&world, "Shop", SAVED_PORT, "typed", &case).await;
    }
}

// The editor's move takes the teammate's password with it, its push is cut, and the teammate sets yet another.
#[tokio::test]
async fn a_password_taken_from_a_teammate_for_a_move_gives_way_to_their_next_one() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, untouched())).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
        world.editor.wire.cut_next_push();
        world.editor.try_pass().await.ok();
        assert_eq!(
            passwords(&world.editor, &world).await,
            ["newer"],
            "encrypted {encrypted}"
        );

        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("last"))).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", SAVED_PORT, "last", &format!("encrypted {encrypted}")).await;
    }
}

// The team had no password when both set its first one, and the teammate moved the connection too.
#[tokio::test]
async fn the_first_password_of_an_approved_move_goes_over_one_typed_for_the_old_place() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
        everyone_catches_up(&world).await;

        saved_offline(&world.editor, &world, connection("Shop", 5432, setting("typed"))).await;
        publish_connection(&world.owner, world.team, connection("Shop", MOVED, setting("newer"))).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", MOVED, "newer", &format!("encrypted {encrypted}")).await;
    }
}

// The teammate moves the connection and clears its password. The editor's offline move sealed the old one again.
#[tokio::test]
async fn a_cleared_password_comes_back_with_a_move_only_when_the_person_typed_one() {
    for encrypted in [false, true] {
        for (mine, value) in [(untouched(), None), (setting("typed"), Some("typed"))] {
            let case = format!("encrypted {encrypted}, {value:?}");
            let world = shop_world(encrypted).await;
            saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, mine)).await;
            let mut theirs = connection("Shop", 5432, clearing());
            theirs.settings["host"] = json!("moved.internal");
            publish_connection(&world.owner, world.team, theirs).await;

            everyone_catches_up(&world).await;

            for device in [&world.owner, &world.editor, &world.viewer] {
                let held = held_here(device, &world).unwrap();
                assert_eq!(held["host"], json!("moved.internal"), "{case}, {:?}", device.row);
            }
            match value {
                Some(value) => everyone_has(&world, "Shop", SAVED_PORT, value, &case).await,
                None => nobody_has_a_password(&world, "Shop", &case).await,
            }
        }
    }
}

// Only the password goes, in a page of its own, while the editor's offline move sealed it again.
#[tokio::test]
async fn a_password_cleared_by_itself_does_not_come_back_with_a_move() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, untouched())).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;

        everyone_catches_up(&world).await;

        assert_eq!(held_here(&world.owner, &world).unwrap()["port"], SAVED_PORT);
        nobody_has_a_password(&world, "Shop", &format!("encrypted {encrypted}")).await;
    }
}

// One moves the port and the other the host, both with the password as it was, so neither sealed it for where the
// connection goes in the end.
#[tokio::test]
async fn two_moves_at_once_leave_a_password_that_opens_at_the_place_they_make() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, untouched())).await;
        let mut theirs = connection("Shop", 5432, untouched());
        theirs.settings["host"] = json!("moved.internal");
        publish_connection(&world.owner, world.team, theirs).await;

        everyone_catches_up(&world).await;

        for device in [&world.owner, &world.editor, &world.viewer] {
            let held = held_here(device, &world).unwrap();
            assert_eq!(held["host"], json!("moved.internal"), "{case}, {:?}", device.row);
        }
        everyone_has(&world, "Shop", SAVED_PORT, "s3cret", &case).await;
    }
}

// The editor moved the port and the teammate the host, and both renamed it. The question about the name and the review
// of the host are answered in either order.
#[tokio::test]
async fn two_moves_and_a_question_leave_a_password_that_opens_whichever_is_answered_first() {
    for encrypted in [false, true] {
        for choice in [ConflictChoice::KeepMine, ConflictChoice::KeepTheirs] {
            for approved_first in [false, true] {
                for (mine, theirs, value) in [
                    (untouched(), untouched(), "s3cret"),
                    (untouched(), setting("newer"), "newer"),
                    (setting("typed"), untouched(), "typed"),
                    (setting("typed"), setting("newer"), "typed"),
                ] {
                    let case = format!("encrypted {encrypted}, {choice:?}, first {approved_first}, {value}");
                    let world = shop_world(encrypted).await;
                    saved_offline(&world.editor, &world, connection("Mine", SAVED_PORT, mine)).await;
                    let mut moved = connection("Theirs", 5432, theirs);
                    moved.settings["host"] = json!("moved.internal");
                    publish_connection(&world.owner, world.team, moved).await;
                    world.editor.pass().await;
                    assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), 1, "{case}");

                    if approved_first {
                        approve_all(&world.editor).await;
                    }
                    answer(&world.editor, choice).await;
                    everyone_catches_up(&world).await;

                    let name = if choice == ConflictChoice::KeepMine {
                        "Mine"
                    } else {
                        "Theirs"
                    };
                    everyone_has(&world, name, SAVED_PORT, value, &case).await;
                    assert_eq!(
                        held_here(&world.owner, &world).unwrap()["host"],
                        json!("moved.internal"),
                        "{case}"
                    );
                }
            }
        }
    }
}

// Keep Theirs answers the name alone, so the password waits for the review of the move.
#[tokio::test]
async fn keep_theirs_over_the_name_keeps_a_first_password_for_the_move() {
    for encrypted in [false, true] {
        for approved_first in [false, true] {
            let case = format!("encrypted {encrypted}, first {approved_first}");
            let world = shop_world(encrypted).await;
            publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
            everyone_catches_up(&world).await;
            saved_offline(&world.editor, &world, connection("Mine", 5432, setting("typed"))).await;
            publish_connection(&world.owner, world.team, connection("Theirs", MOVED, untouched())).await;
            world.editor.pass().await;

            if approved_first {
                approve_all(&world.editor).await;
            }
            answer(&world.editor, ConflictChoice::KeepTheirs).await;
            everyone_catches_up(&world).await;
            everyone_has(&world, "Theirs", MOVED, "typed", &case).await;
        }
    }
}

// The teammate's password won an earlier move, so the next one the person types is told apart from that one.
#[tokio::test]
async fn a_password_typed_after_a_teammate_s_won_goes_with_their_next_move() {
    for encrypted in [false, true] {
        let world = typed_before_a_move(encrypted, connection("Shop", MOVED, setting("newer"))).await;
        approve_all(&world.editor).await;
        assert_eq!(passwords(&world.editor, &world).await, ["newer"]);

        saved_offline(&world.editor, &world, connection("Shop", MOVED, setting("own"))).await;
        publish_connection(&world.owner, world.team, connection("Shop", 7777, untouched())).await;
        everyone_catches_up(&world).await;
        everyone_has(&world, "Shop", 7777, "own", &format!("encrypted {encrypted}")).await;
    }
}

// The second save moves the connection and names no password, so the first one's stays for the old place.
#[tokio::test]
async fn a_password_waiting_to_go_up_does_not_follow_a_save_that_leaves_passwords_alone() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        let sealed = sealed_in_the_team(&world);
        world.editor.wire.set_offline(true);
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
        publish_connection(&world.editor, world.team, connection("Shop", MOVED, TeamSecrets::Keep)).await;
        world.editor.wire.set_offline(false);
        everyone_catches_up(&world).await;

        assert_eq!(held_here(&world.owner, &world).unwrap()["port"], MOVED, "{case}");
        assert_eq!(sealed_in_the_team(&world), sealed, "{case}");
        assert!(passwords(&world.viewer, &world).await.is_empty(), "{case}");
    }
}

// The team has the password. Turning password sync off and on leaves it to go up again, still for the old place.
#[tokio::test]
async fn a_password_a_save_left_alone_does_not_follow_the_move_once_password_sync_is_on_again() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        publish_connection(&world.owner, world.team, connection("Shop", MOVED, TeamSecrets::Keep)).await;
        everyone_catches_up(&world).await;
        world.server.set_policies(Policies {
            password_sync: false,
            ..Policies::default()
        });
        everyone_catches_up(&world).await;
        world.server.set_policies(Policies::default());
        everyone_catches_up(&world).await;

        for device in [&world.owner, &world.editor, &world.viewer] {
            let case = format!("{case}, {:?}", device.row);
            assert_eq!(held_here(device, &world).unwrap()["port"], MOVED, "{case}");
            assert!(passwords(device, &world).await.is_empty(), "{case}");
        }
    }
}

// The removal's deletion of the password never went, so the connection comes back over one the team still has.
#[tokio::test]
async fn a_password_a_save_left_alone_does_not_follow_a_connection_brought_back_elsewhere() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        half_removed(&world).await;
        publish_connection(
            &world.editor,
            world.team,
            connection("Mine", SAVED_PORT, TeamSecrets::Keep),
        )
        .await;

        answer(&world.editor, ConflictChoice::KeepMine).await;
        everyone_catches_up(&world).await;

        for device in [&world.owner, &world.editor, &world.viewer] {
            let case = format!("{case}, {:?}", device.row);
            assert_eq!(held_here(device, &world).unwrap()["port"], SAVED_PORT, "{case}");
            assert!(passwords(device, &world).await.is_empty(), "{case}");
        }
    }
}

// The team never had the connection when its second save moves it.
#[tokio::test]
async fn a_new_connection_s_password_does_not_follow_a_save_that_leaves_passwords_alone() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        let mut new = connection("New", 5432, setting("typed"));
        new.id = Uuid::from_u128(ANOTHER);
        let sealed = format!("library_connection/{}/password", new.id.hyphenated());
        world.editor.wire.set_offline(true);
        publish_connection(&world.editor, world.team, new.clone()).await;
        new.settings["port"] = json!(MOVED);
        new.secrets = TeamSecrets::Keep;
        publish_connection(&world.editor, world.team, new).await;
        world.editor.wire.set_offline(false);
        everyone_catches_up(&world).await;

        let stored = world.server.stored(world.scope(), "secret_envelope", &sealed);
        assert!(stored.is_none(), "encrypted {encrypted}");
    }
}

// Both moved the port, and the teammate's password for theirs is not there yet.
#[tokio::test]
async fn keep_theirs_over_the_port_leaves_the_typed_password_with_the_port_turned_down() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        let sealed = sealed_in_the_team(&world);
        saved_offline(&world.editor, &world, connection("Shop", SAVED_PORT, setting("typed"))).await;
        publish_connection(&world.owner, world.team, connection("Shop", MOVED, TeamSecrets::Keep)).await;
        world.editor.pass().await;
        answer(&world.editor, ConflictChoice::KeepTheirs).await;
        everyone_catches_up(&world).await;

        assert_eq!(held_here(&world.editor, &world).unwrap()["port"], MOVED, "{case}");
        assert_eq!(sealed_in_the_team(&world), sealed, "{case}");
        assert!(passwords(&world.editor, &world).await.is_empty(), "{case}");
    }
}

#[tokio::test]
async fn the_password_of_a_connection_the_server_refuses_waits_for_it() {
    for encrypted in [false, true] {
        let case = format!("encrypted {encrypted}");
        let world = shop_world(encrypted).await;
        let mut new = connection("New", 5432, setting("typed"));
        new.id = Uuid::from_u128(ANOTHER);
        let sealed = format!("library_connection/{}/password", new.id.hyphenated());
        let on_server = || world.server.stored(world.scope(), "secret_envelope", &sealed);

        world.editor.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
        publish_connection(&world.editor, world.team, new.clone()).await;
        for _ in 0..2 {
            world.editor.pass().await;
        }
        assert!(on_server().is_none(), "{case}");

        world.editor.wire.refuse_items(None);
        new.settings["name"] = json!("New 2");
        new.secrets = untouched();
        publish_connection(&world.editor, world.team, new).await;
        world.editor.pass().await;
        assert!(on_server().is_some_and(|stored| stored.deleted.is_none()), "{case}");
    }
}

#[derive(Debug, Clone, Copy)]
enum Order {
    ApprovedThenKept,
    KeptThenApproved,
    KeptThenRefused,
}

// The teammate sets a password for the new place too, and theirs is the one sealed for it.
#[tokio::test]
async fn a_teammate_s_password_for_their_move_wins_whichever_question_is_answered_first() {
    for encrypted in [false, true] {
        for order in [Order::ApprovedThenKept, Order::KeptThenApproved] {
            let case = format!("encrypted {encrypted}, {order:?}");
            let world = shop_world(encrypted).await;
            saved_offline(&world.editor, &world, connection("Mine", 5432, setting("typed"))).await;
            publish_connection(&world.owner, world.team, connection("Theirs", MOVED, setting("newer"))).await;
            world.editor.pass().await;

            if matches!(order, Order::ApprovedThenKept) {
                approve_all(&world.editor).await;
            }
            answer(&world.editor, ConflictChoice::KeepMine).await;
            everyone_catches_up(&world).await;
            everyone_has(&world, "Mine", MOVED, "newer", &case).await;
        }
    }
}

// Both rename the connection, the teammate moves it too, and the editor types a password for it, or its first one.
#[tokio::test]
async fn a_typed_password_outlives_a_question_about_the_name_and_a_move_in_any_order() {
    for encrypted in [false, true] {
        for first in [false, true] {
            for order in [Order::ApprovedThenKept, Order::KeptThenApproved, Order::KeptThenRefused] {
                let case = format!("encrypted {encrypted}, first {first}, {order:?}");
                let world = shop_world(encrypted).await;
                if first {
                    publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
                    everyone_catches_up(&world).await;
                }
                saved_offline(&world.editor, &world, connection("Mine", 5432, setting("typed"))).await;
                publish_connection(&world.owner, world.team, connection("Theirs", MOVED, untouched())).await;
                world.editor.pass().await;
                assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), 1, "{case}");

                match order {
                    Order::ApprovedThenKept => {
                        approve_all(&world.editor).await;
                        assert_eq!(held_here(&world.editor, &world).unwrap()["port"], MOVED, "{case}");
                        assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
                        answer(&world.editor, ConflictChoice::KeepMine).await;
                    }
                    Order::KeptThenApproved => {
                        answer(&world.editor, ConflictChoice::KeepMine).await;
                        assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
                        approve_all(&world.editor).await;
                    }
                    Order::KeptThenRefused => {
                        answer(&world.editor, ConflictChoice::KeepMine).await;
                        refuse_all(&world.editor).await;
                        world.editor.pass().await;
                        assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
                        continue;
                    }
                }
                everyone_catches_up(&world).await;
                everyone_has(&world, "Mine", MOVED, "typed", &case).await;
            }
        }
    }
}

// The editor's offline move sealed the old password again. The clear and the removal come in one sync.
#[tokio::test]
async fn a_password_cleared_before_a_removal_does_not_come_back_with_a_kept_move() {
    for encrypted in [false, true] {
        for (mine, value) in [(untouched(), None), (setting("own"), Some("own"))] {
            let case = format!("encrypted {encrypted}, {value:?}");
            let world = shop_world(encrypted).await;
            saved_offline(&world.editor, &world, connection("Mine", SAVED_PORT, mine)).await;
            publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
            remove(&world.owner, &world).await;
            world.editor.pass().await;

            answer(&world.editor, ConflictChoice::KeepMine).await;
            everyone_catches_up(&world).await;

            match value {
                Some(value) => everyone_has(&world, "Mine", SAVED_PORT, value, &case).await,
                None => nobody_has_a_password(&world, "Mine", &case).await,
            }
        }
    }
}

// The teammate's second removal is half sent too, so the team still has the newer password.
#[tokio::test]
async fn keep_mine_after_two_half_sent_removals_sends_the_password_the_team_still_has() {
    for encrypted in [false, true] {
        for port in [5432, SAVED_PORT] {
            let case = format!("encrypted {encrypted}, {port}");
            let world = shop_world(encrypted).await;
            half_removed(&world).await;
            publish_connection(&world.editor, world.team, connection("Mine", port, untouched())).await;
            world.owner.pass().await;
            added_back(&world, connection("Shop", 5432, setting("newer"))).await;
            half_removed(&world).await;
            world.editor.pass().await;

            answer(&world.editor, ConflictChoice::KeepMine).await;
            everyone_catches_up(&world).await;
            everyone_has(&world, "Mine", port, "newer", &case).await;
        }
    }
}

// The editor's offline move sealed the first password again. One sync brings the second with a half-sent removal, and
// the next brings the connection back at the editor's port with a third.
#[tokio::test]
async fn a_password_taken_with_a_removal_gives_way_to_the_one_the_connection_comes_back_with() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        saved_offline(&world.editor, &world, connection("Mine", SAVED_PORT, untouched())).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("second"))).await;
        half_removed(&world).await;
        world.editor.pass().await;
        world.owner.pass().await;
        added_back(&world, connection("Shop", SAVED_PORT, setting("third"))).await;
        world.editor.pass().await;

        answer(&world.editor, ConflictChoice::KeepMine).await;
        everyone_catches_up(&world).await;
        everyone_has(&world, "Mine", SAVED_PORT, "third", &format!("encrypted {encrypted}")).await;
    }
}

#[tokio::test]
async fn a_tunnel_s_password_does_not_go_up_once_a_teammate_turned_the_tunnel_off() {
    for (encrypted, removed) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("encrypted {encrypted}, removed {removed}");
        let world = shop_world(encrypted).await;
        let tunnelled = |value: &str| {
            let secrets = TeamSecrets::Edit {
                set: vec![TeamSecret {
                    kind: SecretKind::SshPassword,
                    value: SecretString::from(value.to_owned()),
                }],
                cleared: Vec::new(),
            };
            let mut copy = connection("Shop", 5432, secrets);
            copy.settings["sshConfig"] = json!({"enabled": true, "host": "bastion", "port": 22, "username": "ops",
                "authMethod": "Password"});
            copy
        };
        publish_connection(&world.owner, world.team, tunnelled("tunnel")).await;
        everyone_catches_up(&world).await;

        saved_offline(&world.editor, &world, tunnelled("typed")).await;
        let mut off = connection("Shop", 5432, untouched());
        if !removed {
            off.settings["sshConfig"] = tunnelled("typed").settings["sshConfig"].clone();
            off.settings["sshConfig"]["enabled"] = json!(false);
        }
        publish_connection(&world.owner, world.team, off).await;
        let sealed = envelope().replace("/password", "/ssh_password");
        let gone = || {
            let stored = world.server.stored(world.scope(), "secret_envelope", &sealed);
            stored.is_none_or(|stored| stored.deleted.is_some())
        };
        for _ in 0..2 {
            world.editor.pass().await;
        }
        assert!(gone(), "{case}, while the change waits");
        everyone_catches_up(&world).await;

        assert!(gone(), "{case}");
        everyone_has(&world, "Shop", 5432, "s3cret", &case).await;
    }
}

// The first removal's deletion of the password reached the team only after the editor's computer asked. Then the
// teammate added the connection back and removed it again, all between two syncs of the editor's.
#[tokio::test]
async fn keep_mine_sends_no_password_a_half_sent_first_removal_left_here() {
    for encrypted in [false, true] {
        for port in [5432, SAVED_PORT] {
            for back in [setting("newer"), untouched(), clearing()] {
                for (mine, value) in [(untouched(), None), (setting("own"), Some("own"))] {
                    let case = format!("encrypted {encrypted}, {port}, {back:?}, {value:?}");
                    let world = shop_world(encrypted).await;
                    half_removed(&world).await;
                    publish_connection(&world.editor, world.team, connection("Mine", port, mine)).await;
                    world.owner.pass().await;
                    assert!(!password_lives(&world), "{case}");
                    added_back(&world, connection("Shop", 5432, back.clone())).await;
                    remove(&world.owner, &world).await;
                    world.editor.pass().await;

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
}
