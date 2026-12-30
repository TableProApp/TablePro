// A save of a team's query that is no longer in the team: another device moved it, or someone deleted it, while an editor
// here still had it open (0157, Editing in place).

use std::path::Path;
use std::sync::Arc;

use tablepro_records::Kind;
use tablepro_storage::SavedQueryWrite;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::RecordKey;
use tablepro_sync::api::team_library::{LibraryPlace, TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery};
use tablepro_sync_testing::FakeServer;

use crate::moves::{
    MINE, QUERY, carry_pushes, mine, moving, other_team, ours, personal_query, plant, revenue, run, save as save_mine,
    sql_in, with_sql,
};
use crate::support::{Mac, item, lower, owner, resolve, scope, team, uuid};
use crate::two_devices::{passes, texts, theirs, two_teams};

fn opened() -> TeamQuery {
    with_sql("select 1", "Revenue")
}

async fn save_as(mac: &Mac, opened: Option<TeamQuery>, edited: TeamQuery) -> Result<TeamPublish, SyncError> {
    mac.device
        .sync
        .save_team_queries(team(), Vec::new(), vec![TeamEdit { opened, edited }])
        .await
}

async fn save(mac: &Mac) -> Result<TeamPublish, SyncError> {
    save_as(mac, Some(opened()), with_sql("select 'edited'", "Revenue")).await
}

async fn two_macs(server: &Arc<FakeServer>, dir: &Path) -> (Mac, Mac) {
    plant(server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let mac = Mac::new(server, "dev_mac", dir).await;
    let mini = Mac::new(server, "dev_mini", dir).await;
    passes(&[&mac, &mini]).await;
    (mac, mini)
}

fn in_team(server: &FakeServer) -> Vec<String> {
    let mut sqls: Vec<String> = server
        .records(owner())
        .into_iter()
        .filter(|record| record.deleted.is_none())
        .filter_map(|record| record.fields?["query"].as_str().map(str::to_owned))
        .collect();
    sqls.sort();
    sqls
}

async fn asked(mac: &Mac) -> usize {
    mac.device.sync.conflicts().await.unwrap().len()
}

fn key() -> RecordKey {
    RecordKey::new(scope(), Kind::LibraryQuery, lower(3))
}

#[tokio::test]
async fn a_save_of_a_query_another_device_moved_is_refused() {
    for place in [MINE, theirs()] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = two_macs(&server, dir.path()).await;
        run(&mini, moving(ours(), place, &[(QUERY, 3)])).await;
        passes(&[&mini]).await;

        let saved = save(&mac).await;
        passes(&[&mac, &mini]).await;

        assert_eq!(saved.unwrap_err().code(), "sync.team_library.item_gone");
        assert_eq!(in_team(&server), Vec::<String>::new());
        assert_eq!(texts(&mac).await, ["select 1"]);
        assert_eq!(asked(&mac).await, 0);
    }
}

// Saved while the network took nothing, so the refusal has nobody to tell: the person is asked, as for any edit against a
// deletion, and their text never goes back under the id the moved query has.
async fn moved_under_an_unsent_save(server: &Arc<FakeServer>, dir: &Path, place: LibraryPlace) -> (Mac, Mac) {
    let (mac, mini) = two_macs(server, dir).await;
    carry_pushes(&mac, 0);
    save(&mac).await.unwrap();
    run(&mini, moving(ours(), place, &[(QUERY, 3)])).await;
    passes(&[&mini]).await;
    carry_pushes(&mac, usize::MAX);
    passes(&[&mac, &mini]).await;
    assert_eq!(asked(&mac).await, 1);
    assert_eq!(in_team(server), Vec::<String>::new());
    (mac, mini)
}

#[tokio::test]
async fn a_save_sent_after_the_query_moved_is_kept_under_a_new_id() {
    for place in [MINE, theirs()] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_under_an_unsent_save(&server, dir.path(), place).await;

        resolve(&mac, key(), ConflictChoice::KeepMine).await;
        passes(&[&mac, &mini]).await;

        assert_eq!(in_team(&server), ["select 'edited'"]);
        assert_eq!(sql_in(&server, team(), 3), None);
        for device in [&mac, &mini] {
            let mut left = texts(device).await;
            left.sort();
            assert_eq!(left, ["select 'edited'", "select 1"]);
        }
        assert_eq!(asked(&mac).await, 0);
    }
}

