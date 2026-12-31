// What an answer, an undo or a dismissal of a move may take away, and what the app hears of a move that is held up
// (0157).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::json;
use tablepro_records::Kind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::key_flows::LockCause;
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{PushWait, Row, RowKey, ScopeRow};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery,
};
use tablepro_sync_testing::FakeServer;

use crate::harness::account;
use crate::moves::{
    FOLDER, MINE, QUERY, answer, asked, begun_row, carry_pushes, edit, edited_while_moving, mac_with, mac_with_folder,
    mac_with_query, mine, moves, moving, other_team, ours, out, personal_query, plant, revenue, rows, run, save,
    sql_in, with_sql,
};
use crate::support::{Mac, item, lower, owner, query, resolve, scope, team, team_server, uuid};

fn code(name: &str) -> QueryMoveState {
    QueryMoveState::Blocked {
        code: format!("sync.{name}"),
    }
}

fn key(n: u128) -> RecordKey {
    RecordKey::new(scope(), Kind::LibraryQuery, lower(n))
}

async fn my_side(mac: &Mac) -> Vec<Option<serde_json::Value>> {
    let open = mac.device.sync.conflicts().await.unwrap();
    open.into_iter().map(|row| row.mine).collect()
}

// The save landed in the store and the app died before the state file heard of its question.
#[tokio::test]
async fn an_edit_whose_save_was_cut_survives_the_answer_to_another_move() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 4, revenue("select 4"));
    let dir = tempfile::tempdir().unwrap();
    let (mac, cut) = Mac::cut_between_files(&server, None, "dev_mac", dir.path()).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.saved.saved_queries().set_query(uuid(3), "select 2").await.unwrap();
    mac.device.sync().await;
    let seen = asked(&mac).await;
    plant(&server, team(), Kind::LibraryQuery, 4, revenue("select 'theirs'"));
    cut.store(true, Ordering::SeqCst);
    let opened = TeamQuery {
        query: "select 4".to_owned(),
        ..query(4, "Revenue", None)
    };
    let edited = TeamQuery {
        query: "select 'mine'".to_owned(),
        ..opened.clone()
    };
    let cut_short = mac
        .device
        .sync
        .save_team_queries(
            team(),
            Vec::new(),
            vec![TeamEdit {
                opened: Some(opened),
                edited,
            }],
        )
        .await;
    cut.store(false, Ordering::SeqCst);

    let both = mac
        .device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Source, Some(seen)))
        .await
        .unwrap();
    mac.device.sync().await;

    assert!(cut_short.is_err());
    assert!(!both);
    let mine = my_side(&mac).await;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].as_ref().unwrap()["query"], json!("select 'mine'"));
    assert_eq!(sql_in(&server, team(), 3), None);
}

// Whether the team took none of it yet or a part.
#[tokio::test]
async fn cancelling_a_folder_on_its_way_takes_back_what_is_in_it_too() {
    for carried in [0, 6] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mac = mac_with_folder(&server, dir.path(), 12).await;
        let before = mine(&mac).await;
        mac.device.wire.proxy_takes_bodies_up_to(1_500);
        carry_pushes(&mac, carried);
        let begun = run(&mac, moving(MINE, ours(), &[(FOLDER, 1)])).await;
        carry_pushes(&mac, usize::MAX);

        let both = mac
            .device
            .sync
            .answer_query_move(QueryMoveAnswer {
                item: item(FOLDER, lower(1)),
                ..answer(QueryMoveKeep::Source, None)
            })
            .await
            .unwrap();
        let shown = moves(&mac).await;
        mac.device.sync().await;
        mac.device.sync().await;

        assert_eq!(begun.waiting, 14, "{carried} carried");
        assert!(!both);
        assert!(shown.is_empty(), "{carried} carried: {shown:?}");
        assert_eq!(mine(&mac).await, before);
        assert!(mac.items(QUERY).is_empty() && mac.items(FOLDER).is_empty());
        assert!((100..112).all(|n| sql_in(&server, team(), n).is_none()));
        assert!(rows(&mac).is_empty());
    }
}

