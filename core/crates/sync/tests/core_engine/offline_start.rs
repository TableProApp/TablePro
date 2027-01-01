// Team edits saved after the app started with no network (0054, The offline queue is on disk): kept on what the last
// pull said of the team, and judged again once the server answers.

use serde_json::{Value, json};
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{ShownAs, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMoveState, TeamItemRef, TeamLibraryControl, TeamLibraryError, TeamPublish, UnsentState,
};
use tablepro_sync::api::transport::{RejectedCode, TransportError};
use tablepro_sync_testing::service::Policies;

use super::device::Device;
use super::envelope_life::{
    SAVED_PORT, answer, clearing, envelope, everyone_catches_up, everyone_has, held_here, passwords, setting,
    shop_world, untouched,
};
use super::team_encryption::{pushes, settle, turn_on};
use super::team_library_sealed::{
    CONNECTION, FIRST, QUERY, SECOND, World, approve_all, connection, id, mover, moving, problem, publish,
    publish_connection, query, shared_world, sql, unsealed_world, unsent,
};

async fn started_offline(device: Device) -> Device {
    device.wire.set_offline(true);
    device.restarted().await
}

async fn remove_first(device: &Device, world: &World) -> TeamPublish {
    let users = TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(FIRST),
    };
    device.sync.remove_team_items(world.team, vec![users]).await.unwrap()
}

async fn save_orders(device: &Device, world: &World, sql: &str) -> Result<TeamPublish, SyncError> {
    let orders = vec![query(SECOND, "Orders", sql)];
    device
        .sync
        .publish_team_saved_queries(world.team, Vec::new(), orders)
        .await
}

fn waits_for_the_network(published: &TeamPublish) -> bool {
    published.unsent > 0 && published.problem.as_deref() == Some("sync.network")
}

// The editor started offline, then saved a query and a connection with a new password, and deleted another query.
async fn edited_offline(encrypted: bool) -> World {
    let mut world = shop_world(encrypted).await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    settle(&world).await;
    world.editor = started_offline(world.editor).await;

    let saved = [
        save_orders(&world.editor, &world, "select 20").await.unwrap(),
        publish_connection(&world.editor, world.team, connection("Shop 2", 5432, setting("typed"))).await,
        remove_first(&world.editor, &world).await,
    ];

    for published in &saved {
        assert!(waits_for_the_network(published), "encrypted {encrypted}, {published:?}");
    }
    assert_kept(&world).await;
    world
}

async fn assert_kept(world: &World) {
    assert_eq!(unsent(&world.editor).await, 3);
    assert_eq!(sql(&world.editor, world.team, SECOND).as_deref(), Some("select 20"));
    assert_eq!(sql(&world.editor, world.team, FIRST), None);
    assert_eq!(passwords(&world.editor, world).await, ["typed"]);
}

// Of a team the editor is no longer in: what they made and it never took, and nothing of the team's own.
async fn assert_only_theirs_left(world: &World, case: &str) {
    assert_eq!(unsent(&world.editor).await, 2, "{case}");
    assert_eq!(library_file(world), (0, 2, 1), "{case}");
}

// The team's items the editor's library file holds, and the edits and passwords left of it.
fn library_file(world: &World) -> (usize, usize, usize) {
    let store = world.editor.store.as_ref().unwrap();
    let team = ScopeName::Team(world.team).wire();
    let items = store.team_blocking(&team).unwrap().map_or(0, |team| team.items.len());
    let local = store.local_blocking(&team).unwrap();
    (items, local.imports.len(), local.left_passwords.len())
}

fn rows(world: &World) -> Vec<(String, u64, Option<Value>)> {
    let rows = world.server.records(world.scope()).into_iter();
    rows.map(|row| (row.record_id, row.revision, row.fields)).collect()
}

#[tokio::test]
async fn edits_saved_after_an_offline_start_go_up_once_the_server_answers() {
    for encrypted in [false, true] {
        let mut world = edited_offline(encrypted).await;
        world.editor = world.editor.restarted().await;
        assert_kept(&world).await;

        world.editor.wire.set_offline(false);
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop 2", 5432, "typed", &format!("encrypted {encrypted}")).await;
        for device in [&world.owner, &world.editor, &world.viewer] {
            assert_eq!(sql(device, world.team, SECOND).as_deref(), Some("select 20"));
            assert_eq!(sql(device, world.team, FIRST), None);
            assert_eq!(unsent(device).await, 0);
        }
    }
}

