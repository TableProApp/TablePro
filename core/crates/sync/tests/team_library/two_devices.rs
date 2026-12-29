// Two devices, or two people, that move one query at the same time (0157): nothing conflicts across two scopes, so
// each can delete the copy the other counts on. A copy or its text is left somewhere, whatever goes up when.

use std::path::Path;
use std::sync::Arc;

use tablepro_keys::encoding::AccountId;
use tablepro_records::Kind;
use tablepro_storage::{TeamLibraryDeparted, TeamLibraryItem, TeamLibrarySave};
use tablepro_sync::api::control::{ConflictChoice, SyncCategories, SyncControl};
use tablepro_sync::api::ids::{KindName, RecordKey, ScopeName};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMoveKeep, QueryMoveState, TeamEdit, TeamLibraryControl, TeamQuery,
};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{Policies, ScopeOwner};

use crate::harness::account;
use crate::moves::{
    FOLDER, MINE, QUERY, answer, carry_pushes, mac_with, mac_with_query, mine, moves, moving, other_team, ours,
    personal_folder, personal_query, plant, revenue, rows, run, save, sql_in, with_sql,
};
use crate::support::{Mac, item, lower, resolve, scope, team, team_server, uuid};

pub fn theirs() -> LibraryPlace {
    LibraryPlace::Team(other_team())
}

pub fn two_teams() -> Arc<FakeServer> {
    let server = team_server(Role::Editor);
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    server
}

pub fn departed(mac: &Mac) -> Vec<TeamLibraryDeparted> {
    mac.store.departed_blocking().unwrap()
}

pub fn sqls(items: &[(String, String)]) -> Vec<&str> {
    items.iter().map(|(_, sql)| sql.as_str()).collect()
}

fn items_of(mac: &Mac, place: LibraryPlace) -> Vec<TeamLibraryItem> {
    let LibraryPlace::Team(team) = place else {
        return Vec::new();
    };
    let held = mac.store.team_blocking(&ScopeName::Team(team).wire()).unwrap();
    held.map(|held| held.items).unwrap_or_default()
}

pub async fn passes(macs: &[&Mac]) {
    for _ in 0..4 {
        for mac in macs {
            mac.device.sync().await;
        }
    }
}

// Every text of the query this device can read, whatever place it is in.
pub async fn texts(mac: &Mac) -> Vec<String> {
    let mut out: Vec<String> = mine(mac).await.into_iter().map(|(_, sql)| sql).collect();
    for place in [ours(), theirs()] {
        out.extend(
            items_of(mac, place)
                .into_iter()
                .filter(|item| item.kind == QUERY)
                .filter_map(|item| item.fields["query"].as_str().map(str::to_owned)),
        );
    }
    out
}

pub fn came_back(shown: &[tablepro_sync::api::team_library::QueryMoveStatus]) -> Vec<(LibraryPlace, LibraryPlace)> {
    shown
        .iter()
        .filter(|status| status.state == QueryMoveState::CameBack)
        .map(|status| (status.from, status.to))
        .collect()
}

// One device moved the query into the team and hears that the team has it, so its copy in My Queries goes, and that
// has not gone up. The other sees both.
async fn moved_in_unsent(server: &Arc<FakeServer>, dir: &Path) -> (Mac, Mac) {
    let mac = mac_with_query(server, dir).await;
    let mini = Mac::new(server, "dev_mini", dir).await;
    mac.device.sync().await;
    mini.device.sync().await;
    assert_eq!(run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await.moved, 1);
    mini.device.sync().await;
    assert_eq!((mine(&mac).await.len(), texts(&mini).await.len()), (0, 2));
    (mac, mini)
}

#[tokio::test]
async fn two_devices_moving_one_query_opposite_ways_leave_it_somewhere() {
    for first in [0, 1] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_in_unsent(&server, dir.path()).await;

        // My Queries has the query already, so this is over at once.
        let back = run(&mini, moving(ours(), MINE, &[(QUERY, 3)])).await;
        let order = if first == 0 { [&mac, &mini] } else { [&mini, &mac] };
        passes(&order).await;

        assert_eq!(back.moved, 1);
        assert_eq!(texts(&mac).await, texts(&mini).await);
        assert!(!texts(&mac).await.is_empty(), "first {first}");
        assert!(departed(&mac).is_empty() && departed(&mini).is_empty());
        assert!(!came_back(&moves(&mac).await).is_empty() || !came_back(&moves(&mini).await).is_empty());
    }
}