// The team took the copy, and this device does not know.
#[tokio::test]
async fn a_move_taken_back_before_its_answer_came_leaves_the_team_too() {
    for restarts in [false, true] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mut mac = mac_with_query(&server, dir.path()).await;
        mac.device.sync().await;
        mac.device.wire.lose_next_answer();
        run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
        let sent = sql_in(&server, team(), 3);

        let both = mac
            .device
            .sync
            .answer_query_move(answer(QueryMoveKeep::Source, None))
            .await
            .unwrap();
        let shown = moves(&mac).await;
        if restarts {
            mac = mac.reopen(&server, "dev_mac", dir.path()).await;
        }
        mac.device.sync().await;
        mac.device.sync().await;

        assert!(sent.is_some());
        assert!(!both);
        assert!(shown.is_empty(), "{shown:?}");
        assert_eq!(sql_in(&server, team(), 3), None);
        assert!(mac.items(QUERY).is_empty());
        assert_eq!(mine(&mac).await.len(), 1);
        assert!(rows(&mac).is_empty());
    }
}

#[tokio::test]
async fn a_move_out_taken_back_before_its_answer_came_leaves_my_queries_too() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    mac.device.wire.lose_next_answer();
    let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;

    let both = mac
        .device
        .sync
        .answer_query_move(out(answer(QueryMoveKeep::Source, None)))
        .await
        .unwrap();
    mac.device.sync().await;
    mac.device.sync().await;

    assert_eq!(begun.waiting, 1);
    assert!(!both);
    assert_eq!(mine(&mac).await, []);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(rows(&mac).is_empty());
}

// A teammate changed the copy before this device could take it back.
#[tokio::test]
async fn a_copy_changed_before_it_could_be_taken_back_stays_and_the_app_hears_of_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    mac.device.wire.lose_next_answer();
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    mac.device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Source, None))
        .await
        .unwrap();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));

    mac.device.sync().await;

    let state = QueryMoveState::Refused {
        code: "sync.team_library.item_differs".to_owned(),
        kept_both: true,
    };
    assert_eq!(moves(&mac).await[0].state, state);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'theirs'"));
    assert_eq!(mine(&mac).await.len(), 1);
}

async fn stuck_in_my_queries(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mut fields = revenue("select 1");
    fields["connection_client_id"] = json!(lower(8));
    plant(server, team(), Kind::LibraryQuery, 3, fields);
    let mac = mac_with(server, dir).await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac
}

#[tokio::test]
async fn a_move_whose_source_is_gone_can_be_dismissed() {
    for leaves in [true, false] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mac = stuck_in_my_queries(&server, dir.path()).await;
        let before = moves(&mac).await[0].has_source;
        let dismiss = || mac.device.sync.dismiss_query_move(item(QUERY, lower(3)), ours(), MINE);
        dismiss().await.unwrap();
        let too_early = moves(&mac).await.len();
        if leaves {
            server.set_role(team(), account(), None);
        } else {
            server.delete_as_user(owner(), "library_query", &lower(3));
        }
        mac.device.sync().await;
        let shown = moves(&mac).await;

        dismiss().await.unwrap();

        assert_eq!((before, too_early), (true, 1), "a source still there needs an answer");
        assert_eq!(shown[0].state, code("team_library.only_on_this_computer"));
        assert!(!shown[0].has_source);
        assert!(moves(&mac).await.is_empty());
        assert_eq!(mine(&mac).await, [("Revenue".to_owned(), "select 1".to_owned())]);
    }
}

#[tokio::test]
async fn a_query_whose_source_a_teammate_deleted_can_go_back_to_the_team() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = stuck_in_my_queries(&server, dir.path()).await;
    server.delete_as_user(owner(), "library_query", &lower(3));
    mac.device.sync().await;

    let back = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!((back.moved, back.refused.len()), (1, 0));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(mine(&mac).await, []);
    assert!(rows(&mac).is_empty());
}

#[tokio::test]
async fn a_move_out_on_a_device_that_cannot_upload_says_why() {
    for name in ["locked", "device_not_approved"] {
        let server = team_server(Role::Editor);
        plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
        let dir = tempfile::tempdir().unwrap();
        let mac = mac_with(&server, dir.path()).await;
        let keys = &mac.device.keys;
        if name == "locked" {
            keys.lock_for(Some(LockCause::DeviceRemoved), false);
        } else {
            keys.waiting_for_approval.store(true, Ordering::SeqCst);
        }

        let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;

        assert_eq!(begun.waiting, 1, "{name}");
        assert_eq!(begun.problem, Some(format!("sync.{name}")));
        assert_eq!(moves(&mac).await[0].state, code(name));
    }
}

