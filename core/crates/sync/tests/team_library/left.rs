// A team the account lost: what this person made and the team never took stays, everything else goes (0167).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::Value;
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{PassReason, SyncControl};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamEdit, TeamItemRef, TeamLibraryControl, TeamQuery, UnsentState};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use crate::harness::account;
use crate::moves::{mine, plant};
use crate::support::{Mac, lower, query, query_fields, scope, server_fields, team, team_server};
use crate::unsent::{port_waiting, waiting_fields};

const QUERY: TeamLibraryKind = TeamLibraryKind::Query;

fn sql(text: &str) -> Value {
    let mut fields = query_fields("Q", None);
    fields["query"] = text.into();
    fields
}

// The team has 3, 4 and 5. This device edited 3, deleted 4 and added 6, none of it sent.
async fn edit(mac: &Mac, server: &FakeServer) {
    for n in [3, 4, 5] {
        plant(server, team(), Kind::LibraryQuery, n, sql("select 'theirs'"));
    }
    mac.device.sync().await;
    mac.device.wire.offline.store(true, Ordering::SeqCst);
    let of = |n, text: &str| TeamQuery {
        query: text.to_owned(),
        ..query(n, "Q", None)
    };
    let edits = vec![
        TeamEdit {
            opened: Some(of(3, "select 'theirs'")),
            edited: of(3, "select 'mine'"),
        },
        TeamEdit {
            opened: None,
            edited: of(6, "select 'new'"),
        },
    ];
    mac.device
        .sync
        .save_team_queries(team(), Vec::new(), edits)
        .await
        .unwrap();
    let fourth = TeamItemRef {
        kind: QUERY,
        id: lower(4),
    };
    mac.device.sync.remove_team_items(team(), vec![fourth]).await.unwrap();
    mac.device.wire.offline.store(false, Ordering::SeqCst);
}

async fn lost(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    edit(&mac, server).await;
    server.set_role(team(), account(), None);
    mac.device.sync().await;
    mac
}

fn back(server: &FakeServer) {
    server.set_role(team(), account(), Some(Role::Editor));
}

async fn unsent(mac: &Mac) -> Vec<(String, bool, UnsentState)> {
    let edits = mac.device.sync.unsent_team_edits().await.unwrap();
    let mut out: Vec<_> = edits
        .into_iter()
        .map(|edit| (edit.item.id, edit.deletion, edit.state))
        .collect();
    out.sort_by(|one, other| one.0.cmp(&other.0));
    out
}

fn text(server: &FakeServer, n: u128) -> Option<Value> {
    server_fields(server, "library_query", &lower(n)).map(|fields| fields["query"].clone())
}

#[tokio::test]
async fn only_the_edits_the_team_never_took_stay_also_after_an_offline_start() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mut mac = lost(&server, dir.path()).await;
    let refused = UnsentState::Refused {
        code: "sync.team_library.unknown_team".to_owned(),
    };

    for offline in [false, true] {
        mac.device.wire.offline.store(offline, Ordering::SeqCst);
        assert_eq!(
            unsent(&mac).await,
            [(lower(3), false, refused.clone()), (lower(6), false, refused.clone())]
        );
        assert!(mac.store.teams_blocking().unwrap().is_empty());
        let file = std::fs::read_to_string(mac.store_file()).unwrap();
        assert!(file.contains("select 'mine'") && !file.contains("select 'theirs'"));
        mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    }
}

#[tokio::test]
async fn back_in_the_team_the_edits_go_up_and_nothing_else_changes_there() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = lost(&server, dir.path()).await;
    server.delete_as_user(ScopeOwner::Team(team()), "library_query", &lower(5));
    back(&server);

    for _ in 0..2 {
        mac.device.sync().await;
    }

    assert_eq!(unsent(&mac).await, []);
    assert_eq!(text(&server, 3).unwrap(), "select 'mine'");
    assert_eq!(
        text(&server, 4).unwrap(),
        "select 'theirs'",
        "the deletion went with the team"
    );
    assert_eq!(text(&server, 5), None, "a teammate deleted it meanwhile");
    assert_eq!(text(&server, 6).unwrap(), "select 'new'");
}

#[tokio::test]
async fn back_in_the_team_the_edits_wait_until_a_pass_gets_through() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = lost(&server, dir.path()).await;
    back(&server);

    mac.device.wire.cut_next_pull(scope());
    let _ = mac.device.pass().await;

    assert_eq!(
        unsent(&mac).await,
        [
            (lower(3), false, UnsentState::Waiting),
            (lower(6), false, UnsentState::Waiting)
        ]
    );

    for _ in 0..2 {
        mac.device.sync().await;
    }

    assert_eq!(unsent(&mac).await, []);
    assert_eq!(text(&server, 3).unwrap(), "select 'mine'");
    assert_eq!(text(&server, 6).unwrap(), "select 'new'");
}

#[tokio::test]
async fn an_edit_of_an_item_the_team_changed_or_deleted_meanwhile_asks_once_back() {
    for deleted in [false, true] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mac = lost(&server, dir.path()).await;
        if deleted {
            server.delete_as_user(ScopeOwner::Team(team()), "library_query", &lower(3));
        } else {
            plant(&server, team(), Kind::LibraryQuery, 3, sql("select 'newer'"));
        }
        back(&server);

        for _ in 0..2 {
            mac.device.sync().await;
        }

        assert_eq!(
            unsent(&mac).await,
            [(lower(3), false, UnsentState::Conflict)],
            "deleted {deleted}"
        );
        let theirs = (!deleted).then(|| Value::from("select 'newer'"));
        assert_eq!(text(&server, 3), theirs, "deleted {deleted}");
        assert_eq!(mac.device.sync.conflicts().await.unwrap().len(), 1, "deleted {deleted}");
    }
}