// Three devices send the query round its three places, and each deletion waits until all three were taken.
#[tokio::test]
async fn three_devices_moving_one_query_in_a_circle_leave_it_somewhere() {
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
        run(&mini, moving(ours(), theirs(), &[(QUERY, 3)])).await;
        let air = Mac::new(&server, "dev_air", dir.path()).await;
        air.device.sync().await;
        let seen = texts(&air).await.len();
        run(&air, moving(theirs(), MINE, &[(QUERY, 3)])).await;
        let macs = [&mac, &mini, &air];
        let waiting: Vec<usize> = macs.iter().map(|mac| departed(mac).len()).collect();

        for who in order {
            macs[who].device.sync().await;
        }
        passes(&macs).await;

        assert_eq!((seen, waiting), (3, vec![1, 1, 1]), "{order:?}");
        for held in macs {
            assert!(!texts(held).await.is_empty(), "{order:?}");
            assert_eq!(texts(held).await, texts(&mac).await, "{order:?}");
            assert!(departed(held).is_empty(), "{order:?}");
        }
    }
}

fn teammate() -> AccountId {
    AccountId(uuid(0xADA))
}

fn two_people() -> Arc<FakeServer> {
    let server = team_server(Role::Editor);
    for team in [team(), other_team()] {
        server.add_team(team, &[(account(), Role::Editor), (teammate(), Role::Editor)]);
    }
    server
}

// A teammate takes the copy a move counts on into queries of their own, which no one else can read.
#[tokio::test]
async fn a_copy_a_teammate_took_for_themself_brings_the_query_back_for_the_others() {
    for sent_before in [false, true] {
        let server = two_people();
        plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
        let dir = tempfile::tempdir().unwrap();
        let mac = Mac::new(&server, "dev_mac", dir.path()).await;
        mac.device.sync().await;
        let ada = Mac::teammate(&server, teammate(), "dev_ada", dir.path()).await;
        run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
        ada.device.sync().await;
        run(&ada, moving(theirs(), MINE, &[(QUERY, 3)])).await;
        if sent_before {
            // The mac pulled with both copies there, and its deletion follows the teammate's.
            carry_pushes(&mac, 0);
            let _ = mac.device.pass().await;
            carry_pushes(&mac, usize::MAX);
            let (reached, release) = mac.device.wire.hold_next_pull(ScopeName::Team(other_team()));
            let meanwhile = async {
                reached.notified().await;
                ada.device.sync().await;
                release.notify_one();
            };
            tokio::join!(mac.device.sync(), meanwhile);
        } else {
            ada.device.sync().await;
        }

        passes(&[&mac, &ada]).await;

        assert_eq!(sqls(&mine(&ada).await), ["select 1"], "sent before {sent_before}");
        assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
        assert_eq!(texts(&mac).await, ["select 1"], "sent before {sent_before}");
        assert!(departed(&mac).is_empty() && departed(&ada).is_empty());
    }
}

// Two people each take the team's query for themselves: each has one, and neither puts it back in the team.
#[tokio::test]
async fn two_people_taking_one_query_each_keep_it() {
    let server = two_people();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;
    let ada = Mac::teammate(&server, teammate(), "dev_ada", dir.path()).await;
    ada.device.sync().await;

    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    run(&ada, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac, &ada]).await;

    assert_eq!(sql_in(&server, team(), 3), None);
    for held in [&mac, &ada] {
        assert_eq!(sqls(&mine(held).await), ["select 1"]);
        assert_eq!(texts(held).await.len(), 1);
        assert!(departed(held).is_empty() && moves(held).await.is_empty());
    }
}

// Offline since its move, one device sends its deletion long after the other checked.
#[tokio::test]
async fn a_deletion_sent_days_later_is_taken_back_when_the_other_copy_is_gone() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    run(&mini, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mini]).await;
    assert_eq!(sql_in(&server, team(), 3), None);
    let kept_waiting = departed(&mac).len();

    mac.device.sync().await;
    let shown = moves(&mac).await;
    passes(&[&mini, &mac]).await;

    assert_eq!(kept_waiting, 1);
    assert_eq!(came_back(&shown), [(MINE, ours())]);
    assert_eq!(sqls(&mine(&mac).await), ["select 1"]);
    assert_eq!(sqls(&mine(&mini).await), ["select 1"], "its deletion never went up");
    assert!(came_back(&moves(&mini).await).is_empty());
}

