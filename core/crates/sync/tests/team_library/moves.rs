// A move of saved queries and folders between My Queries and the teams (0157): one id, two scopes, and a copy that is
// lost at no step.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use serde_json::json;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{SavedQueryFolder, SavedQueryWrite, TeamLibraryItem, TeamLibraryKind, TeamLibraryMove};
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::Standing;
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryCopy, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveSeen, QueryMoveState, QueryMoveStatus,
    QueryMoved, TeamEdit, TeamItemRef, TeamLibraryControl, TeamPublish, TeamQuery,
};
use tablepro_sync::api::transport::TransportError;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use crate::harness::account;
use crate::support::{Mac, folder, item, lower, owner, query, scope, server_fields, team, team_server, uuid};

pub const FOLDER: TeamLibraryKind = TeamLibraryKind::Folder;
pub const QUERY: TeamLibraryKind = TeamLibraryKind::Query;
pub const MINE: LibraryPlace = LibraryPlace::Personal;

pub fn carry_pushes(mac: &Mac, count: usize) {
    mac.device.wire.pushes_left.store(count, Ordering::SeqCst);
}

pub fn ours() -> LibraryPlace {
    LibraryPlace::Team(team())
}

pub fn other_team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00BB))
}

pub fn personal_query(n: u128, name: &str, sql: &str, folder: Option<u128>) -> SavedQuery {
    SavedQuery {
        id: uuid(n),
        name: name.to_owned(),
        query: sql.to_owned(),
        connection_id: None,
        connection_name: String::new(),
        keyword: None,
        folder_id: folder.map(uuid),
        order: 0,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    }
}

pub fn personal_folder(n: u128, name: &str, parent: Option<u128>) -> SavedQueryFolder {
    SavedQueryFolder {
        id: uuid(n),
        connection_id: None,
        name: name.to_owned(),
        parent_id: parent.map(uuid),
        order: 0,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    }
}

pub async fn save(mac: &Mac, folders: Vec<SavedQueryFolder>, queries: Vec<SavedQuery>) {
    let write = SavedQueryWrite {
        queries,
        folders,
        ..SavedQueryWrite::default()
    };
    mac.saved.saved_queries().write(&write).await.unwrap();
}

// My Queries as name and text, folders first.
pub async fn mine(mac: &Mac) -> Vec<(String, String)> {
    let held = mac.saved.saved_queries().contents().await.unwrap();
    let mut out: Vec<(String, String)> = held
        .folders
        .into_iter()
        .map(|folder| (folder.name, String::new()))
        .collect();
    out.sort();
    let mut queries: Vec<(String, String)> = held
        .queries
        .into_iter()
        .map(|query| (query.name, query.query))
        .collect();
    queries.sort();
    out.extend(queries);
    out
}

pub fn moving(from: LibraryPlace, to: LibraryPlace, items: &[(TeamLibraryKind, u128)]) -> QueryMove {
    QueryMove {
        from,
        to,
        folder: None,
        items: items.iter().map(|(kind, n)| item(*kind, lower(*n))).collect(),
    }
}

pub async fn run(mac: &Mac, request: QueryMove) -> QueryMoved {
    mac.device.sync.move_queries(request).await.unwrap()
}

pub async fn moves(mac: &Mac) -> Vec<QueryMoveStatus> {
    mac.device.sync.query_moves().await.unwrap()
}

pub fn rows(mac: &Mac) -> Vec<TeamLibraryMove> {
    let mut rows = mac.store.moves_blocking().unwrap();
    rows.retain(|row| row.ended.is_none());
    rows
}

// None for a deleted query, whose tombstone keeps its fields.
pub fn sql_in(server: &FakeServer, team: TeamId, n: u128) -> Option<String> {
    let stored = server.stored(ScopeOwner::Team(team), "library_query", &lower(n))?;
    if stored.deleted.is_some() {
        return None;
    }
    Some(stored.fields?["query"].as_str()?.to_owned())
}

fn moved(count: u32) -> QueryMoved {
    QueryMoved {
        moved: count,
        ..QueryMoved::default()
    }
}

pub async fn mac_with_query(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    mac
}

#[tokio::test]
async fn a_query_moves_into_the_team_under_its_id_and_leaves_my_queries_everywhere() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    mac.device.sync().await;
    mini.device.sync().await;
    assert_eq!(mine(&mini).await.len(), 1);

    let done = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    mini.device.sync().await;

    assert_eq!(done, moved(1));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(mine(&mac).await.is_empty());
    assert!(mine(&mini).await.is_empty());
    assert_eq!(mini.items(QUERY).len(), 1);
    assert!(rows(&mac).is_empty());
    assert!(moves(&mac).await.is_empty());
}

// Killed after the save: the team has not heard of the query, and My Queries still holds it.
#[tokio::test]
async fn killed_before_the_push_the_move_goes_on_after_a_restart() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    carry_pushes(&mac, 0);

    let begun = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    let shown = moves(&mac).await;
    let kept = mine(&mac).await;
    mac.device.sync().await;

    assert_eq!((begun.moved, begun.waiting), (0, 1));
    assert!(begun.problem.is_some());
    assert_eq!(shown[0].state, QueryMoveState::Waiting);
    assert_eq!((shown[0].from, shown[0].to), (MINE, ours()));
    assert_eq!(kept.len(), 1);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(mine(&mac).await.is_empty());
    assert!(rows(&mac).is_empty());
}

