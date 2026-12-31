use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::RecordKey;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecrets, UnsentState};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use crate::harness::account;
use crate::moves::plant;
use crate::support::{Mac, item, lower, owner, query, query_fields, scope, server_fields, team, team_server, uuid};

#[tokio::test]
async fn an_edit_that_could_not_go_up_survives_a_quit_and_goes_up_after_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device.wire.drop_next_push();
    mac.device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Q", None)])
        .await
        .unwrap();
    let before = mac.device.sync.unsent_team_edits().await.unwrap();

    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    let after_quit = mac.device.sync.unsent_team_edits().await.unwrap();
    mac.device.sync().await;

    assert_eq!(before.len(), 1);
    assert_eq!(before[0].item, item(TeamLibraryKind::Query, lower(3)));
    assert_eq!(before[0].name.as_deref(), Some("Q"));
    assert_eq!(before[0].state, UnsentState::Pending);
    assert_eq!(after_quit, before);
    assert_eq!(
        server_fields(&server, "library_query", &lower(3)),
        Some(query_fields("Q", None))
    );
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_discard_puts_back_the_team_s_copy_and_sends_nothing() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Q", None)])
        .await
        .unwrap();
    mac.device.wire.drop_next_push();
    mac.device
        .sync
        .publish_team_saved_queries(
            team(),
            Vec::new(),
            vec![query(3, "Renamed", None), query(4, "New", None)],
        )
        .await
        .unwrap();
    let listed = mac.device.sync.unsent_team_edits().await.unwrap();

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();
    let report = mac.device.sync().await;

    assert_eq!(listed.len(), 2);
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
    assert_eq!(report.pushed, 0);
    assert_eq!(mac.items(TeamLibraryKind::Query), [(lower(3), query_fields("Q", None))]);
    assert_eq!(
        server_fields(&server, "library_query", &lower(3)),
        Some(query_fields("Q", None))
    );
    assert!(server.stored(owner(), "library_query", &lower(4)).is_none());
}

#[tokio::test]
async fn a_discard_and_the_list_still_answer_after_the_sign_in_ended() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device.wire.drop_next_push();
    mac.device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Q", None)])
        .await
        .unwrap();

    mac.sign_out();
    let listed = mac.device.sync.unsent_team_edits().await.unwrap();
    mac.device.sync.discard_team_edits(None).await.unwrap();

    assert_eq!(listed.len(), 1);
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
    assert!(mac.items(TeamLibraryKind::Query).is_empty());
}

#[tokio::test]
async fn status_names_the_last_pull_a_lapsed_team_s_pull_only_and_a_member_s_read_only_role() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let before = mac.device.sync.team_scope_status().await.unwrap();
    mac.device.clock.advance(5_000);
    mac.device.sync().await;
    let synced = mac.device.sync.team_scope_status().await.unwrap();

    server.set_lapsed(true);
    mac.device.sync().await;
    let lapsed = mac.device.sync.team_scope_status().await.unwrap();
    let queued = mac
        .device
        .sync
        .publish_team_saved_queries(team(), Vec::new(), vec![query(3, "Q", None)])
        .await
        .unwrap();
    server.set_lapsed(false);
    server.set_role(team(), crate::harness::account(), Some(Role::Member));
    mac.device.sync().await;
    let member = mac.device.sync.team_scope_status().await.unwrap();

    assert!(before.is_empty());
    assert_eq!(synced[0].last_synced_ms, Some(5_000));
    assert!(!synced[0].pull_only && !synced[0].write_forbidden);
    assert!(lapsed[0].pull_only);
    assert_eq!(queued.unsent, 1);
    assert_eq!(queued.problem.as_deref(), Some("sync.team_library.pull_only"));
    assert!(member[0].write_forbidden);
}

fn shop(host: &str, port: u16) -> TeamConnection {
    TeamConnection {
        id: uuid(7),
        settings: json!({"name": "Shop", "type": "PostgreSQL", "host": host, "port": port}),
        secrets: TeamSecrets::Keep,
    }
}