async fn takes_nothing(world: &World) -> bool {
    let statuses = world.editor.sync.team_scope_status().await.unwrap();
    statuses
        .iter()
        .find(|status| status.team == world.team)
        .unwrap()
        .pull_only
}

#[tokio::test]
async fn a_team_whose_plan_ended_takes_nothing_after_an_offline_start_until_the_server_says_it_was_renewed() {
    let mut world = shop_world(false).await;
    settle(&world).await;
    world.editor = started_offline(world.editor).await;
    assert!(!takes_nothing(&world).await, "a plan that runs");

    world.server.set_lapsed(true);
    world.editor.wire.set_offline(false);
    everyone_catches_up(&world).await;
    world.editor = started_offline(world.editor).await;
    assert!(takes_nothing(&world).await, "ended before the start");
    assert_eq!(
        world.editor.sync.team_library().await.unwrap()[0].role,
        Some(Role::Editor)
    );

    world.server.set_lapsed(false);
    world.editor.wire.set_offline(false);
    everyone_catches_up(&world).await;
    assert!(!takes_nothing(&world).await, "renewed");
    world.editor = started_offline(world.editor).await;
    assert!(!takes_nothing(&world).await, "renewed before the start");
}

#[tokio::test]
async fn a_move_into_a_team_whose_plan_ended_stays_blocked_and_no_other_begins_after_an_offline_start() {
    let world = shared_world().await;
    let (editor, queries) = mover(&world).await;
    let another = SECOND + 1;
    queries.put(
        &id(another).to_uppercase(),
        json!({"name": "Visits", "query": "select 3", "sort_order": 1}),
    );
    let into = |query| moving(LibraryPlace::Personal, LibraryPlace::Team(world.team), query);
    editor.wire.set_offline(true);
    let begun = editor.sync.move_queries(into(SECOND)).await.unwrap();
    world.server.set_lapsed(true);
    editor.wire.set_offline(false);
    editor.pass().await;
    let editor = started_offline(editor).await;

    let shown = editor.sync.query_moves().await.unwrap();
    let refused = editor.sync.move_queries(into(another)).await;

    let code = TeamLibraryError::PullOnly.code().to_owned();
    assert_eq!((begun.moved, begun.waiting), (0, 1));
    assert_eq!(shown[0].state, QueryMoveState::Blocked { code: code.clone() });
    assert_eq!(refused.unwrap_err().code(), code);
    assert!(queries.get(&id(another).to_uppercase()).is_some());
    assert_eq!(sql(&editor, world.team, another), None);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Refusal {
    Viewer,
    Removed,
    Lapsed,
}

fn refuse(world: &World, refusal: Refusal) {
    let (server, editor) = (&world.server, world.editor.account);
    match refusal {
        Refusal::Viewer => server.set_role(world.team, editor, Some(Role::Member)),
        Refusal::Removed => server.set_role(world.team, editor, None),
        Refusal::Lapsed => server.set_lapsed(true),
    }
}

async fn assert_told(world: &World, refusal: Refusal, case: &str) {
    let statuses = world.editor.sync.team_scope_status().await.unwrap();
    let status = statuses.iter().find(|status| status.team == world.team);
    match refusal {
        Refusal::Viewer => {
            let status = status.unwrap();
            assert!(status.write_forbidden, "{case}");
            assert_eq!(
                status.problem.as_deref(),
                Some("sync.team_library.not_writable"),
                "{case}"
            );
        }
        Refusal::Removed => assert!(status.is_none(), "{case}"),
        Refusal::Lapsed => assert!(status.unwrap().pull_only, "{case}"),
    }
}

#[tokio::test]
async fn what_the_server_refuses_once_it_answers_stays_here_and_reaches_no_teammate() {
    for encrypted in [false, true] {
        for refusal in [Refusal::Viewer, Refusal::Removed, Refusal::Lapsed] {
            let case = format!("encrypted {encrypted}, {refusal:?}");
            let world = edited_offline(encrypted).await;
            let (before, pushed) = (rows(&world), pushes(&world.editor, &world));
            refuse(&world, refusal);

            world.editor.wire.set_offline(false);
            for _ in 0..2 {
                world.editor.try_pass().await.ok();
            }

            assert_told(&world, refusal, &case).await;
            assert_eq!(rows(&world), before, "{case}");
            assert_eq!(pushes(&world.editor, &world), pushed, "{case}");
            if refusal == Refusal::Removed {
                assert_only_theirs_left(&world, &case).await;
            } else {
                assert_kept(&world).await;
            }
            let edits = world.editor.sync.unsent_team_edits().await.unwrap();
            let refused = edits
                .iter()
                .all(|edit| matches!(edit.state, UnsentState::Refused { .. }));
            assert_eq!(refused, refusal == Refusal::Removed, "{case}, {edits:?}");
        }
    }
}

#[tokio::test]
async fn a_team_encrypted_meanwhile_takes_the_edits_sealed() {
    let world = edited_offline(false).await;
    turn_on(&world).await;
    let (owner, viewer) = (&world.owner, &world.viewer);
    for device in [owner, viewer, owner] {
        device.pass().await;
    }

    world.editor.wire.set_offline(false);
    everyone_catches_up(&world).await;

    assert_eq!(world.server.library(world.team), Some(LibraryState::Sealed));
    world.assert_sealed();
    everyone_has(&world, "Shop 2", 5432, "typed", "encrypted meanwhile").await;
    assert_eq!(sql(owner, world.team, SECOND).as_deref(), Some("select 20"));
    assert_eq!(unsent(&world.editor).await, 0);
}

#[tokio::test]
async fn a_teammate_s_edit_of_the_same_query_meanwhile_is_asked_about() {
    for encrypted in [false, true] {
        let world = edited_offline(encrypted).await;
        publish(
            &world.owner,
            world.team,
            vec![query(FIRST, "Users", "select 1"), query(SECOND, "Orders", "select 200")],
        )
        .await;

        world.editor.wire.set_offline(false);
        world.editor.pass().await;

        assert_eq!(world.editor.sync.conflicts().await.unwrap().len(), 1);
        assert_eq!(sql(&world.owner, world.team, SECOND).as_deref(), Some("select 200"));
        answer(&world.editor, ConflictChoice::KeepMine).await;
        everyone_catches_up(&world).await;
        assert_eq!(sql(&world.owner, world.team, SECOND).as_deref(), Some("select 20"));
    }
}

#[tokio::test]
async fn an_offline_start_keeps_no_edit_the_last_pull_did_not_allow() {
    let mut world = shop_world(true).await;
    world.viewer = started_offline(world.viewer).await;
    let viewer = save_orders(&world.viewer, &world, "select 20").await.unwrap_err();
    let newcomer = Device::with_team_library(&world.server, world.owner.account, "dev_new", world.dir.path()).await;
    newcomer.wire.set_offline(true);
    let never_pulled = save_orders(&newcomer, &world, "select 20").await.unwrap_err();

    assert_eq!(viewer.code(), "sync.team_library.not_writable");
    assert_eq!(never_pulled.code(), "sync.network");
    assert_eq!(sql(&world.viewer, world.team, SECOND).as_deref(), Some("select 2"));
    assert_eq!((unsent(&world.viewer).await, unsent(&newcomer).await), (0, 0));
}

#[tokio::test]
async fn a_password_alone_that_the_server_no_longer_takes_is_listed_until_it_goes_up() {
    for encrypted in [false, true] {
        for cleared in [false, true] {
            for refusal in [Refusal::Viewer, Refusal::Removed, Refusal::Lapsed] {
                let case = format!("encrypted {encrypted}, cleared {cleared}, {refusal:?}");
                let mut world = shop_world(encrypted).await;
                world.editor = started_offline(world.editor).await;
                let secrets = if cleared { clearing() } else { setting("typed") };
                let saved = publish_connection(&world.editor, world.team, connection("Shop", 5432, secrets)).await;
                assert_eq!((saved.edits, saved.unsent), (1, 1), "{case}");
                let mine = if cleared { vec![] } else { vec!["typed"] };
                let before = rows(&world);
                refuse(&world, refusal);

                world.editor.wire.set_offline(false);
                for _ in 0..2 {
                    world.editor.try_pass().await.ok();
                }

                assert_told(&world, refusal, &case).await;
                assert_eq!(rows(&world), before, "{case}");
                let edits = world.editor.sync.unsent_team_edits().await.unwrap();
                // Clearing the team's password is a deletion, which goes with the team.
                let gone = cleared && refusal == Refusal::Removed;
                assert_eq!(edits.len(), usize::from(!gone), "{case}, {edits:?}");
                for edit in &edits {
                    assert_eq!(
                        (&edit.item.id, edit.name.as_deref()),
                        (&id(CONNECTION), Some("Shop")),
                        "{case}"
                    );
                    let refused = matches!(edit.state, UnsentState::Refused { .. });
                    assert_eq!(refused, refusal == Refusal::Removed, "{case}, {edits:?}");
                }

                world.server.set_lapsed(false);
                world
                    .server
                    .set_role(world.team, world.editor.account, Some(Role::Editor));
                world.server.set_rotation_due(world.team, false);
                if !gone {
                    // Back after a removal the connection is new here. Its password stays listed until it's approved.
                    if refusal == Refusal::Removed {
                        world.editor.pass().await;
                        assert_eq!(unsent(&world.editor).await, 1, "{case}");
                        approve_all(&world.editor).await;
                    }
                    everyone_catches_up(&world).await;
                    let left = world.editor.sync.unsent_team_edits().await.unwrap();
                    assert_eq!(passwords(&world.owner, &world).await, mine, "{case}, {left:?}");
                    assert_eq!(unsent(&world.editor).await, 0, "{case}");
                }
            }
        }
    }
}

// A viewer saved none, whatever happens to the team's.
#[tokio::test]
async fn a_viewer_has_no_unsent_password_of_a_teammate_s_change_or_of_a_policy() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        let clean = async |step: &str| {
            world.viewer.pass().await;
            assert_eq!(unsent(&world.viewer).await, 0, "encrypted {encrypted}, {step}");
            assert_eq!(
                problem(&world.viewer, world.team).await,
                None,
                "encrypted {encrypted}, {step}"
            );
        };
        publish_connection(&world.owner, world.team, connection("Shop", 7000, setting("typed"))).await;
        clean("a move to review").await;
        world.server.set_policies(passwords_off());
        clean("passwords off").await;
        clean("the pass after").await;
        world.server.set_policies(Policies::default());
        clean("passwords on again").await;

        world.server.set_role(world.team, world.viewer.account, None);
        world.viewer.pass().await;
        assert!(held_here(&world.viewer, &world).is_none(), "encrypted {encrypted}");
    }
}