// Killed with the team's answer on its way.
#[tokio::test]
async fn killed_before_the_answer_the_source_stays_until_a_pass_reads_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    mac.device.wire.lose_next_answer();

    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    let kept = mine(&mac).await;
    mac.device.sync().await;

    assert_eq!(kept.len(), 1);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(mine(&mac).await.is_empty());
    assert!(rows(&mac).is_empty());
}

// Killed once the team answered and before the source went: the files say both copies and the row.
#[tokio::test]
async fn killed_before_the_source_goes_the_next_pass_removes_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let row = begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    put_row(&mac, row);

    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;

    assert!(mine(&mac).await.is_empty());
    assert!(rows(&mac).is_empty());
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// Killed with the source gone and the row still there.
#[tokio::test]
async fn killed_before_the_row_goes_the_team_keeps_its_copy() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let row = begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    put_row(&mac, row);

    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;

    assert!(rows(&mac).is_empty());
    assert_eq!(mac.items(QUERY).len(), 1);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// Out of a team the row lands in another file than the copy. With no copy the team's stays.
#[tokio::test]
async fn killed_between_the_row_and_the_copy_the_team_keeps_the_query() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let row = begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    put_row(
        &mac,
        TeamLibraryMove {
            from: row.to.clone(),
            to: None,
            ..row
        },
    );

    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    let shown = moves(&mac).await;
    mac.device.sync().await;
    mac.device.sync().await;

    assert!(shown.is_empty());
    assert!(rows(&mac).is_empty());
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// The row a move that is still waiting left.
pub async fn begun_row(mac: &Mac, request: QueryMove) -> TeamLibraryMove {
    mac.device.sync().await;
    carry_pushes(mac, 0);
    run(mac, request).await;
    carry_pushes(mac, usize::MAX);
    rows(mac).remove(0)
}

pub fn put_row(mac: &Mac, row: TeamLibraryMove) {
    mac.store
        .update_ledger_blocking(|ledger| ledger.moves.push(row))
        .unwrap();
}

pub async fn edited_while_moving(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mac = mac_with_query(server, dir).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.saved.saved_queries().set_query(uuid(3), "select 2").await.unwrap();
    mac.device.sync().await;
    mac
}

fn seen(state: &QueryMoveState) -> Option<(QueryCopy, QueryCopy, QueryMoveSeen)> {
    let QueryMoveState::Differs { source, target, .. } = state else {
        return None;
    };
    let seen = QueryMoveSeen {
        source: source.digest.clone(),
        target: target.digest.clone(),
    };
    Some((source.as_ref().clone(), target.as_ref().clone(), seen))
}

pub async fn asked(mac: &Mac) -> QueryMoveSeen {
    seen(&moves(mac).await[0].state).unwrap().2
}

pub fn answer(keep: QueryMoveKeep, seen: Option<QueryMoveSeen>) -> QueryMoveAnswer {
    QueryMoveAnswer {
        item: item(QUERY, lower(3)),
        from: MINE,
        to: ours(),
        seen,
        keep,
    }
}

pub fn out(answer: QueryMoveAnswer) -> QueryMoveAnswer {
    QueryMoveAnswer {
        from: ours(),
        to: MINE,
        ..answer
    }
}

#[tokio::test]
async fn a_source_edited_during_the_move_keeps_both_until_the_team_s_copy_is_picked() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = edited_while_moving(&server, dir.path()).await;

    let both = (mine(&mac).await, sql_in(&server, team(), 3));
    let first = asked(&mac).await;
    mac.saved.saved_queries().set_query(uuid(3), "select 3").await.unwrap();
    let outdated = mac
        .device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Target, Some(first)))
        .await;
    let now = asked(&mac).await;
    mac.device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Target, Some(now)))
        .await
        .unwrap();
    mac.device.sync().await;

    assert_eq!(both.0, [("Revenue".to_owned(), "select 2".to_owned())]);
    assert_eq!(both.1.as_deref(), Some("select 1"));
    assert_eq!(outdated.unwrap_err().code(), "sync.changed");
    assert!(mine(&mac).await.is_empty());
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn picking_the_edited_source_takes_the_team_s_copy_away() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = edited_while_moving(&server, dir.path()).await;

    let seen = asked(&mac).await;
    let both = mac
        .device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Source, Some(seen)))
        .await
        .unwrap();
    mac.device.sync().await;

    assert!(!both);
    assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 2".to_owned())]);
    assert_eq!(sql_in(&server, team(), 3), None);
    assert!(rows(&mac).is_empty());
}

