// A person back in a team they had lost, with a password or an edit the team never took (0167): it goes up as it was
// made, or it stays listed. Also when their app syncs before an owner confirms them again.

use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{RecordBody, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamLibraryControl, UnsentState};
use tablepro_sync::api::transport::RejectedCode;

use super::envelope_life::{
    clearing, envelope, everyone_catches_up, keep_mine, passwords, remove, setting, shop_world, untouched,
};
use super::team_encryption::opened_row;
use super::team_library_sealed::{
    CONNECTION, LIBRARY_CONNECTION, SECOND, World, approve_all, connection, id, publish, publish_connection, query,
    sql, unsent,
};

fn differs() -> UnsentState {
    UnsentState::Refused {
        code: "sync.team_library.item_differs".to_owned(),
    }
}

async fn states(world: &World) -> Vec<UnsentState> {
    let edits = world.editor.sync.unsent_team_edits().await.unwrap();
    edits.into_iter().map(|edit| edit.state).collect()
}

async fn leaves(world: &World) {
    world.server.set_role(world.team, world.editor.account, None);
    world.editor.pass().await;
}

// The editor typed a password for the connection at 5432 that never went up, and lost the team.
async fn left_password(world: &World) {
    world.editor.wire.cut_next_push();
    publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
    leaves(world).await;
    assert_eq!(unsent(&world.editor).await, 1);
}

fn returns(world: &World) {
    world
        .server
        .set_role(world.team, world.editor.account, Some(Role::Editor));
}

// The editor's app syncs and its person approves what came, while no owner confirmed them yet.
async fn syncs_unconfirmed(world: &World) {
    for _ in 0..2 {
        world.editor.pass().await;
        approve_all(&world.editor).await;
    }
}

async fn rotates(world: &World) {
    for _ in 0..2 {
        world.owner.pass().await;
    }
}

async fn confirmed(world: &World) {
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, world.editor.account, ShownAs::default())
        .await
        .unwrap();
}

async fn settled(world: &World) {
    for _ in 0..2 {
        everyone_catches_up(world).await;
    }
}

// A teammate without the key moves the connection, so the team's password stays sealed for the old place.
async fn moves_host(world: &World, encrypted: bool) {
    let team = ScopeName::Team(world.team).wire();
    let held = world.owner.store.as_ref().unwrap().team_blocking(&team).unwrap();
    let mut fields = held
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.kind == TeamLibraryKind::Connection && item.id == id(CONNECTION))
        .unwrap()
        .fields;
    fields["port"] = json!(7000);
    if encrypted {
        let version = world.owner.keys.team_keys(world.team).await.unwrap().version;
        let rv = opened_row(world, LIBRARY_CONNECTION, &id(CONNECTION)).await.rv.get();
        fields = world
            .seal(
                &world.owner,
                Kind::LibraryConnection,
                &id(CONNECTION),
                version.unwrap().get(),
                rv + 1,
                RecordBody::Fields(fields),
            )
            .await;
    }
    world
        .server
        .plant(world.scope(), Kind::LibraryConnection, &id(CONNECTION), fields);
}

// Sealed under a key version nobody here has.
fn password_unreadable(world: &World) {
    let mut fields = sealed_password(world).unwrap();
    fields["kv"] = json!(9);
    world
        .server
        .plant(world.scope(), Kind::SecretEnvelope, &envelope(), fields);
}

fn sealed_password(world: &World) -> Option<Value> {
    world.row("secret_envelope", &envelope()).fields
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Team {
    Same,
    Newer,
    Unreadable,
}

#[tokio::test]
async fn a_left_password_goes_up_only_over_the_one_it_replaces_and_for_the_place_it_was_typed_for() {
    for encrypted in [false, true] {
        for confirmed_first in [true, false] {
            for password in [Team::Same, Team::Newer, Team::Unreadable] {
                for moved in [false, true] {
                    let case = format!(
                        "encrypted {encrypted}, confirmed first {confirmed_first}, password {password:?}, moved {moved}"
                    );
                    let world = shop_world(encrypted).await;
                    left_password(&world).await;
                    rotates(&world).await;
                    match password {
                        Team::Same => {}
                        Team::Newer => {
                            let newer = connection("Shop", 5432, setting("newer"));
                            publish_connection(&world.owner, world.team, newer).await;
                        }
                        Team::Unreadable => password_unreadable(&world),
                    }
                    if moved {
                        moves_host(&world, encrypted).await;
                    }
                    let before = sealed_password(&world);

                    returns(&world);
                    if !confirmed_first {
                        syncs_unconfirmed(&world).await;
                        assert_eq!(unsent(&world.editor).await, 1, "{case}, unconfirmed");
                        assert_eq!(sealed_password(&world), before, "{case}, unconfirmed");
                    }
                    confirmed(&world).await;
                    settled(&world).await;

                    if password == Team::Same && !moved {
                        assert_eq!(passwords(&world.owner, &world).await, ["typed"], "{case}");
                        assert_eq!(states(&world).await, [], "{case}");
                        continue;
                    }
                    assert_eq!(sealed_password(&world), before, "{case}");
                    let listed = if password == Team::Unreadable {
                        UnsentState::Waiting
                    } else {
                        differs()
                    };
                    assert_eq!(states(&world).await, [listed], "{case}");
                }
            }
        }
    }
}

#[tokio::test]
async fn someone_back_with_a_role_that_only_reads_sends_no_left_password() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        left_password(&world).await;
        rotates(&world).await;
        let (before, sent) = (sealed_password(&world), world.editor.wire.envelopes_sent());

        world
            .server
            .set_role(world.team, world.editor.account, Some(Role::Member));
        confirmed(&world).await;
        settled(&world).await;

        assert_eq!(world.editor.wire.envelopes_sent(), sent, "encrypted {encrypted}");
        assert_eq!(sealed_password(&world), before, "encrypted {encrypted}");
        let reads = UnsentState::Refused {
            code: "sync.team_library.not_writable".to_owned(),
        };
        assert_eq!(states(&world).await, [reads], "encrypted {encrypted}");
    }
}