// Each deletion is taken before either device reads the other's.
#[tokio::test]
async fn two_deletions_taken_before_either_is_read_come_back() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let mac = mac_with(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    mini.device.sync().await;
    run(&mini, moving(theirs(), ours(), &[(QUERY, 3)])).await;
    // The mac's pulls end with both copies there, and it sends its deletion after the mini sent its own.
    carry_pushes(&mac, 0);
    let _ = mac.device.pass().await;
    carry_pushes(&mac, usize::MAX);
    let (reached, release) = mac.device.wire.hold_next_pull(ScopeName::Team(other_team()));
    let meanwhile = async {
        reached.notified().await;
        mini.device.sync().await;
        release.notify_one();
    };
    tokio::join!(mac.device.sync(), meanwhile);
    let gone = [sql_in(&server, team(), 3), sql_in(&server, other_team(), 3)];

    passes(&[&mac, &mini]).await;

    assert_eq!(gone, [None, None], "each copy was deleted on the server");
    assert!(!texts(&mac).await.is_empty());
    assert_eq!(texts(&mac).await, texts(&mini).await);
    assert!(departed(&mac).is_empty() && departed(&mini).is_empty());
}

// The undo deletes the team's copy, and the other device deletes the one the undo counts on.
#[tokio::test]
async fn an_undo_against_the_same_move_on_another_device_leaves_the_query() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    mac.device.sync().await;
    mini.device.sync().await;
    // The team took it and the answer was lost, so the mac's move still waits.
    mac.device.wire.lose_next_answer();
    run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    run(&mini, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let both = mac
        .device
        .sync
        .answer_query_move(answer(QueryMoveKeep::Source, None))
        .await
        .unwrap();

    passes(&[&mac, &mini]).await;

    assert!(!both);
    assert!(!texts(&mac).await.is_empty());
    assert_eq!(texts(&mac).await, texts(&mini).await);
}

// The query goes on to a third place while a device pulls. Pulled before the query got there, that place looks empty.
#[tokio::test]
async fn a_query_on_its_way_past_a_pull_is_never_dropped() {
    for held in [ScopeName::Personal, scope(), ScopeName::Team(other_team())] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
        mac.device.sync().await;
        let (reached, release) = mac.device.wire.hold_next_pull(held);
        let meanwhile = async {
            reached.notified().await;
            run(&mini, moving(ours(), theirs(), &[(QUERY, 3)])).await;
            mini.device.sync().await;
            mini.device.sync().await;
            release.notify_one();
        };

        tokio::join!(mac.device.sync(), meanwhile);
        passes(&[&mac, &mini]).await;

        assert_eq!(
            sql_in(&server, other_team(), 3).as_deref(),
            Some("select 1"),
            "{held:?}"
        );
        assert!(departed(&mac).is_empty() && departed(&mini).is_empty(), "{held:?}");
    }
}

// The text the other device wrote is in the copy it deleted last, so it is there or in what it kept.
#[tokio::test]
async fn a_text_edited_in_the_copy_the_other_device_deleted_is_kept() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    let opened = with_sql("select 1", "Revenue");
    let edited = TeamQuery {
        query: "select 'newer'".to_owned(),
        ..opened.clone()
    };
    let edit = TeamEdit {
        opened: Some(opened),
        edited,
    };
    let saved = mini.device.sync.save_team_queries(team(), Vec::new(), vec![edit]).await;
    // My Queries has the older text, which the move out does not write over, so the query goes to the other team.
    let out = run(&mini, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    run(&mini, moving(theirs(), ours(), &[(QUERY, 3)])).await;

    passes(&[&mini, &mac]).await;

    assert!(saved.is_ok());
    assert_eq!(out.moved, 1);
    assert!(texts(&mac).await.contains(&"select 'newer'".to_owned()));
    assert_eq!(texts(&mac).await, texts(&mini).await);
}