pub async fn mac_with_folder(server: &Arc<FakeServer>, dir: &Path, queries: u128) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    let mut held: Vec<SavedQuery> = (0..queries)
        .map(|n| personal_query(100 + n, &format!("Query {n:02}"), &"x".repeat(200), Some(2)))
        .collect();
    held.push(personal_query(3, "Top level", "select 1", None));
    save(
        &mac,
        vec![
            personal_folder(1, "Reports", None),
            personal_folder(2, "Weekly", Some(1)),
        ],
        held,
    )
    .await;
    mac.device.sync().await;
    mac
}

#[tokio::test]
async fn a_folder_moves_over_several_pushes_and_a_restart_and_goes_last() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_folder(&server, dir.path(), 12).await;
    mac.device.wire.proxy_takes_bodies_up_to(1_500);
    carry_pushes(&mac, 6);

    let begun = run(&mac, moving(MINE, ours(), &[(FOLDER, 1)])).await;
    let taken = server
        .records(owner())
        .into_iter()
        .filter(|record| record.kind.as_str().starts_with("library_"))
        .count();
    let kept = mine(&mac).await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;
    mac.device.sync().await;

    assert!((1..14).contains(&taken), "{taken} items in the team at the cut");
    assert_eq!(begun.waiting, 14);
    assert_eq!(
        kept.len(),
        15,
        "nothing leaves before the pass that has all the answers"
    );
    assert_eq!(mine(&mac).await, [("Top level".to_owned(), "select 1".to_owned())]);
    assert_eq!(mac.items(QUERY).len(), 12);
    assert_eq!(
        server_fields(&server, "library_folder", &lower(2)).unwrap()["parent_client_id"],
        json!(lower(1))
    );
    assert_eq!(
        server_fields(&server, "library_query", &lower(100)).unwrap()["folder_client_id"],
        json!(lower(2))
    );
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_query_put_in_the_folder_during_its_move_stays_and_so_does_the_folder() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_folder(&server, dir.path(), 1).await;
    begun_row(&mac, moving(MINE, ours(), &[(FOLDER, 1)])).await;
    save(&mac, Vec::new(), vec![personal_query(9, "Late", "select 9", Some(2))]).await;

    mac.device.sync().await;

    let left: Vec<String> = mine(&mac).await.into_iter().map(|(name, _)| name).collect();
    assert_eq!(left, ["Reports", "Weekly", "Late", "Top level"]);
    assert!(rows(&mac).is_empty());
    assert_eq!(mac.items(QUERY).len(), 1);
}

#[tokio::test]
async fn a_member_s_move_is_refused_before_anything_is_written() {
    let server = team_server(Role::Member);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;

    let refused = mac.device.sync.move_queries(moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!(refused.unwrap_err().code(), "sync.team_library.not_writable");
    assert_eq!(mine(&mac).await.len(), 1);
    assert!(mac.items(QUERY).is_empty());
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_move_the_server_refuses_at_the_start_changes_nothing() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    plant(&server, team(), Kind::LibraryQuery, 4, revenue("select 4"));
    mac.device.sync().await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    server.fail_next(TransportError::SeatRequired);

    let refused = mac.device.sync.move_queries(moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!(refused.unwrap_err().code(), "sync.seat_required");
    assert_eq!(mine(&mac).await.len(), 1);
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_role_lost_while_the_move_waits_gives_the_query_back() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    server.set_role(team(), account(), Some(Role::Member));

    mac.device.sync().await;

    assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 1".to_owned())]);
    assert!(mac.items(QUERY).is_empty());
    assert!(rows(&mac).is_empty());
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
    assert!(
        matches!(&moves(&mac).await[0].state, QueryMoveState::Refused { .. }),
        "the app is told why it came back"
    );
}

#[tokio::test]
async fn a_team_lost_while_the_move_waits_gives_the_query_back() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    server.set_role(team(), account(), None);

    mac.device.sync().await;

    assert_eq!(mine(&mac).await.len(), 1);
    assert!(mac.store.teams_blocking().unwrap().is_empty());
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_query_over_the_team_s_quota_stays_and_moves_once_there_is_room() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    server.limit_items(team(), Some(0));

    let refused = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let kept = mine(&mac).await;
    let in_store = mac.items(QUERY).len();
    server.limit_items(team(), None);
    let done = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!(refused.refused, [(item(QUERY, lower(3)), "quota_exceeded".to_owned())]);
    assert_eq!((refused.moved, refused.waiting), (0, 0));
    assert_eq!((kept.len(), in_store), (1, 0));
    assert_eq!(done, moved(1));
    assert!(mine(&mac).await.is_empty());
    assert!(moves(&mac).await.is_empty());
}

// What the person changed in the team's copy before the refusal is nowhere else, so that copy stays, listed as unsent.
#[tokio::test]
async fn a_refusal_never_takes_an_edit_of_the_waiting_copy() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let mut edited = mac.items(QUERY).remove(0);
    edited.1["query"] = json!("select 'edited'");
    mac.store
        .put_items_blocking(
            &scope().wire(),
            vec![TeamLibraryItem {
                kind: QUERY,
                id: edited.0,
                fields: edited.1,
            }],
        )
        .unwrap();
    server.limit_items(team(), Some(0));

    mac.device.sync().await;

    assert_eq!(mine(&mac).await.len(), 1);
    assert_eq!(mac.items(QUERY)[0].1["query"], json!("select 'edited'"));
    assert_eq!(mac.device.sync.unsent_team_edits().await.unwrap().len(), 1);
    assert!(rows(&mac).is_empty());
}