fn passwords_off() -> Policies {
    Policies {
        password_sync: false,
        ..Policies::default()
    }
}

// The editor moved the connection and named no password, so the teammate's new one is sealed again for the new place.
#[tokio::test]
async fn a_teammate_s_password_sealed_again_for_a_move_is_no_unsent_password() {
    for encrypted in [false, true] {
        for off in [false, true] {
            let case = format!("encrypted {encrypted}, passwords off {off}");
            let world = shop_world(encrypted).await;
            world.editor.wire.cut_next_push();
            publish_connection(&world.editor, world.team, connection("Shop", SAVED_PORT, untouched())).await;
            publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
            world.editor.wire.refuse_envelopes(Some(RejectedCode::TooLarge));
            world.editor.pass().await;
            assert_eq!(passwords(&world.editor, &world).await, ["newer"], "{case}");
            assert_eq!(unsent(&world.editor).await, 0, "{case}");

            if off {
                world.server.set_policies(passwords_off());
                world.editor.pass().await;
                assert_eq!(unsent(&world.editor).await, 0, "{case}");
            }
            refuse(&world, Refusal::Removed);
            world.editor.pass().await;
            assert!(held_here(&world.editor, &world).is_none(), "{case}");
        }
    }
}

#[tokio::test]
async fn a_password_typed_over_a_refused_one_is_not_refused_yet() {
    for encrypted in [false, true] {
        let world = shop_world(encrypted).await;
        let state = async || world.editor.sync.unsent_team_edits().await.unwrap().remove(0).state;
        world.editor.wire.refuse_envelopes(Some(RejectedCode::TooLarge));
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
        let code = RejectedCode::TooLarge.as_str().to_owned();
        assert_eq!(state().await, UnsentState::Refused { code }, "encrypted {encrypted}");

        world.editor.wire.set_offline(true);
        publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("again"))).await;
        assert_eq!(state().await, UnsentState::Pending, "encrypted {encrypted}");

        world.editor.wire.refuse_envelopes(None);
        world.editor.wire.set_offline(false);
        everyone_catches_up(&world).await;
        everyone_has(&world, "Shop", 5432, "again", &format!("encrypted {encrypted}")).await;
    }
}