// This Mac moved the port while offline and quit; another Mac moved it elsewhere and the host too before this one came
// back (E2E F37).
async fn moved_while_closed(server: &Arc<FakeServer>, dir: &std::path::Path) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    let mini = Mac::new(server, "dev_mini", dir).await;
    mac.device
        .sync
        .publish_team_connections(team(), vec![shop("db", 5432)])
        .await
        .unwrap();
    mini.device.sync().await;
    for approval in mini.device.sync.approvals().await.unwrap() {
        mini.device
            .sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
    mac.device.wire.drop_next_push();
    let queued = mac
        .device
        .sync
        .publish_team_connections(team(), vec![shop("db", 6000)])
        .await
        .unwrap();
    assert_eq!(queued.unsent, 1, "{queued:?}");
    let mac = mac.reopen(server, "dev_mac", dir).await;
    mini.device
        .sync
        .publish_team_connections(team(), vec![shop("db2", 56432)])
        .await
        .unwrap();
    mac.device.sync().await;
    mac
}

fn port(fields: Option<Value>) -> Option<Value> {
    fields.and_then(|fields| fields.get("port").cloned())
}

// The port both moved is Keep Mine or Keep Theirs only, never a review item as well, whose Reject would keep this Mac's
// port to itself; the host only the other Mac moved still waits in the review.
#[tokio::test]
async fn an_edit_kept_over_a_quit_meets_a_newer_value_as_a_conflict_and_keep_mine_sends_it() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = moved_while_closed(&server, dir.path()).await;
    let open = mac.device.sync.conflicts().await.unwrap();
    let waiting: Vec<String> = mac
        .device
        .sync
        .approvals()
        .await
        .unwrap()
        .into_iter()
        .flat_map(|approval| approval.fields)
        .map(|field| field.field)
        .collect();
    let held = port(mac.items(TeamLibraryKind::Connection).pop().map(|(_, fields)| fields));

    let key = RecordKey::new(scope(), Kind::LibraryConnection, lower(7));
    crate::support::resolve(&mac, key, ConflictChoice::KeepMine).await;
    mac.device.sync().await;

    assert_eq!(open.len(), 1);
    assert_eq!(open[0].fields, ["port"]);
    assert_eq!(waiting, ["/host"]);
    assert_eq!(held, Some(json!(6000)));
    assert_eq!(
        server_fields(&server, "library_connection", &lower(7)),
        Some(json!({"name": "Shop", "type": "PostgreSQL", "host": "db2", "port": 6000}))
    );
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

// Keep Theirs answers for the port the sheet showed, so nothing about it is left to review.
#[tokio::test]
async fn keep_theirs_on_an_edit_kept_over_a_quit_takes_the_newer_value_with_nothing_left_to_review() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = moved_while_closed(&server, dir.path()).await;

    let key = RecordKey::new(scope(), Kind::LibraryConnection, lower(7));
    crate::support::resolve(&mac, key, ConflictChoice::KeepTheirs).await;
    let report = mac.device.sync().await;
    let waiting: Vec<String> = mac
        .device
        .sync
        .approvals()
        .await
        .unwrap()
        .into_iter()
        .flat_map(|approval| approval.fields)
        .map(|field| field.field)
        .collect();

    assert_eq!(report.pushed, 0);
    assert_eq!(waiting, ["/host"]);
    assert_eq!(
        port(mac.items(TeamLibraryKind::Connection).pop().map(|(_, fields)| fields)),
        Some(json!(56432))
    );
    assert_eq!(
        server_fields(&server, "library_connection", &lower(7)),
        Some(json!({"name": "Shop", "type": "PostgreSQL", "host": "db2", "port": 56432}))
    );
    assert!(mac.device.sync.conflicts().await.unwrap().is_empty());
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