// The old publish removes what this device published and no longer holds, which a moved query is.
#[tokio::test]
async fn publishing_everything_after_a_move_leaves_the_moved_query_alone() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let publish = |queries| mac.device.sync.publish_team_saved_queries(team(), Vec::new(), queries);
    publish(vec![query(3, "Revenue", None)]).await.unwrap();

    let done = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let after = publish(vec![query(4, "Other", None)]).await.unwrap();

    assert_eq!(done, moved(1));
    assert_eq!(after.edits, 1);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// Neither of the two places a query can be on its way to has it yet, so the team's copy is the only one off this device.
#[tokio::test]
async fn publishing_everything_while_a_query_leaves_does_not_delete_it_first() {
    for to in [MINE, LibraryPlace::Team(other_team())] {
        let server = team_server(Role::Editor);
        server.add_team(other_team(), &[(account(), Role::Editor)]);
        let dir = tempfile::tempdir().unwrap();
        let mac = Mac::new(&server, "dev_mac", dir.path()).await;
        let publish = |queries| mac.device.sync.publish_team_saved_queries(team(), Vec::new(), queries);
        publish(vec![query(3, "Revenue", None)]).await.unwrap();
        begun_row(&mac, moving(ours(), to, &[(QUERY, 3)])).await;
        carry_pushes(&mac, 0);

        publish(vec![query(4, "Other", None)]).await.unwrap();

        assert_eq!(mac.items(QUERY).len(), 2, "{to:?}");
        assert_eq!(rows(&mac).len(), 1, "{to:?}");
    }
}

#[tokio::test]
async fn one_id_in_two_teams_is_looked_up_in_the_one_named() {
    let server = team_server(Role::Editor);
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let sync = &mac.device.sync;
    sync.publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Here", None)])
        .await
        .unwrap();
    sync.publish_team_saved_queries(other_team(), Vec::new(), vec![query(3, "There", None)])
        .await
        .unwrap();

    let upper = item(QUERY, lower(3).to_uppercase());
    let here = sync.team_library_item(team(), upper.clone()).await.unwrap().unwrap();
    let there = sync.team_library_item(other_team(), upper).await.unwrap().unwrap();
    let clash = run(&mac, moving(ours(), LibraryPlace::Team(other_team()), &[(QUERY, 3)])).await;

    assert_eq!(here.item.fields["name"], json!("Here"));
    assert_eq!(there.item.fields["name"], json!("There"));
    assert_eq!(clash.refused[0].1, "sync.team_library.item_differs");
    assert!(server_fields(&server, "library_query", &lower(3)).is_some());
}

#[tokio::test]
async fn a_query_moves_between_teams_and_leaves_the_first() {
    let server = team_server(Role::Editor);
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    let done = run(&mac, moving(ours(), LibraryPlace::Team(other_team()), &[(QUERY, 3)])).await;
    mac.device.sync().await;

    assert_eq!(done, moved(1));
    assert_eq!(sql_in(&server, team(), 3), None);
    assert_eq!(sql_in(&server, other_team(), 3).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn a_query_moved_out_comes_back_over_its_deletion() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    let out = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac.device.sync().await;
    let left = (mine(&mac).await, sql_in(&server, team(), 3));
    let back = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;

    assert_eq!(out, moved(1));
    assert_eq!(left.0, [("Revenue".to_owned(), "select 1".to_owned())]);
    assert_eq!(left.1, None);
    assert_eq!(back, moved(1));
    assert!(mine(&mac).await.is_empty());
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// The personal scope has not taken the copy yet, so the team's is the only one off this device.
#[tokio::test]
async fn a_query_leaves_the_team_only_once_personal_sync_has_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    carry_pushes(&mac, 0);

    let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    let in_store = mac.items(QUERY).len();
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;
    mac.device.sync().await;

    assert_eq!((begun.moved, begun.waiting, in_store), (0, 1, 1));
    assert_eq!(sql_in(&server, team(), 3), None);
    assert_eq!(mine(&mac).await.len(), 1);
}

#[tokio::test]
async fn a_move_undone_while_it_waits_sends_nothing() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    carry_pushes(&mac, 0);

    let undone = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;

    assert_eq!(undone.moved, 1);
    assert!(rows(&mac).is_empty());
    assert_eq!(mine(&mac).await.len(), 1);
    assert!(server.stored(owner(), "library_query", &lower(3)).is_none());
}