#[tokio::test]
async fn a_password_typed_over_one_a_policy_took_is_listed_and_outlives_a_removal() {
    for encrypted in [false, true] {
        for typed_first in [false, true] {
            let case = format!("encrypted {encrypted}, typed first {typed_first}");
            let world = shop_world(encrypted).await;
            if !typed_first {
                world.server.set_policies(passwords_off());
                world.editor.pass().await;
                assert_eq!(unsent(&world.editor).await, 0, "{case}");
                world.server.set_policies(Policies::default());
                world.editor.wire.refuse_envelopes(Some(RejectedCode::TooLarge));
                world.editor.pass().await;
                assert_eq!(unsent(&world.editor).await, 0, "{case}");
            }
            world.editor.wire.cut_next_push();
            publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
            if typed_first {
                world.server.set_policies(passwords_off());
                world.editor.pass().await;
            }
            assert_eq!(unsent(&world.editor).await, 1, "{case}");

            refuse(&world, Refusal::Removed);
            world.editor.pass().await;

            assert_eq!(unsent(&world.editor).await, 1, "{case}");
            assert_eq!(library_file(&world), (0, 0, 1), "{case}");
        }
    }
}

// The second save finds the password sealed as it would seal it, and seals no other.
#[tokio::test]
async fn a_waiting_password_saved_again_stays_listed_and_outlives_a_removal() {
    for encrypted in [false, true] {
        for policy in [false, true] {
            let case = format!("encrypted {encrypted}, policy {policy}");
            let world = shop_world(encrypted).await;
            world.editor.wire.refuse_envelopes(Some(RejectedCode::TooLarge));
            for _ in 0..2 {
                publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
            }
            if policy {
                world.server.set_policies(passwords_off());
            } else {
                publish_connection(&world.owner, world.team, connection("Shop", 5432, setting("newer"))).await;
            }
            world.editor.pass().await;
            assert_eq!(passwords(&world.editor, &world).await, ["typed"], "{case}");
            assert_eq!(unsent(&world.editor).await, 1, "{case}");

            refuse(&world, Refusal::Removed);
            world.editor.pass().await;

            assert_eq!(unsent(&world.editor).await, 1, "{case}");
            assert_eq!(library_file(&world), (0, 0, 1), "{case}");
        }
    }
}

