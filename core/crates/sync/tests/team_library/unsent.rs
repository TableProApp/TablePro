use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecrets, UnsentState};
use tablepro_sync::service::PassReport;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use crate::harness::account;
use crate::moves::{self, plant};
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

pub async fn waiting_fields(mac: &Mac) -> Vec<String> {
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
pub async fn port_waiting(server: &Arc<FakeServer>, dir: &std::path::Path) -> Mac {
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

fn other_team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00AB))
}

struct CutOff {
    server: Arc<FakeServer>,
    mac: Mac,
    // Fails the next purge once set.
    fails: Arc<AtomicBool>,
    _dir: tempfile::TempDir,
}

// The app died while the first of two teams the account lost went: its items and its rows are gone, its
// mark isn't. A query of My Queries waits to go up.
async fn cut_off_while_lost_teams_went() -> CutOff {
    let server = team_server(Role::Editor);
    server.add_team(other_team(), &[(account(), Role::Editor)]);
    let dir = tempfile::tempdir().unwrap();
    for n in [3, 4] {
        plant(&server, team(), Kind::LibraryQuery, n, query_fields("Q", None));
    }
    plant(
        &server,
        other_team(),
        Kind::LibraryQuery,
        5,
        query_fields("Other", None),
    );
    let (mac, crash) = Mac::crashing(&server, "dev_mac", dir.path()).await;
    let fails = Arc::clone(&crash.purges_nothing);
    mac.device.sync().await;
    assert_eq!((held(&mac, team()), held(&mac, other_team())), (2, 1));
    for lost in [team(), other_team()] {
        server.set_role(lost, account(), None);
    }
    fails.store(true, Ordering::SeqCst);
    mac.device.sync().await;
    assert!(
        !fails.load(Ordering::SeqCst),
        "the pass never came to the lost team's rows"
    );
    assert_eq!((held(&mac, team()), held(&mac, other_team())), (0, 1));
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    moves::save(
        &mac,
        Vec::new(),
        vec![moves::personal_query(9, "Mine", "select 9", None)],
    )
    .await;
    CutOff {
        server,
        mac,
        fails,
        _dir: dir,
    }
}

fn held(mac: &Mac, team: TeamId) -> usize {
    let team = mac.store.team_blocking(&ScopeName::Team(team).wire()).unwrap();
    team.map_or(0, |team| team.items.len())
}

fn back_without_the_fourth(server: &FakeServer) {
    server.delete_as_user(ScopeOwner::Team(team()), "library_query", &lower(4));
    server.set_role(team(), account(), Some(Role::Editor));
}

// The pass that couldn't finish the lost team sent My Queries and left the teams for the next one.
async fn assert_only_the_teams_waited(cut: &CutOff, report: &PassReport) {
    let waited: Vec<ScopeName> = report.skipped.iter().map(|(scope, _)| *scope).collect();
    assert_eq!(waited, [ScopeName::Team(team())]);
    assert_eq!(
        (report.pushed, report.reached.contains(&ScopeName::Personal)),
        (1, true)
    );
    assert_eq!(server_fields(&cut.server, "library_query", &lower(4)), None);

    let next = cut.mac.device.sync().await;

    assert_eq!((next.pushed, next.skipped.len()), (0, 0));
    assert_eq!(
        cut.mac.items(TeamLibraryKind::Query),
        [(lower(3), query_fields("Q", None))]
    );
    assert_eq!(held(&cut.mac, other_team()), 0);
    assert_eq!(server_fields(&cut.server, "library_query", &lower(4)), None);
}

#[tokio::test]
async fn lost_teams_cut_off_while_they_went_go_in_the_next_pass() {
    let cut = cut_off_while_lost_teams_went().await;

    cut.mac.device.sync().await;

    assert_eq!((held(&cut.mac, team()), held(&cut.mac, other_team())), (0, 0));
    assert!(cut.mac.device.sync.unsent_team_edits().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lost_team_cut_off_while_it_went_brings_back_nothing_a_teammate_deleted() {
    let cut = cut_off_while_lost_teams_went().await;
    back_without_the_fourth(&cut.server);

    let report = cut.mac.device.sync().await;

    assert_eq!(report.pushed, 1, "My Queries alone");
    assert_eq!(
        cut.mac.items(TeamLibraryKind::Query),
        [(lower(3), query_fields("Q", None))]
    );
    assert_eq!(server_fields(&cut.server, "library_query", &lower(4)), None);
}

// As while a virus scanner holds the file.
#[tokio::test]
async fn a_library_file_that_does_not_read_once_keeps_only_the_teams_out_of_the_pass() {
    let cut = cut_off_while_lost_teams_went().await;
    back_without_the_fourth(&cut.server);
    let file = cut.mac.store_file();
    let whole = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"held").unwrap();
    *cut.mac.device.wire.on_next_poll.lock().unwrap() = Some(Box::new(move || std::fs::write(&file, &whole).unwrap()));

    let report = cut.mac.device.sync().await;

    assert_only_the_teams_waited(&cut, &report).await;
}

#[tokio::test]
async fn a_lost_team_whose_drop_fails_again_keeps_only_the_teams_out_of_the_pass() {
    let cut = cut_off_while_lost_teams_went().await;
    back_without_the_fourth(&cut.server);
    cut.fails.store(true, Ordering::SeqCst);

    let report = cut.mac.device.sync().await;

    assert!(!cut.fails.load(Ordering::SeqCst));
    assert_only_the_teams_waited(&cut, &report).await;
}

// A lost team's row that couldn't go yet still says this device may write there, and so does the server once the account
// is back.
#[tokio::test]
async fn a_team_still_going_takes_no_edit() {
    for offline in [true, false] {
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let (mac, crash) = Mac::crashing(&server, "dev_mac", dir.path()).await;
        mac.device.sync().await;
        let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
        mac.device.wire.offline.store(offline, Ordering::SeqCst);
        mac.store
            .update_local_blocking(&scope().wire(), |local| local.leaving = true)
            .unwrap();
        crash.forgets_no_scope.store(true, Ordering::SeqCst);

        let refused = mac
            .device
            .sync
            .publish_team_saved_queries(team(), Vec::new(), vec![query(6, "Late", None)])
            .await
            .unwrap_err();

        assert!(!crash.forgets_no_scope.load(Ordering::SeqCst), "offline {offline}");
        assert_eq!(refused.code(), "sync.team_library.unknown_team", "offline {offline}");
        assert!(mac.items(TeamLibraryKind::Query).is_empty(), "offline {offline}");
    }
}