#[tokio::test]
async fn a_save_sent_after_the_query_moved_can_be_dropped_by_the_person() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = moved_under_an_unsent_save(&server, dir.path(), MINE).await;

    resolve(&mac, key(), ConflictChoice::KeepTheirs).await;
    passes(&[&mac]).await;

    assert_eq!(texts(&mac).await, ["select 1"]);
    assert_eq!(asked(&mac).await, 0);
}

// Nothing else has the id, so an edit against a deletion asks, sent at once or later (0051, Conflict rules).
#[tokio::test]
async fn a_save_of_a_query_a_teammate_deleted_asks() {
    for offline in [false, true] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, _) = two_macs(&server, dir.path()).await;
        if offline {
            carry_pushes(&mac, 0);
            save(&mac).await.unwrap();
        }
        server.delete_as_user(owner(), "library_query", &lower(3));
        carry_pushes(&mac, usize::MAX);
        if !offline {
            assert_eq!(save(&mac).await.unwrap().conflicts, 1);
        }
        passes(&[&mac]).await;
        let before = (asked(&mac).await, sql_in(&server, team(), 3));

        resolve(&mac, key(), ConflictChoice::KeepMine).await;
        passes(&[&mac]).await;

        assert_eq!(before, (1, None), "offline: {offline}");
        assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'edited'"));
    }
}

#[tokio::test]
async fn a_new_place_in_the_list_does_not_ask_about_a_deleted_query() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = two_macs(&server, dir.path()).await;
    server.delete_as_user(owner(), "library_query", &lower(3));

    let moved_down = TeamQuery {
        sort_order: 4,
        ..opened()
    };
    let saved = save_as(&mac, Some(opened()), moved_down).await;

    assert_eq!(saved.unwrap_err().code(), "sync.team_library.item_gone");
    assert_eq!((asked(&mac).await, sql_in(&server, team(), 3)), (0, None));
}

#[tokio::test]
async fn a_save_does_not_take_back_a_deletion_made_here_that_is_not_sent_yet() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = two_macs(&server, dir.path()).await;
    carry_pushes(&mac, 0);
    mac.device
        .sync
        .remove_team_items(team(), vec![item(QUERY, lower(3))])
        .await
        .unwrap();

    let saved = save(&mac).await;
    carry_pushes(&mac, usize::MAX);
    passes(&[&mac]).await;

    assert_eq!(saved.unwrap_err().code(), "sync.team_library.item_gone");
    assert_eq!(sql_in(&server, team(), 3), None);
}

#[tokio::test]
async fn a_save_does_not_take_back_a_move_made_here() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = two_macs(&server, dir.path()).await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac]).await;

    let saved = save(&mac).await;
    passes(&[&mac]).await;

    assert_eq!(saved.unwrap_err().code(), "sync.team_library.item_gone");
    assert_eq!(
        (texts(&mac).await, sql_in(&server, team(), 3)),
        (vec!["select 1".to_owned()], None)
    );
}

#[tokio::test]
async fn a_text_saved_as_a_new_query_goes_up_beside_the_one_that_moved() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = two_macs(&server, dir.path()).await;
    run(&mini, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mini]).await;
    save(&mac).await.unwrap_err();

    let as_new = TeamQuery {
        id: uuid(9),
        ..with_sql("select 'edited'", "Revenue")
    };
    save_as(&mac, None, as_new).await.unwrap();

    assert_eq!(sql_in(&server, team(), 9).as_deref(), Some("select 'edited'"));
    assert_eq!(mine(&mac).await.len(), 1);
}

async fn publish_all(mac: &Mac, queries: Vec<TeamQuery>) {
    mac.device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), queries)
        .await
        .unwrap();
}

async fn publisher(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    save_mine(&mac, vec![], vec![personal_query(3, "Revenue", "select 1", None)]).await;
    publish_all(&mac, vec![opened()]).await;
    mac
}