// The removal changed the key, which leaves the team's envelopes as they were. A teammate who saves the password again
// seals it anew, and this device can't tell whether it is still the one the person replaced.
#[tokio::test]
async fn a_password_left_goes_up_after_a_key_change_only_over_the_one_it_replaces() {
    for encrypted in [false, true] {
        for saved in [None, Some("s3cret"), Some("newer")] {
            let case = format!("encrypted {encrypted}, saved {saved:?}");
            let world = shop_world(encrypted).await;
            let (owner, editor) = (&world.owner, &world.editor);
            editor.wire.cut_next_push();
            publish_connection(editor, world.team, connection("Shop", 5432, setting("typed"))).await;
            refuse(&world, Refusal::Removed);
            editor.pass().await;
            assert_eq!(library_file(&world), (0, 0, 1), "{case}");

            let sealed = world.row("secret_envelope", &envelope()).fields;
            for _ in 0..2 {
                owner.pass().await;
            }
            let version = owner.keys.team_keys(world.team).await.unwrap().version;
            assert_eq!(version.map(|version| version.get()), Some(2), "{case}");
            assert_eq!(world.row("secret_envelope", &envelope()).fields, sealed, "{case}");
            if let Some(value) = saved {
                publish_connection(owner, world.team, connection("Shop", 5432, setting(value))).await;
            }
            world.server.set_role(world.team, editor.account, Some(Role::Editor));
            owner.pass().await;
            owner
                .keys
                .confirm_member(world.team, editor.account, ShownAs::default())
                .await
                .unwrap();
            for _ in 0..2 {
                everyone_catches_up(&world).await;
            }

            let Some(value) = saved else {
                assert_eq!(passwords(owner, &world).await, ["typed"], "{case}");
                assert_eq!(unsent(editor).await, 0, "{case}");
                continue;
            };
            assert_eq!(passwords(owner, &world).await, [value], "{case}");
            let edits = editor.sync.unsent_team_edits().await.unwrap();
            let refused = UnsentState::Refused {
                code: "sync.team_library.item_differs".to_owned(),
            };
            let states: Vec<&UnsentState> = edits.iter().map(|edit| &edit.state).collect();
            assert_eq!(states, [&refused], "{case}");

            publish_connection(editor, world.team, connection("Shop", 5432, setting("again"))).await;
            everyone_catches_up(&world).await;
            assert_eq!(passwords(owner, &world).await, ["again"], "{case}");
            assert_eq!(unsent(editor).await, 0, "{case}");
        }
    }
}