// Another account signed in here, and the person has not said yet whether it takes the last one's queries.
#[tokio::test]
async fn a_move_out_before_the_account_choice_says_so() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    let mut txn = mac.device.state.begin().await.unwrap();
    let Some(Row::Scope(row)) = txn.get(&RowKey::Scope(ScopeName::Personal)).await.unwrap() else {
        unreachable!("the first pull wrote it");
    };
    let push_wait = Some(PushWait::AccountChoice { unsent: 1 });
    txn.put(Row::Scope(ScopeRow { push_wait, ..row })).await.unwrap();
    txn.commit().await.unwrap();

    let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac.device.sync().await;

    assert_eq!(begun.waiting, 1);
    assert_eq!(moves(&mac).await[0].state, code("account_choice"));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

// The send was never answered and the team's key is gone, so nothing tells whether the team has a copy to take back.
#[tokio::test]
async fn a_move_taken_back_that_cannot_go_on_is_listed_and_can_be_dismissed() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    mac.device.wire.lose_next_answer();
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    server.set_sealed_library(true);
    server.set_library(team(), Some(LibraryState::Sealed));
    *mac.device.keys.team_opens.lock().unwrap() = Some(false);
    mac.device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Source, None))
        .await
        .unwrap();
    mac.device.sync().await;
    let shown = moves(&mac).await;

    mac.device
        .sync
        .dismiss_query_move(item(QUERY, lower(3)), MINE, ours())
        .await
        .unwrap();
    let left = moves(&mac).await;
    server.set_library(other_team(), Some(LibraryState::Sealed));
    *mac.device.keys.team_opens.lock().unwrap() = Some(true);
    let begun = run(&mac, moving(MINE, LibraryPlace::Team(other_team()), &[(QUERY, 3)])).await;

    assert!(left.is_empty(), "{left:?}");
    assert!(
        matches!(&shown[..], [only] if only.state == code("team_library.no_team_key")),
        "{shown:?}"
    );
    assert!(begun.refused.is_empty(), "{begun:?}");
    assert!(sql_in(&server, team(), 3).is_some(), "a dismissal deletes nothing");
}

#[tokio::test]
async fn a_move_into_a_team_whose_encryption_must_be_turned_on_first_says_so() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    begun_row(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    server.set_sealed_library(true);
    server.set_library(team(), Some(LibraryState::Off));

    mac.device.sync().await;

    assert_eq!(moves(&mac).await[0].state, code("team_library.encryption_off"));
}

#[tokio::test]
async fn a_move_that_only_waits_for_the_network_is_not_blocked() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    mac.device.sync().await;
    carry_pushes(&mac, 0);

    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;

    assert_eq!(moves(&mac).await[0].state, QueryMoveState::Waiting);
}

#[tokio::test]
async fn a_publish_of_everything_names_what_it_left_out() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    save(
        &mac,
        Vec::new(),
        vec![
            personal_query(3, "Revenue", "select 1", None),
            personal_query(4, "Costs", "select 1", None),
        ],
    )
    .await;
    let both = [(QUERY, 3), (QUERY, 4)];
    begun_row(&mac, moving(MINE, ours(), &both)).await;
    carry_pushes(&mac, 0);
    let undone = run(&mac, moving(ours(), MINE, &both)).await;
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;
    mac.saved.saved_queries().set_query(uuid(3), "select 2").await.unwrap();
    let publish = |queries| mac.device.sync.publish_team_saved_queries(team(), Vec::new(), queries);

    let one = publish(vec![with_sql("select 2", "Revenue")]).await.unwrap();
    let two = publish(vec![with_sql("select 2", "Revenue"), query(4, "Costs", None)])
        .await
        .unwrap();

    let left_out = vec![item(QUERY, lower(3))];
    assert_eq!(undone.kept_both, left_out);
    let expected = TeamPublish {
        left_out: left_out.clone(),
        ..TeamPublish::default()
    };
    assert_eq!(one, expected);
    assert_eq!((two.edits, two.left_out), (1, left_out));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