// A publish while the conflict waits becomes its side, and the store keeps this Mac's port rather than the team's,
// which no one approved here.
#[tokio::test]
async fn a_publish_while_the_port_conflict_waits_keeps_this_mac_s_port_in_the_store() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = moved_while_closed(&server, dir.path()).await;

    let newer = mac
        .device
        .sync
        .publish_team_connections(team(), vec![shop("db", 6100)])
        .await
        .unwrap();
    let held = port(mac.items(TeamLibraryKind::Connection).pop().map(|(_, fields)| fields));
    let waiting = waiting_fields(&mac).await;
    let key = RecordKey::new(scope(), Kind::LibraryConnection, lower(7));
    crate::support::resolve(&mac, key, ConflictChoice::KeepMine).await;
    mac.device.sync().await;

    assert_eq!(newer.conflicts, 1, "{newer:?}");
    assert_eq!(held, Some(json!(6100)));
    assert!(waiting.is_empty(), "{waiting:?}");
    assert_eq!(
        port(server_fields(&server, "library_connection", &lower(7))),
        Some(json!(6100))
    );
}

async fn waiting_fields(mac: &Mac) -> Vec<String> {
    mac.device
        .sync
        .approvals()
        .await
        .unwrap()
        .into_iter()
        .flat_map(|approval| approval.fields)
        .map(|field| field.field)
        .collect()
}

// A discard was never shown the team's values, so the moved port and host wait in the review and nothing goes up.
#[tokio::test]
async fn a_discard_of_the_conflicted_edit_leaves_the_team_s_destination_to_the_review() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = moved_while_closed(&server, dir.path()).await;

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();
    let report = mac.device.sync().await;

    assert_eq!(report.pushed, 0);
    assert_eq!(waiting_fields(&mac).await, ["/host", "/port"]);
    assert!(mac.device.sync.conflicts().await.unwrap().is_empty());
    assert_eq!(
        server_fields(&server, "library_connection", &lower(7)),
        Some(json!({"name": "Shop", "type": "PostgreSQL", "host": "db2", "port": 56432}))
    );
}

// The other Mac moved the port, which waits in this Mac's review while its store keeps 5432.
async fn port_waiting(server: &Arc<FakeServer>, dir: &std::path::Path) -> Mac {
    let mac = Mac::new(server, "dev_mac", dir).await;
    let mini = Mac::new(server, "dev_mini", dir).await;
    mac.device
        .sync
        .publish_team_connections(team(), vec![shop("db", 5432)])
        .await
        .unwrap();
    mini.device.sync().await;
    for approval in mini.device.sync.approvals().await.unwrap() {
        mini.device
            .sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
    mini.device
        .sync
        .publish_team_connections(team(), vec![shop("db", 6000)])
        .await
        .unwrap();
    mac.device.sync().await;
    assert_eq!(waiting_fields(&mac).await, ["/port"]);
    mac
}

fn held_port(mac: &Mac) -> Option<Value> {
    port(mac.items(TeamLibraryKind::Connection).pop().map(|(_, fields)| fields))
}

// The person's own publish of the port after the team's waits is theirs to send, and once the team takes it the review
// has nothing left to ask.
#[tokio::test]
async fn a_port_published_while_the_team_s_waits_in_the_review_goes_up_and_ends_it() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = port_waiting(&server, dir.path()).await;

    let published = mac
        .device
        .sync
        .publish_team_connections(team(), vec![shop("db", 7000)])
        .await
        .unwrap();
    mac.device.sync().await;

    assert_eq!((published.edits, published.unsent), (1, 0), "{published:?}");
    assert_eq!(
        port(server_fields(&server, "library_connection", &lower(7))),
        Some(json!(7000))
    );
    assert_eq!(held_port(&mac), Some(json!(7000)));
    assert!(waiting_fields(&mac).await.is_empty());
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

// Reject keeps 5432 on this Mac alone; the person's later publish of another port still goes up.
#[tokio::test]
async fn a_port_published_after_rejecting_the_team_s_goes_up() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = port_waiting(&server, dir.path()).await;
    let shown = mac.device.sync.approvals().await.unwrap().remove(0);
    mac.device
        .sync
        .decide_record_approval(shown.key, shown.digest, false)
        .await
        .unwrap();
    mac.device.sync().await;
    let kept_back = port(server_fields(&server, "library_connection", &lower(7)));

    mac.device
        .sync
        .publish_team_connections(team(), vec![shop("db", 7000)])
        .await
        .unwrap();
    mac.device.sync().await;

    assert_eq!(kept_back, Some(json!(6000)));
    assert_eq!(
        port(server_fields(&server, "library_connection", &lower(7))),
        Some(json!(7000))
    );
    assert!(waiting_fields(&mac).await.is_empty());
}