#[tokio::test]
async fn keep_theirs_on_a_moved_query_leaves_the_source_in_my_queries() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mini.device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Theirs", None)])
        .await
        .unwrap();
    mac.device.sync().await;

    let key = RecordKey::new(scope(), Kind::LibraryQuery, lower(3));
    crate::support::resolve(&mac, key, ConflictChoice::KeepTheirs).await;
    mac.device.sync().await;

    assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 1".to_owned())]);
    assert_eq!(
        server_fields(&server, "library_query", &lower(3)).unwrap()["name"],
        json!("Theirs")
    );
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn discarding_a_move_that_waits_leaves_the_source() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();
    mac.device.sync().await;

    assert_eq!(mine(&mac).await.len(), 1);
    assert!(rows(&mac).is_empty());
    assert!(server.stored(owner(), "library_query", &lower(3)).is_none());
}

#[tokio::test]
async fn an_edit_in_place_sends_the_named_query_and_removes_nothing() {
    let server = team_server(Role::Editor);
    server.plant(
        owner(),
        Kind::LibraryQuery,
        &lower(3),
        json!({"name": "Q", "query": "select 1", "sort_order": 0, "folder_client_id": lower(1), "later": true}),
    );
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let sync = &mac.device.sync;
    sync.publish_team_saved_queries(team(), vec![folder(1, "Top", None)], vec![query(4, "Other", None)])
        .await
        .unwrap();

    let edited = sync
        .save_team_queries(
            team(),
            Vec::new(),
            vec![TeamEdit {
                opened: Some(query(3, "Q", Some(1))),
                edited: query(3, "Renamed", Some(1)),
            }],
        )
        .await
        .unwrap();

    assert_eq!((edited.edits, edited.unsent), (1, 0));
    assert_eq!(
        server_fields(&server, "library_query", &lower(3)),
        Some(json!({
            "name": "Renamed", "query": "select 1", "sort_order": 0, "folder_client_id": lower(1), "later": true
        }))
    );
    assert!(server_fields(&server, "library_query", &lower(4)).is_some());
}

async fn copy(mac: &Mac, items: Vec<TeamItemRef>) -> Vec<TeamItemRef> {
    mac.device.sync.copy_team_items(team(), items).await.unwrap()
}

#[tokio::test]
async fn a_viewer_copies_a_folder_to_my_queries_under_new_ids() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device
        .sync
        .publish_team_saved_queries(
            team(),
            vec![folder(1, "Top", None)],
            vec![query(3, "Q", Some(1)), query(4, "Outside", None)],
        )
        .await
        .unwrap();
    server.set_role(team(), account(), Some(Role::Member));
    mac.device.sync().await;

    let copied = copy(&mac, vec![item(FOLDER, lower(1))]).await;

    let held = mac.saved.saved_queries().contents().await.unwrap();
    assert_eq!(copied.len(), 2);
    assert_eq!((held.folders.len(), held.queries.len()), (1, 1));
    assert_eq!(held.queries[0].folder_id, Some(held.folders[0].id));
    assert_ne!(held.queries[0].id, uuid(3));
    assert_eq!(mac.items(QUERY).len(), 2);
}

// `snapshot` is what a window of that connection lists, on macOS and on Windows.
async fn listed_in(mac: &Mac, connection: u128) -> Vec<String> {
    let shown = mac.saved.saved_queries().snapshot(uuid(connection)).await.unwrap();
    let mut names: Vec<_> = shown.queries.into_iter().map(|query| query.name).collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_copy_keeps_its_link_to_a_connection_this_device_lists_and_drops_any_other() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.standings.set(uuid(7), Standing::LocalOnly);
    mac.standings.set(uuid(8), Standing::Syncs);
    let of = |n, name, folder, connection| TeamQuery {
        connection: Some(uuid(connection)),
        ..query(n, name, folder)
    };
    mac.device
        .sync
        .publish_team_saved_queries(
            team(),
            vec![folder(1, "Top", None)],
            vec![
                of(3, "Listed", None, 8),
                of(4, "Local only", None, 7),
                of(5, "Unlisted", None, 9),
                of(6, "Unlisted in a folder", Some(1), 9),
            ],
        )
        .await
        .unwrap();

    let items = [3, 4, 5]
        .map(|n| item(QUERY, lower(n)))
        .into_iter()
        .chain([item(FOLDER, lower(1))]);
    copy(&mac, items.collect()).await;

    let held = mac.saved.saved_queries().contents().await.unwrap();
    let mut links: Vec<_> = held
        .queries
        .into_iter()
        .map(|query| (query.name, query.connection_id))
        .collect();
    links.sort();
    assert_eq!(
        links,
        [
            ("Listed".to_owned(), Some(uuid(8))),
            ("Local only".to_owned(), Some(uuid(7))),
            ("Unlisted".to_owned(), None),
            ("Unlisted in a folder".to_owned(), None),
        ]
    );
    assert_eq!(listed_in(&mac, 8).await, ["Listed", "Unlisted", "Unlisted in a folder"]);
    assert_eq!(
        listed_in(&mac, 7).await,
        ["Local only", "Unlisted", "Unlisted in a folder"]
    );
}