// This device publishes the query, so My Queries and the team have it under one id by design.
#[tokio::test]
async fn an_edit_of_a_published_query_a_teammate_deleted_asks_and_keeps_its_id() {
    for offline in [false, true] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let mac = publisher(&server, dir.path()).await;
        if offline {
            carry_pushes(&mac, 0);
            save(&mac).await.unwrap();
        }
        server.delete_as_user(owner(), "library_query", &lower(3));
        carry_pushes(&mac, usize::MAX);
        if !offline {
            assert_eq!(save(&mac).await.unwrap().conflicts, 1);
        }
        passes(&[&mac]).await;

        resolve(&mac, key(), ConflictChoice::KeepMine).await;
        passes(&[&mac]).await;

        assert_eq!(in_team(&server), ["select 'edited'"], "offline: {offline}");
        assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'edited'"));
    }
}

#[tokio::test]
async fn a_save_of_a_query_that_moved_out_and_back_goes_up() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = two_macs(&server, dir.path()).await;
    run(&mini, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mini, &mac]).await;
    run(&mini, moving(MINE, ours(), &[(QUERY, 3)])).await;
    passes(&[&mini]).await;

    let saved = save(&mac).await.unwrap();
    passes(&[&mini]).await;

    assert_eq!((saved.edits, saved.conflicts, saved.unsent), (1, 0, 0));
    assert_eq!(in_team(&server), ["select 'edited'"]);
    assert_eq!(texts(&mac).await, ["select 'edited'"]);
    assert_eq!(texts(&mini).await, ["select 'edited'"]);
}

// Nothing in My Queries stands for the text that was kept, so a publish of everything must not take it for removed.
#[tokio::test]
async fn a_publish_leaves_a_kept_query_that_my_queries_no_longer_has() {
    let mut left = Vec::new();
    for offline in [false, true] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let mac = publisher(&server, dir.path()).await;
        let gone = SavedQueryWrite {
            removed_queries: vec![uuid(3)],
            ..SavedQueryWrite::default()
        };
        mac.saved.saved_queries().write(&gone).await.unwrap();
        if offline {
            carry_pushes(&mac, 0);
            save(&mac).await.unwrap();
        }
        server.delete_as_user(owner(), "library_query", &lower(3));
        carry_pushes(&mac, usize::MAX);
        if !offline {
            assert_eq!(save(&mac).await.unwrap().conflicts, 1);
        }
        passes(&[&mac]).await;
        resolve(&mac, key(), ConflictChoice::KeepMine).await;
        passes(&[&mac]).await;
        let kept = in_team(&server);

        publish_all(&mac, Vec::new()).await;
        passes(&[&mac]).await;

        assert_eq!(kept, ["select 'edited'"], "offline: {offline}");
        left.push(in_team(&server));
    }
    assert_eq!(left, [["select 'edited'"], ["select 'edited'"]]);
}

#[tokio::test]
async fn a_save_of_a_published_query_another_device_moved_to_another_team_is_refused() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = publisher(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    passes(&[&mini]).await;
    run(&mini, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    passes(&[&mini]).await;

    let saved = save(&mac).await;
    passes(&[&mac]).await;

    assert_eq!(saved.unwrap_err().code(), "sync.team_library.item_gone");
    assert_eq!((asked(&mac).await, in_team(&server)), (0, Vec::new()));
}

#[tokio::test]
async fn a_published_query_that_moved_to_another_team_is_kept_under_a_new_id() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = publisher(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    passes(&[&mini]).await;
    carry_pushes(&mac, 0);
    save(&mac).await.unwrap();
    run(&mini, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    passes(&[&mini]).await;
    carry_pushes(&mac, usize::MAX);
    passes(&[&mac]).await;

    resolve(&mac, key(), ConflictChoice::KeepMine).await;
    passes(&[&mac]).await;

    assert_eq!(in_team(&server), ["select 'edited'"]);
    assert_eq!(sql_in(&server, team(), 3), None);
    assert_eq!(sql_in(&server, other_team(), 3).as_deref(), Some("select 1"));
}
