// A pull of TablePro Sync that takes a query off My Queries, and personal sync that is off before anything settles it. The
// query had left a team for My Queries, so the deletion there counted on the copy the pull takes off.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tablepro_records::Kind;
use tablepro_storage::TeamLibraryDeparted;
use tablepro_sync::api::control::{PassReason, SyncCategories, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use tablepro_sync::api::state::{BaseRow, Row, RowRange, Table};
use tablepro_sync::api::transport::DeletedReason;
use tablepro_sync::engine::QueryCarrier;
use tablepro_sync::service::ServiceMode;
use tablepro_sync_testing::FakeServer;

use crate::moves::{MINE, QUERY, mine, moves, moving, ours, personal_query, plant, revenue, run, save, sql_in};
use crate::support::{Mac, team, uuid};
use crate::two_devices::{came_back, departed, passes, two_teams};

const ROW: &str = "dev_mac";

// The query left the team for My Queries, and the other Mac deleted it there. This Mac has not pulled that yet.
async fn deleted_elsewhere(server: &Arc<FakeServer>, dir: &Path) -> (Mac, Arc<AtomicBool>) {
    plant(server, team(), Kind::LibraryQuery, 3, revenue("select 1"));
    let (mac, dies) = Mac::dying(server, ROW, dir).await;
    run(&mac, moving(ours(), MINE, &[(QUERY, 3)])).await;
    passes(&[&mac]).await;
    let mini = Mac::new(server, "dev_mini", dir).await;
    mini.device.sync().await;
    mini.saved.saved_queries().delete(uuid(3)).await.unwrap();
    passes(&[&mini]).await;
    assert_eq!((departed(&mac).len(), sql_in(server, team(), 3)), (0, None));
    (mac, dies)
}

// The record of the deletion in the team, as the pass that did not settle it leaves it.
fn owe(mac: &Mac) {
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
}

async fn pass(mac: &Mac) -> Result<(), SyncError> {
    mac.device.sync.run_pass(PassReason::Person).await.map(|_| ())
}

async fn pending(mac: &Mac) -> usize {
    mac.device.rows(RowRange::Table(Table::PendingBases)).await.len()
}

fn key() -> RecordKey {
    RecordKey::new(ScopeName::Personal, KindName::of(Kind::SavedQuery), uuid(3).to_string())
}

async fn assert_back_in_the_team(server: &Arc<FakeServer>, mac: &Mac) {
    assert_eq!(sql_in(server, team(), 3).as_deref(), Some("select 1"));
    assert_eq!(came_back(&moves(mac).await), [(ours(), MINE)]);
    assert!(departed(mac).is_empty());
}

#[tokio::test]
async fn a_query_a_pull_removed_before_personal_sync_was_turned_off_comes_back() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = deleted_elsewhere(&server, dir.path()).await;
    passes(&[&mac]).await;
    let left = (mine(&mac).await.len(), pending(&mac).await);
    owe(&mac);

    let mac = mac.reopen_with_sync_off(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert_eq!(left, (0, 0));
    assert_back_in_the_team(&server, &mac).await;
}

#[tokio::test]
async fn a_query_a_pull_was_removing_as_personal_sync_was_turned_off_comes_back() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = deleted_elsewhere(&server, dir.path()).await;
    let sync = Arc::clone(&mac.device.sync);
    *mac.on_removal.lock().unwrap() = Some(Box::new(move || {
        tokio::spawn(async move { sync.set_mode(ServiceMode::TeamsOnly).await });
        true
    }));

    let stopped = pass(&mac).await;
    let left = (mine(&mac).await.len(), pending(&mac).await);
    owe(&mac);
    let mac = mac.reopen_with_sync_off(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert!(matches!(stopped, Err(SyncError::Cancelled)), "{stopped:?}");
    assert_eq!(left, (0, 1));
    assert_back_in_the_team(&server, &mac).await;
}

#[tokio::test]
async fn a_query_a_pull_removed_as_the_app_ended_comes_back_with_personal_sync_off() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, dies) = deleted_elsewhere(&server, dir.path()).await;
    *mac.on_removal.lock().unwrap() = Some(Box::new(move || {
        dies.store(true, Ordering::SeqCst);
        true
    }));

    let ended = pass(&mac).await;
    let left = (mine(&mac).await.len(), pending(&mac).await);
    owe(&mac);
    let mac = mac.reopen_with_sync_off(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert!(matches!(ended, Err(SyncError::State(_))), "{ended:?}");
    assert_eq!(left, (0, 1));
    assert_back_in_the_team(&server, &mac).await;
}