#[tokio::test]
async fn of_a_team_this_account_lost_only_its_own_unsent_edits_are_copied() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let publish = |queries| mac.device.sync.publish_team_saved_queries(team(), Vec::new(), queries);
    publish(vec![query(3, "Sent", None)]).await.unwrap();
    carry_pushes(&mac, 0);
    publish(vec![query(3, "Sent", None), query(4, "Unsent", None)])
        .await
        .unwrap();
    carry_pushes(&mac, usize::MAX);
    server.set_role(team(), account(), None);
    mac.device.sync().await;

    copy(&mac, vec![item(QUERY, lower(3)), item(QUERY, lower(4))]).await;

    let names: Vec<String> = mine(&mac).await.into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["Unsent"]);
}

pub fn plant(server: &FakeServer, team: TeamId, kind: Kind, n: u128, fields: serde_json::Value) {
    server.plant(ScopeOwner::Team(team), kind, &lower(n), fields);
}

pub fn revenue(sql: &str) -> serde_json::Value {
    json!({"name": "Revenue", "query": sql, "sort_order": 0})
}

pub async fn mac_with(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    let mac = Mac::new(server, "dev_mac", dir).await;
    mac.device.sync().await;
    mac
}

#[tokio::test]
async fn a_query_that_would_stay_on_this_computer_does_not_leave_the_team() {
    for standing in [Standing::Unknown, Standing::LocalOnly] {
        let server = team_server(Role::Editor);
        let mut fields = revenue("select 1");
        fields["connection_client_id"] = json!(lower(8));
        plant(&server, team(), Kind::LibraryQuery, 3, fields);
        let dir = tempfile::tempdir().unwrap();
        let mac = mac_with(&server, dir.path()).await;
        mac.standings.set(uuid(8), standing);

        let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
        mac.device.sync().await;
        let state = moves(&mac).await[0].state.clone();
        let sent = sql_in(&server, team(), 3);
        let undone = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

        let code = "sync.team_library.only_on_this_computer";
        assert_eq!((begun.moved, begun.waiting), (0, 1), "{standing:?}");
        assert_eq!(begun.problem.as_deref(), Some(code), "{standing:?}");
        assert_eq!(state, QueryMoveState::Blocked { code: code.to_owned() }, "{standing:?}");
        assert!(sent.is_some(), "{standing:?}");
        assert_eq!((undone.moved, mine(&mac).await.len()), (1, 0), "{standing:?}");
    }
}

#[tokio::test]
async fn a_publish_begun_before_the_move_ended_takes_nothing_of_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    save(
        &mac,
        vec![personal_folder(1, "Reports", None)],
        vec![personal_query(3, "Revenue", "select 1", Some(1))],
    )
    .await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let publish = |queries| {
        mac.device
            .sync
            .publish_team_saved_queries(team(), vec![folder(1, "Reports", None)], queries)
    };

    publish(vec![query(3, "Revenue", Some(1))]).await.unwrap();
    let placed = server_fields(&server, "library_query", &lower(3)).unwrap();
    publish(Vec::new()).await.unwrap();

    assert_eq!(placed.get("folder_client_id"), None);
    assert!(mine(&mac).await.iter().all(|(name, _)| name == "Reports"));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn undo_leaves_a_copy_the_team_already_had() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    let held = vec![
        personal_query(3, "Revenue", "select 1", None),
        personal_query(4, "Costs", "select 4", None),
    ];
    save(&mac, Vec::new(), held).await;
    let both = [(QUERY, 3), (QUERY, 4)];
    begun_row(&mac, moving(MINE, ours(), &both)).await;
    assert_eq!(rows(&mac).len(), 2);
    carry_pushes(&mac, 0);
    let undone = run(&mac, moving(ours(), MINE, &both)).await;
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;

    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(sql_in(&server, team(), 4), None);
    assert_eq!(undone.moved, 1);
    assert_eq!(undone.kept_both, [item(QUERY, lower(3))]);
}

#[tokio::test]
async fn undo_leaves_a_copy_my_queries_already_had() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    carry_pushes(&mac, 0);
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;

    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!(mine(&mac).await.len(), 1);
}

#[tokio::test]
async fn keep_source_leaves_a_teammate_s_edit_of_the_target() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = edited_while_moving(&server, dir.path()).await;
    let before = asked(&mac).await;
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));
    mac.device.sync().await;

    let keep = |seen| {
        mac.device
            .sync
            .answer_query_move(answer(QueryMoveKeep::Source, Some(seen)))
    };
    let outdated = keep(before).await;
    let state = moves(&mac).await[0].state.clone();
    let both = keep(seen(&state).unwrap().2).await.unwrap();
    mac.device.sync().await;

    assert_eq!(outdated.unwrap_err().code(), "sync.changed");
    let QueryMoveState::Differs {
        source_changed: true,
        target_changed: true,
        keeps_both: true,
        ..
    } = state
    else {
        panic!("{state:?}");
    };
    assert!(both);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'theirs'"));
    assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 2".to_owned())]);
    assert!(rows(&mac).is_empty());
}

// The source is as it was, so before the row knew the target it went.
#[tokio::test]
async fn a_teammate_s_edit_of_the_target_is_asked_about_before_the_source_goes() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let row = begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device.sync().await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    put_row(&mac, row);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));

    mac.device.sync().await;

    assert_eq!(mine(&mac).await.len(), 1);
    asked(&mac).await;
}