#[tokio::test]
async fn a_password_discarded_after_a_removal_takes_the_team_with_it() {
    let world = shop_world(true).await;
    world.editor.wire.cut_next_push();
    publish_connection(&world.editor, world.team, connection("Shop", 5432, setting("typed"))).await;
    refuse(&world, Refusal::Removed);
    world.editor.pass().await;
    assert_eq!(unsent(&world.editor).await, 1);

    world.editor.sync.discard_team_edits(Some(world.team)).await.unwrap();
    world.editor.pass().await;

    assert_eq!(unsent(&world.editor).await, 0);
    assert_eq!(library_file(&world), (0, 0, 0));
}

#[tokio::test]
async fn a_team_that_removed_the_person_takes_no_new_edit_after_an_offline_start() {
    for encrypted in [false, true] {
        let mut world = edited_offline(encrypted).await;
        refuse(&world, Refusal::Removed);
        world.editor.wire.set_offline(false);
        world.editor.pass().await;
        world.editor = started_offline(world.editor).await;

        let refused = save_orders(&world.editor, &world, "select 21").await.unwrap_err();

        // Nothing here names the team any more, so it reads as one never pulled.
        assert_eq!(refused.code(), "sync.network", "encrypted {encrypted}");
        assert_only_theirs_left(&world, &format!("encrypted {encrypted}")).await;
        assert!(world.editor.sync.team_library().await.unwrap().is_empty());
        let edits = world.editor.sync.unsent_team_edits().await.unwrap();
        let refused = |state: &UnsentState| matches!(state, UnsentState::Refused { .. });
        assert!(edits.iter().all(|edit| refused(&edit.state)), "{edits:?}");
    }
}

#[tokio::test]
async fn a_server_that_answers_only_with_a_failure_keeps_the_edit_too() {
    let busy = TransportError::RateLimited { retry_after_ms: None };
    let down = TransportError::Server {
        status: 502,
        code: "bad_gateway".to_owned(),
        retry_after_ms: None,
    };
    for error in [busy, down] {
        let mut world = shop_world(true).await;
        world.editor = world.editor.restarted().await;
        for _ in 0..2 {
            world.server.fail_next(error.clone());
        }

        let saved = save_orders(&world.editor, &world, "select 20").await.unwrap();

        assert_eq!((saved.unsent, saved.problem.as_deref()), (1, Some(error.code())));
        everyone_catches_up(&world).await;
        assert_eq!(sql(&world.owner, world.team, SECOND).as_deref(), Some("select 20"));
    }
}

// The last pull speaks only for a server that did not answer.
#[tokio::test]
async fn a_refusal_at_the_start_is_told_and_keeps_nothing() {
    let mut world = shop_world(true).await;
    world.editor = world.editor.restarted().await;
    world.server.fail_next(TransportError::SeatRequired);

    let refused = save_orders(&world.editor, &world, "select 20").await.unwrap_err();

    assert_eq!(refused, SyncError::Transport(TransportError::SeatRequired));
    assert_eq!(sql(&world.editor, world.team, SECOND).as_deref(), Some("select 2"));
}

#[tokio::test]
async fn the_first_item_of_a_library_waits_for_encryption_and_never_goes_up_in_the_clear() {
    let mut world = unsealed_world().await;
    world.server.set_sealed_library(true);
    world.server.set_library(world.team, Some(LibraryState::Off));
    world.editor = started_offline(world.editor).await;
    let saved = save_orders(&world.editor, &world, "select 20").await.unwrap();
    assert!(waits_for_the_network(&saved), "{saved:?}");

    world.editor.wire.set_offline(false);
    world.editor.pass().await;
    assert!(world.server.stored(world.scope(), QUERY, &id(SECOND)).is_none());
    assert_eq!(unsent(&world.editor).await, 1);
    let told = problem(&world.editor, world.team).await;
    assert_eq!(told.as_deref(), Some("sync.team_library.encryption_off"));

    world.server.set_step_up(&world.owner.row, true);
    world.owner.pass().await;
    turn_on(&world).await;
    everyone_catches_up(&world).await;

    world.assert_sealed();
    assert_eq!(sql(&world.owner, world.team, SECOND).as_deref(), Some("select 20"));
}