#[tokio::test]
async fn a_query_a_pull_removed_as_the_app_ended_comes_back_with_my_queries_turned_off() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, dies) = deleted_elsewhere(&server, dir.path()).await;
    *mac.on_removal.lock().unwrap() = Some(Box::new(move || {
        dies.store(true, Ordering::SeqCst);
        true
    }));

    let ended = pass(&mac).await;
    owe(&mac);
    let mac = mac.reopen(&server, ROW, dir.path()).await;
    let off = SyncCategories {
        off: [Kind::SavedQuery, Kind::SavedQueryFolder].map(KindName::of).into(),
        passwords: true,
    };
    mac.device.sync.set_categories(off).await.unwrap();
    passes(&[&mac]).await;

    assert!(matches!(ended, Err(SyncError::State(_))), "{ended:?}");
    assert_back_in_the_team(&server, &mac).await;
}

// The app ended before the store write, so the query is still here. The pull takes it off once personal sync is on.
#[tokio::test]
async fn a_query_a_pull_was_about_to_remove_is_watched_until_it_goes() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = deleted_elsewhere(&server, dir.path()).await;
    *mac.on_removal.lock().unwrap() = Some(Box::new(|| false));

    let ended = pass(&mac).await;
    let left = (mine(&mac).await.len(), pending(&mac).await);
    owe(&mac);
    let mac = mac.reopen_with_sync_off(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;
    let watched = (mine(&mac).await.len(), departed(&mac).len());
    let mac = mac.reopen(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert!(ended.is_err());
    assert_eq!((left, watched), ((1, 1), (1, 1)));
    assert_eq!((mine(&mac).await.len(), pending(&mac).await), (0, 0));
    assert_back_in_the_team(&server, &mac).await;
}

// The next pull settles the row a cut left, also when the server no longer names the query. Kept, it would make the
// person's own deletion of the same query later read as the pull's.
#[tokio::test]
async fn a_removal_a_pull_left_is_over_after_the_next_whole_pull() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, ROW, dir.path()).await;
    save(&mac, vec![], vec![personal_query(3, "Revenue", "select 1", None)]).await;
    passes(&[&mac]).await;
    let removal = BaseRow {
        key: key(),
        tag: ChangeTag::Service("9".to_owned()),
        version: Some(9),
        revision: Some(9),
        epoch: None,
        deleted: Some(DeletedReason::User),
        fields: None,
        created_ms: None,
    };
    let mut txn = mac.device.state.begin().await.unwrap();
    txn.put(Row::PendingBase(removal)).await.unwrap();
    txn.commit().await.unwrap();

    mac.device.sync().await;
    let left = pending(&mac).await;
    mac.saved.saved_queries().delete(uuid(3)).await.unwrap();
    owe(&mac);
    let mac = mac.reopen_with_sync_off(&server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert_eq!(left, 0);
    assert_eq!(sql_in(&server, team(), 3), None);
    assert!(departed(&mac).is_empty() && moves(&mac).await.is_empty());
}

// The person moved from iCloud to TablePro Sync and then turned sync off. The old iCloud file still names the query.
#[tokio::test]
async fn an_old_icloud_file_does_not_hide_what_tablepro_sync_removed_later() {
    let server = two_teams();
    let dir = tempfile::tempdir().unwrap();
    let (mac, _) = deleted_elsewhere(&server, dir.path()).await;
    passes(&[&mac]).await;
    owe(&mac);
    let carrier = QueryCarrier::this_computer(true);
    let named = BaseRow {
        key: key(),
        tag: ChangeTag::CloudKit(vec![1]),
        version: None,
        revision: None,
        epoch: None,
        deleted: None,
        fields: Some(revenue("select 1")),
        created_ms: None,
    };
    carrier.last_file(vec![named], BTreeSet::new());

    let mac = mac.reopen_carried_by(carrier, &server, ROW, dir.path()).await;
    passes(&[&mac]).await;

    assert_back_in_the_team(&server, &mac).await;
}