pub fn with_sql(sql: &str, name: &str) -> TeamQuery {
    TeamQuery {
        query: sql.to_owned(),
        ..query(3, name, None)
    }
}

pub async fn edit(mac: &Mac, opened: TeamQuery, edited: TeamQuery) -> TeamPublish {
    let edit = TeamEdit {
        opened: Some(opened),
        edited,
    };
    mac.device
        .sync
        .save_team_queries(team(), Vec::new(), vec![edit])
        .await
        .unwrap()
}

#[tokio::test]
async fn an_edit_in_place_keeps_a_teammate_s_edit_of_another_field() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));

    edit(&mac, with_sql("select 1", "Revenue"), with_sql("select 1", "Renamed")).await;

    let fields = server_fields(&server, "library_query", &lower(3)).unwrap();
    assert_eq!(
        (&fields["name"], &fields["query"]),
        (&json!("Renamed"), &json!("select 'theirs'"))
    );
}

#[tokio::test]
async fn an_edit_of_the_text_a_teammate_changed_asks_and_keeps_both_texts() {
    for (keep, left) in [
        (ConflictChoice::KeepMine, "select 'mine'"),
        (ConflictChoice::KeepTheirs, "select 'theirs'"),
    ] {
        let server = team_server(Role::Editor);
        plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
        let dir = tempfile::tempdir().unwrap();
        let mac = mac_with(&server, dir.path()).await;
        plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));

        let saved = edit(
            &mac,
            with_sql("select 1", "Revenue"),
            with_sql("select 'mine'", "Renamed"),
        )
        .await;
        let sent = sql_in(&server, team(), 3);
        let open = mac.device.sync.conflicts().await.unwrap();
        crate::support::resolve(&mac, RecordKey::new(scope(), Kind::LibraryQuery, lower(3)), keep).await;
        mac.device.sync().await;

        assert_eq!((saved.conflicts, sent.as_deref()), (1, Some("select 'theirs'")));
        assert_eq!(open[0].fields, ["query"]);
        let fields = server_fields(&server, "library_query", &lower(3)).unwrap();
        assert_eq!((&fields["name"], &fields["query"]), (&json!("Renamed"), &json!(left)));
    }
}

#[tokio::test]
async fn an_edit_of_a_query_still_arriving_lets_the_move_end() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    carry_pushes(&mac, 0);
    edit(
        &mac,
        with_sql("select 1", "Revenue"),
        with_sql("select 'edited'", "Revenue"),
    )
    .await;
    carry_pushes(&mac, usize::MAX);

    mac.device.sync().await;

    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'edited'"));
    assert!(mine(&mac).await.is_empty());
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_publish_to_a_third_team_leaves_the_copy_it_published_before_the_move() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    let publish = |queries| {
        mac.device
            .sync
            .publish_team_saved_queries(other_team(), Vec::new(), queries)
    };
    publish(vec![query(3, "Revenue", None)]).await.unwrap();
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    publish(Vec::new()).await.unwrap();

    assert!(sql_in(&server, other_team(), 3).is_some());
}

async fn clashing(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mut fields = revenue("select 1");
    fields["keyword"] = json!("rev");
    plant(server, team(), Kind::LibraryQuery, 3, fields);
    let mac = mac_with(server, dir).await;
    let mut held = personal_query(4, "Revenue", "select 4", None);
    held.keyword = Some("rev".to_owned());
    save(&mac, Vec::new(), vec![held]).await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac.device.sync().await;
    mac
}

#[tokio::test]
async fn a_name_or_keyword_taken_in_my_queries_keeps_the_team_s_copy_and_shows_both() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = clashing(&server, dir.path()).await;

    let state = moves(&mac).await[0].state.clone();
    let (source, target, seen) = seen(&state).unwrap();
    let kept = sql_in(&server, team(), 3);
    mac.device
        .sync
        .answer_query_move(out(answer(QueryMoveKeep::Target, Some(seen))))
        .await
        .unwrap();
    mac.device.sync().await;
    mac.device.sync().await;

    assert_eq!(
        (source.name.as_str(), source.keyword.as_deref()),
        ("Revenue", Some("rev"))
    );
    assert_eq!((target.name.as_str(), target.keyword.as_deref()), ("Revenue (2)", None));
    assert!(
        matches!(
            state,
            QueryMoveState::Differs {
                target_changed: false,
                keeps_both: false,
                ..
            }
        ),
        "{state:?}"
    );
    assert_eq!(kept.as_deref(), Some("select 1"));
    assert_eq!(sql_in(&server, team(), 3), None);
    assert_eq!(mine(&mac).await.len(), 2);
}