// The query came back here while the network took no push, and the other device's edit of the deleted copy went up first.
#[tokio::test]
async fn a_text_put_back_never_writes_over_one_that_arrived_meanwhile() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    mac.device.sync().await;
    server.delete_as_user(ScopeOwner::Team(team()), "library_query", &lower(3));
    carry_pushes(&mac, 0);
    let _ = mac.device.pass().await;
    let put_back = mine(&mac).await;
    mini.saved
        .saved_queries()
        .set_query(uuid(3), "select 'newer'")
        .await
        .unwrap();
    mini.device.sync().await;
    carry_pushes(&mac, usize::MAX);

    passes(&[&mac, &mini]).await;

    assert_eq!(sqls(&put_back), ["select 1"]);
    for mac in [&mac, &mini] {
        let mut both = texts(mac).await;
        both.sort();
        assert_eq!(both, ["select 'newer'", "select 1"]);
    }
}

// An organization's switch deletes every query on the server and none here.
#[tokio::test]
async fn sync_turned_off_and_on_by_a_policy_adds_no_copy() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with_query(&server, dir.path()).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    passes(&[&mac, &mini]).await;
    server.set_policies(Policies {
        personal_sync: false,
        ..Policies::default()
    });
    passes(&[&mac, &mini]).await;
    for (held, sql) in [(&mac, "select 'mac'"), (&mini, "select 'mini'")] {
        held.saved.saved_queries().set_query(uuid(3), sql).await.unwrap();
        held.device.sync().await;
    }
    server.set_policies(Policies::default());
    // Both read the organization's deletion before either sends its own copy.
    carry_pushes(&mini, 0);
    let _ = mini.device.pass().await;
    carry_pushes(&mini, usize::MAX);
    passes(&[&mac, &mini]).await;

    assert_eq!((mine(&mac).await.len(), mine(&mini).await.len()), (1, 1));
}

// Someone edited the query in the place it left while the deletion waited to go up.
#[tokio::test]
async fn an_edit_of_the_copy_a_move_deleted_brings_it_back_beside_the_moved_one() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    mini.saved
        .saved_queries()
        .set_query(uuid(3), "select 'newer'")
        .await
        .unwrap();

    passes(&[&mini, &mac]).await;

    assert_eq!(sqls(&mine(&mac).await), ["select 'newer'"]);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(departed(&mac).is_empty());
}

#[tokio::test]
async fn a_query_the_person_deletes_after_the_move_stays_deleted() {
    for sent in [false, true] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
        if sent {
            mac.device.sync().await;
        }
        let before = departed(&mac).len();

        // The call's own passes send what waits.
        carry_pushes(&mac, 0);
        let _ = mac
            .device
            .sync
            .remove_team_items(team(), vec![item(QUERY, lower(3))])
            .await;
        carry_pushes(&mac, usize::MAX);
        passes(&[&mac, &mini]).await;

        assert_eq!(before, 1);
        assert_eq!(sql_in(&server, team(), 3), None);
        assert!(
            texts(&mac).await.is_empty() && texts(&mini).await.is_empty(),
            "sent {sent}"
        );
        assert!(moves(&mac).await.is_empty());
        assert!(departed(&mac).is_empty());
    }
}

#[tokio::test]
async fn a_watched_deletion_holds_back_no_new_move_and_follows_the_query() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _mini) = moved_in_unsent(&server, dir.path()).await;
    let first = departed(&mac);

    let on = run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    let followed = departed(&mac);
    let home = run(&mac, moving(theirs(), MINE, &[(QUERY, 3)])).await;
    let back = departed(&mac);
    passes(&[&mac]).await;

    assert_eq!((first.len(), on.moved, home.moved), (1, 1, 1));
    let theirs = Some(ScopeName::Team(other_team()).wire());
    assert!(
        !followed.is_empty() && followed.iter().all(|gone| gone.relies_on == theirs),
        "{followed:?}"
    );
    assert!(
        back.iter().all(|gone| gone.relies_on.is_none() && gone.from.is_some()),
        "{back:?}"
    );
    assert_eq!(sqls(&mine(&mac).await), ["select 1"]);
    assert!(departed(&mac).is_empty() && rows(&mac).is_empty() && moves(&mac).await.is_empty());
}