#[tokio::test]
async fn an_edit_copied_to_my_queries_is_no_longer_left() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = lost(&server, dir.path()).await;
    let third = TeamItemRef {
        kind: QUERY,
        id: lower(3),
    };

    let copied = mac
        .device
        .sync
        .copy_team_items(team(), vec![third.clone()])
        .await
        .unwrap();
    let again = mac.device.sync.copy_team_items(team(), vec![third]).await.unwrap();

    assert_eq!((copied.len(), again.len()), (1, 0));
    assert_eq!(mine(&mac).await, [("Q".to_owned(), "select 'mine'".to_owned())]);
    let left: Vec<String> = unsent(&mac).await.into_iter().map(|(id, _, _)| id).collect();
    assert_eq!(left, [lower(6)]);
}

#[tokio::test]
async fn edits_left_and_discarded_leave_nothing_of_the_team() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = lost(&server, dir.path()).await;

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();

    assert_eq!(unsent(&mac).await, []);
    assert!(mac.store.locals_blocking().unwrap().is_empty());
}

// A teammate's change waiting for this person, or refused by them, is the team's. It goes though an edit stays, and
// the team's own version isn't touched.
#[tokio::test]
async fn a_teammate_s_change_waiting_or_refused_goes_with_the_team() {
    for refused in [false, true] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mac = port_waiting(&server, dir.path()).await;
        edit(&mac, &server).await;
        assert_eq!(waiting_fields(&mac).await, ["/port"], "refused {refused}");
        if refused {
            mac.device.decide_record(&lower(7), false).await;
        }

        server.set_role(team(), account(), None);
        mac.device.sync().await;

        assert_eq!(waiting_fields(&mac).await, [""; 0], "refused {refused}");
        let left: Vec<String> = unsent(&mac).await.into_iter().map(|(id, _, _)| id).collect();
        assert_eq!(left, [lower(3), lower(6)], "refused {refused}");

        back(&server);
        for _ in 0..2 {
            mac.device.sync().await;
        }
        let port = server_fields(&server, "library_connection", &lower(7)).unwrap()["port"].clone();
        assert_eq!(port, 6000, "refused {refused}");
    }
}

// The library file is written and the app dies before, or right after, the team's rows go.
#[tokio::test]
async fn an_app_that_dies_while_a_team_goes_sends_no_deletion_and_keeps_the_edits() {
    for rows_gone in [false, true] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let (mac, crash) = Mac::crashing(&server, "dev_mac", dir.path()).await;
        edit(&mac, &server).await;
        server.set_role(team(), account(), None);
        let dies = if rows_gone {
            &crash.purges_nothing
        } else {
            &crash.forgets_no_scope
        };
        dies.store(true, Ordering::SeqCst);
        mac.device.sync().await;
        assert!(!dies.load(Ordering::SeqCst), "rows gone {rows_gone}");
        assert!(
            mac.store.local_blocking(&scope().wire()).unwrap().leaving,
            "rows gone {rows_gone}"
        );
        assert!(unsent(&mac).await.iter().all(|(_, deletion, _)| !deletion));
        back(&server);
        let mac = mac.reopen(&server, "dev_mac", dir.path()).await;

        for _ in 0..2 {
            mac.device.sync().await;
        }

        assert_eq!(unsent(&mac).await, [], "rows gone {rows_gone}");
        for (n, want) in [
            (3, "select 'mine'"),
            (4, "select 'theirs'"),
            (5, "select 'theirs'"),
            (6, "select 'new'"),
        ] {
            assert_eq!(text(&server, n).unwrap(), want, "rows gone {rows_gone}, {n}");
        }
    }
}

// The items are out of the library and the app died before the rows went, so the rows still say what the team had.
#[tokio::test]
async fn a_discard_while_a_team_goes_brings_nothing_of_it_back() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let (mac, crash) = Mac::crashing(&server, "dev_mac", dir.path()).await;
    edit(&mac, &server).await;
    server.set_role(team(), account(), None);
    crash.forgets_no_scope.store(true, Ordering::SeqCst);
    mac.device.sync().await;
    assert!(mac.store.local_blocking(&scope().wire()).unwrap().leaving);

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();

    assert!(mac.store.teams_blocking().unwrap().is_empty());
    mac.device.sync().await;
    assert_eq!(unsent(&mac).await, []);
    assert!(mac.store.teams_blocking().unwrap().is_empty());
    assert!(mac.store.locals_blocking().unwrap().is_empty());
}

// An app reads a team with no such time as not listed whole yet, so what a rejoin has not brought back is no deletion.
#[tokio::test]
async fn a_team_that_is_back_has_no_last_sync_until_it_was_read_whole() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    plant(&server, team(), Kind::LibraryQuery, 3, sql("select 1"));
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let synced = || mac.store.local_blocking(&scope().wire()).unwrap().synced_at_ms;
    mac.device.sync().await;
    let read = synced();

    server.set_role(team(), account(), None);
    mac.device.sync().await;
    let left = synced();
    server.set_role(team(), account(), Some(Role::Editor));
    mac.device.wire.offline.store(true, Ordering::SeqCst);
    let _ = mac.device.sync.run_pass(PassReason::Person).await;
    let cut_short = synced();
    mac.device.wire.offline.store(false, Ordering::SeqCst);
    mac.device.sync().await;

    assert!(read.is_some());
    assert_eq!((left, cut_short), (None, None));
    assert!(synced().is_some());
    assert_eq!(mac.items(QUERY).len(), 1);
}