#[tokio::test]
async fn a_renamed_copy_in_my_queries_goes_when_the_team_s_is_picked() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = clashing(&server, dir.path()).await;

    let seen = asked(&mac).await;
    let both = mac
        .device
        .sync
        .answer_query_move(out(answer(QueryMoveKeep::Source, Some(seen))))
        .await
        .unwrap();
    mac.device.sync().await;

    assert!(!both);
    assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 4".to_owned())]);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn a_failed_write_to_my_queries_says_so_and_leaves_no_empty_folder() {
    let server = team_server(Role::Editor);
    plant(
        &server,
        team(),
        Kind::LibraryFolder,
        1,
        json!({"name": "Reports", "sort_order": 0}),
    );
    let mut fields = revenue("select 1");
    fields["folder_client_id"] = json!(lower(1));
    plant(&server, team(), Kind::LibraryQuery, 3, fields);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    *mac.refuse_personal.lock().unwrap() = Some(Kind::SavedQuery);

    let failed = mac.device.sync.move_queries(moving(ours(), MINE, &[(FOLDER, 1)])).await;
    mac.device.sync().await;
    let left = mine(&mac).await;
    *mac.refuse_personal.lock().unwrap() = None;
    let again = run(&mac, moving(ours(), MINE, &[(FOLDER, 1)])).await;
    mac.device.sync().await;

    assert!(format!("{failed:?}").contains("disk full"), "{failed:?}");
    assert_eq!(left, []);
    assert!(sql_in(&server, team(), 3).is_none());
    assert_eq!((again.moved, again.refused.len()), (2, 0));
}

#[tokio::test]
async fn a_move_waiting_on_a_lapsed_plan_can_be_taken_back() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    server.set_lapsed(true);
    mac.device.sync().await;
    let state = moves(&mac).await[0].state.clone();

    let undone = mac.device.sync.move_queries(moving(ours(), MINE, &[(QUERY, 3)])).await;

    let code = "sync.team_library.pull_only".to_owned();
    assert_eq!(state, QueryMoveState::Blocked { code });
    assert_eq!(undone.unwrap(), moved(1));
    assert!(rows(&mac).is_empty());
    assert_eq!((mine(&mac).await.len(), mac.items(QUERY).len()), (1, 0));
}

#[tokio::test]
async fn a_refusal_as_the_source_team_is_lost_keeps_the_last_copy() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    begun_row(&mac, moving(ours(), LibraryPlace::Team(other_team()), &[(QUERY, 3)])).await;
    server.limit_items(other_team(), Some(0));
    server.set_role(team(), account(), None);

    mac.device.sync().await;
    mac.device.sync().await;

    let held = mac.store.teams_blocking().unwrap();
    let other = held
        .iter()
        .find(|held| held.team_id == ScopeName::Team(other_team()).wire())
        .unwrap();
    let copy = other.items.iter().find(|item| item.id == lower(3)).unwrap();
    assert_eq!(copy.fields["query"], json!("select 1"));
}

#[tokio::test]
async fn undoing_a_partly_finished_folder_puts_it_back_and_leaves_what_teammates_added() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    save(
        &mac,
        vec![personal_folder(1, "Reports", None)],
        vec![
            personal_query(3, "Revenue", "select 1", Some(1)),
            personal_query(4, "Costs", "select 4", Some(1)),
        ],
    )
    .await;
    begun_row(&mac, moving(MINE, ours(), &[(FOLDER, 1)])).await;
    mac.saved.saved_queries().set_query(uuid(4), "select 44").await.unwrap();
    mac.device.sync().await;
    let mut late = revenue("select 5");
    late["folder_client_id"] = json!(lower(1));
    plant(&server, team(), Kind::LibraryQuery, 5, late);
    mac.device.sync().await;
    assert_eq!(mine(&mac).await.len(), 2, "Revenue has moved, Costs asks");

    run(&mac, moving(ours(), MINE, &[(FOLDER, 1)])).await;
    mac.device.sync().await;
    mac.device.sync().await;

    let held = mac.saved.saved_queries().contents().await.unwrap();
    let back = held.queries.iter().find(|query| query.id == uuid(3)).unwrap();
    assert_eq!(back.folder_id, Some(uuid(1)));
    let team_folder = server.stored(owner(), "library_folder", &lower(1)).unwrap();
    assert!(team_folder.deleted.is_none());
}

#[tokio::test]
async fn why_a_move_ended_is_told_after_a_restart_until_it_is_dismissed() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    server.limit_items(team(), Some(0));
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;
    let told = moves(&mac).await;
    mac.device
        .sync
        .dismiss_query_move(item(QUERY, lower(3)), MINE, ours())
        .await
        .unwrap();

    let state = QueryMoveState::Refused {
        code: "quota_exceeded".to_owned(),
        kept_both: false,
    };
    assert_eq!((told.len(), &told[0].state), (1, &state));
    assert!(moves(&mac).await.is_empty());
}

#[tokio::test]
async fn a_role_lost_in_the_source_team_keeps_both_and_says_so() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    begun_row(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    server.set_role(team(), account(), Some(Role::Member));

    mac.device.sync().await;
    mac.device.sync().await;

    let state = QueryMoveState::Refused {
        code: "sync.team_library.not_writable".to_owned(),
        kept_both: true,
    };
    assert_eq!(moves(&mac).await[0].state, state);
    assert_eq!((mine(&mac).await.len(), mac.items(QUERY).len()), (1, 1));
}