// Two moves in a row leave two records of one query, and one text comes back for both.
#[tokio::test]
async fn a_query_that_came_back_and_is_deleted_again_stays_deleted() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    let first = departed(&mac).remove(0);
    run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    // As when no pull of the first team ended in between.
    let still = TeamLibraryDeparted {
        relies_on: Some(ScopeName::Team(other_team()).wire()),
        ..first
    };
    mac.store
        .update_ledger_blocking(|ledger| ledger.departed.insert(0, still))
        .unwrap();
    let records = departed(&mac).len();
    server.delete_as_user(ScopeOwner::Team(other_team()), "library_query", &lower(3));
    let mut put_back = Vec::new();
    for _ in 0..4 {
        if put_back.is_empty() {
            let _ = mac.device.pass().await;
            put_back = texts(&mac).await;
        }
    }
    let left = departed(&mac).len();

    let deleted = TeamLibrarySave {
        removed_items: vec![(QUERY, lower(3))],
        ..TeamLibrarySave::default()
    };
    mac.store
        .save_with_ledger_blocking(&scope().wire(), deleted, |_| {})
        .unwrap();
    passes(&[&mac, &mini]).await;

    assert_eq!(records, 2);
    assert_eq!(put_back, ["select 1"]);
    assert_eq!(texts(&mac).await, texts(&mini).await);
    assert!(texts(&mac).await.is_empty(), "it came back again");
    assert_eq!(left, 0);
    assert!(departed(&mac).is_empty());
}

// The team the query was in takes no writes any more, or is gone, so My Queries keeps the text.
#[tokio::test]
async fn a_query_whose_old_team_takes_no_writes_comes_back_to_my_queries() {
    for role in [Some(Role::Member), None] {
        let server = two_teams();
        plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
        let dir = tempfile::tempdir().unwrap();
        let mac = mac_with(&server, dir.path()).await;
        let done = run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
        mac.device.sync().await;
        server.set_role(team(), account(), role);
        server.delete_as_user(ScopeOwner::Team(other_team()), "library_query", &lower(3));

        passes(&[&mac]).await;

        assert_eq!(done.moved, 1);
        assert_eq!(sqls(&mine(&mac).await), ["select 1"], "{role:?}");
        assert_eq!(came_back(&moves(&mac).await), [(MINE, theirs())]);
        assert!(departed(&mac).is_empty());
    }
}

// What this device cannot read is not empty.
#[tokio::test]
async fn a_place_that_cannot_be_read_keeps_the_record_waiting() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _mini) = moved_in_unsent(&server, dir.path()).await;
    mac.device.sync().await;
    server.set_sealed_library(true);
    server.set_library(team(), Some(LibraryState::Sealed));
    *mac.device.keys.team_opens.lock().unwrap() = Some(false);

    let _ = mac.device.pass().await;
    let _ = mac.device.pass().await;
    let while_hidden = (departed(&mac).len(), mine(&mac).await.len());
    // The seat goes for good.
    server.set_role(team(), account(), None);
    passes(&[&mac]).await;

    assert_eq!(while_hidden, (1, 0));
    assert_eq!(sqls(&mine(&mac).await), ["select 1"]);
    assert!(departed(&mac).is_empty());
}

#[tokio::test]
async fn a_restart_or_a_death_between_the_files_loses_no_record() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_in_unsent(&server, dir.path()).await;
    run(&mini, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mini.device.sync().await;
    let record = departed(&mac);

    // The deletion was written down, and the app died before My Queries lost the query.
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    let after_restart = departed(&mac);
    passes(&[&mac, &mini]).await;

    assert_eq!((record.len(), &after_restart), (1, &record));
    assert_eq!(sqls(&mine(&mac).await), ["select 1"]);
    assert_eq!(sqls(&mine(&mini).await), ["select 1"]);
    assert!(departed(&mac).is_empty());
}

// Sign Out deletes the account's Team Library with the record in it. My Queries can go up to the next account, so a
// team's text stays with the team.
#[tokio::test]
async fn a_sign_out_keeps_the_text_that_left_my_queries_and_never_a_team_s() {
    for (from_team, sent) in [(false, false), (false, true), (true, false), (true, true)] {
        let server = two_teams();
        let dir = tempfile::tempdir().unwrap();
        let mac = if from_team {
            plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
            let mac = mac_with(&server, dir.path()).await;
            run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
            mac
        } else {
            moved_in_unsent(&server, dir.path()).await.0
        };
        if sent {
            mac.device.sync().await;
        }
        let record = departed(&mac).len();

        mac.sign_out();
        mac.device.stop.stop();
        mac.device.sync.delete_team_library_data().await.unwrap();

        let kept: Vec<&str> = if sent && !from_team {
            vec!["select 1"]
        } else {
            Vec::new()
        };
        assert_eq!(record, 1);
        assert_eq!(sqls(&mine(&mac).await), kept, "from_team {from_team}, sent {sent}");
        assert!(!mac.store.path().exists());
    }
}