// A discard puts back the port the review held back, never the team's, which still waits for the person.
#[tokio::test]
async fn a_discard_of_a_port_published_over_a_waiting_one_puts_back_the_one_the_review_held() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = port_waiting(&server, dir.path()).await;
    mac.device.wire.drop_next_push();
    let queued = mac
        .device
        .sync
        .publish_team_connections(team(), vec![shop("db", 7000)])
        .await
        .unwrap();

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();
    let report = mac.device.sync().await;

    assert_eq!(queued.unsent, 1, "{queued:?}");
    assert_eq!(report.pushed, 0);
    assert_eq!(held_port(&mac), Some(json!(5432)));
    assert_eq!(waiting_fields(&mac).await, ["/port"]);
    assert_eq!(
        port(server_fields(&server, "library_connection", &lower(7))),
        Some(json!(6000))
    );
}

// Refusing the team's port after publishing another keeps the one the review held back: a discard of the publish puts
// that one back, never the team's, which no one approved here.
#[tokio::test]
async fn a_discard_after_refusing_the_team_s_port_over_a_published_one_puts_back_the_held_one() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let mac = port_waiting(&server, dir.path()).await;
    mac.device.wire.drop_next_push();
    mac.device
        .sync
        .publish_team_connections(team(), vec![shop("db", 7000)])
        .await
        .unwrap();
    let shown = mac.device.sync.approvals().await.unwrap().remove(0);
    mac.device
        .sync
        .decide_record_approval(shown.key, shown.digest, false)
        .await
        .unwrap();

    mac.device.sync.discard_team_edits(Some(team())).await.unwrap();
    let report = mac.device.sync().await;

    assert_eq!(report.pushed, 0);
    assert_eq!(held_port(&mac), Some(json!(5432)));
    assert!(waiting_fields(&mac).await.is_empty());
    assert_eq!(
        port(server_fields(&server, "library_connection", &lower(7))),
        Some(json!(6000))
    );
}

// The app died while a team the account lost went: its rows in the state file are gone, its items are not.
async fn cut_off_while_a_lost_team_went(server: &Arc<FakeServer>, dir: &Path) -> Mac {
    for n in [3, 4] {
        plant(server, team(), Kind::LibraryQuery, n, query_fields("Q", None));
    }
    let (mac, dies) = Mac::dying_before_purge(server, "dev_mac", dir).await;
    mac.device.sync().await;
    assert_eq!(mac.items(TeamLibraryKind::Query).len(), 2);
    server.set_role(team(), account(), None);
    dies.store(true, Ordering::SeqCst);
    mac.device.sync().await;
    assert!(
        !dies.load(Ordering::SeqCst),
        "the pass never came to the lost team's rows"
    );
    assert_eq!(mac.items(TeamLibraryKind::Query).len(), 2);
    mac.reopen(server, "dev_mac", dir).await
}

#[tokio::test]
async fn a_lost_team_cut_off_while_it_went_goes_in_the_next_pass() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = cut_off_while_a_lost_team_went(&server, dir.path()).await;

    mac.device.sync().await;

    assert!(mac.items(TeamLibraryKind::Query).is_empty());
    assert!(mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lost_team_cut_off_while_it_went_brings_back_nothing_a_teammate_deleted() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = cut_off_while_a_lost_team_went(&server, dir.path()).await;
    server.delete_as_user(ScopeOwner::Team(team()), "library_query", &lower(4));
    server.set_role(team(), account(), Some(Role::Editor));

    let report = mac.device.sync().await;

    assert_eq!(report.pushed, 0);
    assert_eq!(mac.items(TeamLibraryKind::Query), [(lower(3), query_fields("Q", None))]);
    assert_eq!(server_fields(&server, "library_query", &lower(4)), None);
}