// The list holds one password and the library another: the team's, sealed again for the host this person moved to.
#[tokio::test]
async fn a_listed_password_leaves_the_team_s_own_to_follow_a_newer_one() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        left_password(&world).await;
        rotates(&world).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("second"))).await;
        returns(&world);
        confirmed(&world).await;
        settled(&world).await;
        assert_eq!(states(&world).await, [differs()], "encrypted {encrypted}");

        world.editor.wire.cut_next_push();
        publish_connection(&world.editor, world.team, connection("Shop", 7000, untouched())).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("third"))).await;
        settled(&world).await;

        for device in [&world.owner, &world.editor] {
            assert_eq!(passwords(device, &world).await, ["third"], "encrypted {encrypted}");
        }
        assert_eq!(states(&world).await, [differs()], "encrypted {encrypted}");
    }
}

// A rotation that is due holds every password back, so a teammate can save a newer one in between.
#[tokio::test]
async fn a_left_password_held_back_by_a_due_rotation_never_goes_over_a_newer_one() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        left_password(&world).await;
        let before = sealed_password(&world);
        returns(&world);
        // The editor still holds the key, so its own pass would end a rotation that is due only once.
        world.server.keep_rotation_due(world.team);
        syncs_unconfirmed(&world).await;
        assert_eq!(sealed_password(&world), before, "encrypted {encrypted}");

        world.server.set_rotation_due(world.team, false);
        rotates(&world).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
        confirmed(&world).await;
        settled(&world).await;

        assert_eq!(
            passwords(&world.owner, &world).await,
            ["newer"],
            "encrypted {encrypted}"
        );
        assert_eq!(states(&world).await, [differs()], "encrypted {encrypted}");
    }
}

// The newer one lands after this device's last pull, so only the server can tell.
#[tokio::test]
async fn a_left_password_loses_to_one_saved_right_before_its_push() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        left_password(&world).await;
        rotates(&world).await;
        returns(&world);
        confirmed(&world).await;
        world.editor.wire.refuse_envelopes(Some(RejectedCode::TooLarge));
        syncs_unconfirmed(&world).await;
        world.editor.wire.refuse_envelopes(None);

        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
        settled(&world).await;

        assert_eq!(
            passwords(&world.owner, &world).await,
            ["newer"],
            "encrypted {encrypted}"
        );
        assert_eq!(states(&world).await, [differs()], "encrypted {encrypted}");
    }
}

#[tokio::test]
async fn a_left_password_for_a_connection_with_none_never_goes_over_a_teammate_s_first_one() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, clearing())).await;
        everyone_catches_up(&world).await;
        left_password(&world).await;
        rotates(&world).await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;

        returns(&world);
        syncs_unconfirmed(&world).await;
        confirmed(&world).await;
        settled(&world).await;

        assert_eq!(
            passwords(&world.owner, &world).await,
            ["newer"],
            "encrypted {encrypted}"
        );
        assert_eq!(states(&world).await, [differs()], "encrypted {encrypted}");
    }
}

#[tokio::test]
async fn a_left_edit_goes_up_without_a_question_also_when_the_app_syncs_before_the_person_is_confirmed() {
    for encrypted in [false, true] {
        for confirmed_first in [true, false] {
            let case = format!("encrypted {encrypted}, confirmed first {confirmed_first}");
            let world = shop_world(encrypted).await;
            world.editor.wire.cut_next_push();
            publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 20")]).await;
            leaves(&world).await;
            rotates(&world).await;

            returns(&world);
            if !confirmed_first {
                syncs_unconfirmed(&world).await;
                assert!(world.editor.sync.conflicts().await.unwrap().is_empty(), "{case}");
            }
            confirmed(&world).await;
            settled(&world).await;

            assert!(world.editor.sync.conflicts().await.unwrap().is_empty(), "{case}");
            assert_eq!(unsent(&world.editor).await, 0, "{case}");
            assert_eq!(
                sql(&world.owner, world.team, SECOND).as_deref(),
                Some("select 20"),
                "{case}"
            );
        }
    }
}

// The save over the deletion asks first, so only the password was here. Keep Mine brings both back.
#[tokio::test]
async fn a_password_typed_for_a_connection_the_team_deleted_outlives_the_loss_with_its_edit() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        remove(&world.owner, &world).await;
        everyone_catches_up(&world).await;
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
        assert_eq!(states(&world).await, [UnsentState::Conflict], "encrypted {encrypted}");
        leaves(&world).await;
        assert_eq!(unsent(&world.editor).await, 1, "encrypted {encrypted}");
        rotates(&world).await;

        returns(&world);
        confirmed(&world).await;
        settled(&world).await;
        keep_mine(&world.editor).await;
        settled(&world).await;

        assert_eq!(
            passwords(&world.owner, &world).await,
            ["typed"],
            "encrypted {encrypted}"
        );
        assert_eq!(states(&world).await, [], "encrypted {encrypted}");
    }
}