// A deletion the team asks about is the person's to answer.
#[tokio::test]
async fn a_deletion_in_a_question_waits_for_its_answer() {
    let server = two_teams();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    run(&mac, moving(ours(), theirs(), &[(QUERY, 3)])).await;
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 'theirs'"));
    server.delete_as_user(ScopeOwner::Team(other_team()), "library_query", &lower(3));

    mac.device.sync().await;
    mac.device.sync().await;
    let asked = (mac.device.sync.conflicts().await.unwrap().len(), departed(&mac).len());
    let key = RecordKey::new(scope(), Kind::LibraryQuery, lower(3));
    resolve(&mac, key, ConflictChoice::KeepTheirs).await;
    passes(&[&mac]).await;

    assert_eq!(asked, (1, 1));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 'theirs'"));
    assert!(departed(&mac).is_empty());
}

#[tokio::test]
async fn a_folder_comes_back_with_the_query_in_it() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let filed = personal_query(3, "Revenue", "select 1", Some(1));
    save(&mac, vec![personal_folder(1, "Reports", None)], vec![filed]).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    mac.device.sync().await;
    run(&mac, moving(MINE, ours(), &[(FOLDER, 1)])).await;
    mini.device.sync().await;
    run(&mini, moving(ours(), MINE, &[(FOLDER, 1)])).await;
    mini.device.sync().await;

    passes(&[&mac, &mini]).await;

    for mac in [&mac, &mini] {
        let held = mac.saved.saved_queries().contents().await.unwrap();
        assert_eq!(held.folders.len(), 1);
        assert_eq!(held.queries[0].folder_id, Some(uuid(1)));
    }
}

// Turned off in TablePro Sync, My Queries are on this computer alone, and nothing goes up from them.
#[tokio::test]
async fn with_personal_queries_turned_off_a_move_out_and_back_ends_with_one_copy() {
    let off = |off: bool| SyncCategories {
        off: [Kind::SavedQuery, Kind::SavedQueryFolder]
            .into_iter()
            .filter(|_| off)
            .map(KindName::of)
            .collect(),
        passwords: true,
    };
    let server = two_teams();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = mac_with(&server, dir.path()).await;
    mac.device.sync.set_categories(off(true)).await.unwrap();

    let out = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac]).await;
    let watched = departed(&mac);
    let back = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    passes(&[&mac]).await;
    mac.device.sync.set_categories(off(false)).await.unwrap();
    passes(&[&mac]).await;

    assert_eq!((out.moved, back.moved), (1, 1));
    assert_eq!(watched, []);
    assert_eq!(texts(&mac).await, ["select 1"]);
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert!(departed(&mac).is_empty() && moves(&mac).await.is_empty());
}

// The team took the deletion, and a pass took off the copy it counted on. The app dies before it settled the record, and
// personal sync is off when it runs again.
#[tokio::test]
async fn a_query_a_pull_removed_before_personal_sync_was_turned_off_comes_back() {
    let server = two_teams();
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac]).await;
    let mini = Mac::new(&server, "dev_mini", dir.path()).await;
    mini.device.sync().await;
    mini.saved.saved_queries().delete(uuid(3)).await.unwrap();
    passes(&[&mini, &mac]).await;
    let removed = (mine(&mac).await.len(), sql_in(&server, team(), 3), departed(&mac).len());
    let gone = TeamLibraryDeparted {
        kind: QUERY,
        id: uuid(3).to_string(),
        from: Some(ScopeName::Team(team()).wire()),
        relies_on: None,
        fields: revenue("select 1"),
    };
    mac.store
        .update_ledger_blocking(|ledger| ledger.departed.push(gone))
        .unwrap();

    let mac = mac.reopen_with_sync_off(&server, "dev_mac", dir.path()).await;
    passes(&[&mac]).await;

    assert_eq!(removed, (0, None, 0));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(came_back(&moves(&mac).await), [(ours(), MINE)]);
    assert!(departed(&mac).is_empty());
}