async fn contested(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    plant(server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let mac = mac_with(server, dir).await;
    plant(server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));
    let saved = edit(
        &mac,
        with_sql("select 1", "Revenue"),
        with_sql("select 'mine'", "Revenue"),
    )
    .await;
    assert_eq!(saved.conflicts, 1);
    mac
}

fn one_edit(opened: TeamQuery, edited: TeamQuery) -> Vec<TeamEdit<TeamQuery>> {
    vec![TeamEdit {
        opened: Some(opened),
        edited,
    }]
}

#[tokio::test]
async fn an_edit_of_a_text_still_in_conflict_is_refused_and_one_of_the_name_is_not() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = contested(&server, dir.path()).await;
    let save = |opened, edited| {
        mac.device
            .sync
            .save_team_queries(team(), Vec::new(), one_edit(opened, edited))
    };

    let again = save(
        with_sql("select 'theirs'", "Revenue"),
        with_sql("select 'again'", "Revenue"),
    )
    .await;
    let after = my_side(&mac).await;
    save(
        with_sql("select 'theirs'", "Revenue"),
        with_sql("select 'theirs'", "Renamed"),
    )
    .await
    .unwrap();
    let renamed = my_side(&mac).await;
    resolve(&mac, key(3), ConflictChoice::KeepMine).await;
    mac.device.sync().await;

    assert_eq!(again.unwrap_err().code(), "sync.team_library.in_conflict");
    assert_eq!(after[0].as_ref().unwrap()["query"], json!("select 'mine'"));
    let renamed = renamed[0].as_ref().unwrap();
    assert_eq!(
        (&renamed["name"], &renamed["query"]),
        (&json!("Renamed"), &json!("select 'mine'"))
    );
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'mine'"));
}

#[tokio::test]
async fn an_edit_of_a_query_a_teammate_deleted_is_refused_while_its_conflict_is_open() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    carry_pushes(&mac, 0);
    edit(
        &mac,
        with_sql("select 1", "Revenue"),
        with_sql("select 'mine'", "Revenue"),
    )
    .await;
    carry_pushes(&mac, usize::MAX);
    server.delete_as_user(owner(), "library_query", &lower(3));
    mac.device.sync().await;

    let again = mac
        .device
        .sync
        .save_team_queries(
            team(),
            Vec::new(),
            one_edit(
                with_sql("select 'mine'", "Revenue"),
                with_sql("select 'again'", "Revenue"),
            ),
        )
        .await;

    assert_eq!(again.unwrap_err().code(), "sync.team_library.in_conflict");
    assert_eq!(
        my_side(&mac).await[0].as_ref().unwrap()["query"],
        json!("select 'mine'")
    );
}

#[tokio::test]
async fn copies_that_differ_name_the_fields_and_carry_the_texts() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = edited_while_moving(&server, dir.path()).await;
    asked(&mac).await;

    let shown = moves(&mac).await.remove(0);

    assert!(shown.has_source);
    let QueryMoveState::Differs {
        source, target, fields, ..
    } = shown.state
    else {
        panic!("{:?}", shown.state);
    };
    assert_eq!(fields, ["query"]);
    assert_eq!((source.query.as_str(), target.query.as_str()), ("select 2", "select 1"));
    assert_eq!((&source.name, &source.keyword), (&target.name, &target.keyword));
}

// The lost team's copy is gone, so the one in the other team is the last.
#[tokio::test]
async fn a_dismissal_never_takes_the_last_copy() {
    let server = team_server(Role::Editor);
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    let there = LibraryPlace::Team(other_team());
    begun_row(&mac, moving(ours(), there, &[(QUERY, 3)])).await;
    server.set_role(team(), account(), None);
    carry_pushes(&mac, 0);
    let _ = mac.device.pass().await;

    mac.device
        .sync
        .dismiss_query_move(item(QUERY, lower(3)), ours(), there)
        .await
        .unwrap();
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;

    assert_eq!(sql_in(&server, other_team(), 3).as_deref(), Some("select 1"));
}
