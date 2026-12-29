// Moves between a team and My Queries that iCloud carries, or nothing does (0157). The iCloud engine here is the one the
// apps run, so what it says of My Queries is what the service hears.

use std::path::Path;
use std::sync::Arc;

use tablepro_records::Kind;
use tablepro_sync::api::cloudkit::CloudKitFailure;
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::team_library::QueryMoveState;
use tablepro_sync_testing::{FakeCloudKit, FakeServer};

use crate::moves::{
    MINE, QUERY, carry_pushes, mine, moves, moving, ours, personal_query, plant, revenue, rows, run, save, sql_in,
};
use crate::support::{Mac, team, uuid};
use crate::two_devices::{came_back, departed, passes, sqls, texts, two_teams};

fn cloud() -> Arc<FakeCloudKit> {
    Arc::new(FakeCloudKit::signed_in("_user"))
}

async fn rounds(macs: &[&Mac]) {
    for _ in 0..4 {
        for mac in macs {
            mac.icloud_pass().await.unwrap();
            mac.device.sync().await;
        }
    }
}

fn blocked(code: &str) -> QueryMoveState {
    QueryMoveState::Blocked { code: code.to_owned() }
}

#[tokio::test]
async fn the_team_keeps_its_copy_until_icloud_has_one() {
    let (server, cloud) = (two_teams(), cloud());
    plant(&server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::on_icloud(&server, &cloud, "dev_mac", dir.path()).await;
    mac.icloud_pass().await.unwrap();

    let begun = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac.device.sync().await;
    let still = (moves(&mac).await, sql_in(&server, team(), 3).is_some());
    let offline = {
        cloud.fail_next(CloudKitFailure::Network);
        let failed = mac.icloud_pass().await;
        mac.device.sync().await;
        (failed.is_err(), sql_in(&server, team(), 3).is_some())
    };
    rounds(&[&mac]).await;

    assert_eq!((begun.moved, begun.waiting), (0, 1));
    assert_eq!(
        (&still.0[0].state, still.1),
        (&blocked("sync.team_library.not_in_icloud"), true)
    );
    assert_eq!(offline, (true, true));
    assert_eq!(cloud.record_names("_user").len(), 1);
    assert_eq!(sql_in(&server, team(), 3), None);
    assert_eq!(mine(&mac).await.len(), 1);
    assert!(rows(&mac).is_empty() && departed(&mac).is_empty());
}

// The team's deletion waits on this device, and iCloud has the query it counts on.
async fn moved_out_unsent(server: &Arc<FakeServer>, cloud: &Arc<FakeCloudKit>, dir: &Path) -> (Mac, Mac) {
    plant(server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let mac = Mac::on_icloud(server, cloud, "dev_mac", dir).await;
    let mini = Mac::on_icloud(server, cloud, "dev_mini", dir).await;
    mac.device.sync().await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    mac.icloud_pass().await.unwrap();
    carry_pushes(&mac, 0);
    let _ = mac.device.pass().await;
    mini.icloud_pass().await.unwrap();
    mini.device.sync().await;
    assert_eq!((texts(&mac).await.len(), texts(&mini).await.len()), (1, 2));
    assert_eq!(departed(&mac).len(), 1);
    (mac, mini)
}

// The mini sees both copies and deletes the one in iCloud, which the mac's own iCloud pass then takes off the mac.
#[tokio::test]
async fn a_query_an_icloud_pass_removed_is_not_one_the_person_deleted() {
    for (sent, fails) in [(false, false), (false, true), (true, false), (true, true)] {
        let (server, cloud) = (two_teams(), cloud());
        let dir = tempfile::tempdir().unwrap();
        let (mac, mini) = moved_out_unsent(&server, &cloud, dir.path()).await;
        run(&mini, moving(MINE, ours(), &[(QUERY, 3)])).await;
        rounds(&[&mini]).await;
        assert_eq!((cloud.record_names("_user").len(), departed(&mini).len()), (0, 0));

        // The pass takes the query off, and then has something to push.
        save(&mac, Vec::new(), vec![personal_query(4, "Costs", "select 4", None)]).await;
        if fails {
            cloud.fail_next_modify(CloudKitFailure::Network);
        }
        carry_pushes(&mac, if sent { usize::MAX } else { 0 });
        let passed = mac.icloud_pass().await;
        let _ = mac.device.pass().await;
        carry_pushes(&mac, usize::MAX);
        mac.device.sync().await;
        rounds(&[&mac, &mini]).await;

        assert_eq!(passed.is_err(), fails);
        for mac in [&mac, &mini] {
            let mut left = texts(mac).await;
            left.sort();
            assert_eq!(left, ["select 1", "select 4"], "sent {sent}, fails {fails}");
            assert!(departed(mac).is_empty(), "sent {sent}, fails {fails}");
        }
    }
}

// The team took the deletion, and the person unticks My Queries before the service heard what iCloud removed.
#[tokio::test]
async fn a_query_icloud_removed_before_my_queries_were_unticked_comes_back() {
    let (server, cloud) = (two_teams(), cloud());
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_out_unsent(&server, &cloud, dir.path()).await;
    run(&mini, moving(MINE, ours(), &[(QUERY, 3)])).await;
    rounds(&[&mini]).await;
    carry_pushes(&mac, usize::MAX);
    mac.device.sync().await;
    let taken = (sql_in(&server, team(), 3), departed(&mac).len());

    mac.icloud_pass().await.unwrap();
    let removed = mine(&mac).await.is_empty();
    mac.untick_my_queries();
    mac.icloud_pass().await.unwrap();
    rounds(&[&mac]).await;

    assert_eq!((taken, removed), ((None, 1), true));
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(came_back(&moves(&mac).await), [(ours(), MINE)]);
    assert!(departed(&mac).is_empty());
}

// What iCloud said before the team took the deletion does not settle it.
#[tokio::test]
async fn a_word_from_before_the_deletion_settles_nothing() {
    let (server, cloud) = (two_teams(), cloud());
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_out_unsent(&server, &cloud, dir.path()).await;
    let _ = mac.icloud_asked.take();
    carry_pushes(&mac, usize::MAX);
    for _ in 0..3 {
        mac.device.sync().await;
    }
    let waits = (departed(&mac).len(), sql_in(&server, team(), 3));
    let asked = mac.icloud_asked.take();
    // Deleted in iCloud by a device that saw the team's copy.
    mini.saved.saved_queries().delete(uuid(3)).await.unwrap();
    mini.icloud_pass().await.unwrap();
    rounds(&[&mac]).await;

    assert_eq!(waits, (1, None));
    assert_eq!(asked, Some(PassReason::Person), "a pass that begins after the deletion");
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(came_back(&moves(&mac).await), [(ours(), MINE)]);
    assert!(departed(&mac).is_empty());
}

#[tokio::test]
async fn a_move_out_of_my_queries_is_watched_until_icloud_took_the_deletion() {
    let (server, cloud) = (two_teams(), cloud());
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::on_icloud(&server, &cloud, "dev_mac", dir.path()).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;
    mac.icloud_pass().await.unwrap();

    let done = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    passes(&[&mac]).await;
    let watched = (departed(&mac).len(), cloud.record_names("_user").len());
    rounds(&[&mac]).await;

    assert_eq!(done.moved, 1);
    assert_eq!(watched, (1, 1));
    assert!(departed(&mac).is_empty() && cloud.record_names("_user").is_empty());
    assert_eq!(sql_in(&server, team(), 3).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn a_query_the_person_deletes_after_the_move_stays_deleted_in_icloud() {
    let (server, cloud) = (two_teams(), cloud());
    let dir = tempfile::tempdir().unwrap();
    let (mac, mini) = moved_out_unsent(&server, &cloud, dir.path()).await;

    mac.saved.saved_queries().delete(uuid(3)).await.unwrap();
    carry_pushes(&mac, usize::MAX);
    rounds(&[&mac, &mini]).await;

    assert!(texts(&mac).await.is_empty() && texts(&mini).await.is_empty());
    assert!(cloud.record_names("_user").is_empty());
    assert_eq!(sql_in(&server, team(), 3), None);
    assert!(departed(&mac).is_empty() && moves(&mac).await.is_empty());
}

#[tokio::test]
async fn with_sync_off_my_queries_need_no_word_from_icloud() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::sync_off(&server, "dev_mac", dir.path()).await;
    save(&mac, Vec::new(), vec![personal_query(3, "Revenue", "select 1", None)]).await;

    let into = run(&mac, moving(MINE, ours(), &[(QUERY, 3)])).await;
    let gone = mine(&mac).await;
    let out = run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac]).await;

    assert_eq!((into.moved, out.moved), (1, 1));
    assert!(gone.is_empty() && departed(&mac).is_empty());
    assert_eq!(sqls(&mine(&mac).await), ["select 1"]);
    assert_eq!(sql_in(&server, team(), 3), None);
}
