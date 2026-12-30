// Team edits saved after the app started with no network (0054, The offline queue is on disk): kept on what the last
// pull said of the team, and judged again once the server answers.

use serde_json::Value;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::team_library::{TeamItemRef, TeamLibraryControl, TeamPublish, UnsentState};
use tablepro_sync::api::transport::TransportError;

use super::device::Device;
use super::envelope_life::{answer, everyone_catches_up, everyone_has, passwords, setting, shop_world};
use super::team_encryption::{pushes, settle, turn_on};
use super::team_library_sealed::{
    FIRST, QUERY, SECOND, World, connection, id, publish, publish_connection, query, sql, unsealed_world, unsent,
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Refusal {
    Viewer,
    Removed,
    Lapsed,
}

#[tokio::test]
async fn what_the_server_refuses_once_it_answers_stays_here_and_reaches_no_teammate() {
    for encrypted in [false, true] {
        for refusal in [Refusal::Viewer, Refusal::Removed, Refusal::Lapsed] {
            let case = format!("encrypted {encrypted}, {refusal:?}");
            let world = edited_offline(encrypted).await;
            let (before, pushed) = (rows(&world), pushes(&world.editor, &world));
            match refusal {
                Refusal::Viewer => world
                    .server
                    .set_role(world.team, world.editor.account, Some(Role::Member)),
                Refusal::Removed => world.server.set_role(world.team, world.editor.account, None),
                Refusal::Lapsed => world.server.set_lapsed(true),
            }

            world.editor.wire.set_offline(false);
            for _ in 0..2 {
                world.editor.try_pass().await.ok();
            }

            assert_eq!(rows(&world), before, "{case}");
            assert_eq!(pushes(&world.editor, &world), pushed, "{case}");
            assert_kept(&world).await;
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

    world.server.set_step_up(&world.owner.row, true);
    world.owner.pass().await;
    turn_on(&world).await;
    everyone_catches_up(&world).await;

    world.assert_sealed();
    assert_eq!(sql(&world.owner, world.team, SECOND).as_deref(), Some("select 20"));
}
