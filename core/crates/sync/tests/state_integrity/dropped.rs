// A change whose caller is dropped after the device store took one of its writes, as a closed service drops its pass
// (E2E F2), runs to its end, and the next open finds the file fresh.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use tablepro_sync::api::device_store::{DeviceItem, HostDeviceStore};
use tablepro_sync::api::error::StateError;
use tablepro_sync::api::ids::DeviceRowId;
use tablepro_sync::api::state::{Opened, Row, RowKey, StateFiles, StateIdentity, StateStore, StoreRow};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::FakeDeviceStore;
use uuid::Uuid;

use super::support::{get, identity, is_root, put};

type Matches = fn(&DeviceItem) -> bool;

fn is_mac_key(item: &DeviceItem) -> bool {
    matches!(item, DeviceItem::StateMacKey { .. })
}

fn store_row(store: &str) -> Row {
    Row::Store(StoreRow {
        store: store.to_owned(),
        generation: Uuid::from_u128(9),
        sequence: 4,
    })
}

fn on_row(row: &str) -> StateIdentity {
    match identity() {
        StateIdentity::Service {
            origin,
            sign_in,
            account,
            ..
        } => StateIdentity::Service {
            origin,
            sign_in,
            account,
            device_row: DeviceRowId(row.to_owned()),
        },
        icloud @ StateIdentity::ICloud { .. } => icloud,
    }
}

struct Device {
    _dir: tempfile::TempDir,
    store: Arc<FakeDeviceStore>,
    files: SqliteStateFiles,
}

impl Device {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeDeviceStore::new());
        let files = SqliteStateFiles::at(dir.path().to_path_buf(), Arc::clone(&store) as Arc<dyn HostDeviceStore>);
        Self {
            _dir: dir,
            store,
            files,
        }
    }

    // Drops `change` while the device store holds its write `first`. True once its write `last` lands after that.
    async fn drop_at<F>(&self, first: (Matches, usize), last: (Matches, usize), change: F) -> bool
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let held = self.store.hold_write(first.0, first.1);
        let running = tokio::spawn(change);
        held.landed.await.unwrap();
        let ending = self.store.hold_write(last.0, last.1);
        running.abort();
        assert!(running.await.is_err_and(|error| error.is_cancelled()));
        let _ = held.release.send(());
        // Only a change that stopped halfway waits this out.
        let ended = tokio::time::timeout(Duration::from_secs(10), ending.landed).await;
        matches!(ended, Ok(Ok(())))
    }

    // Waits while the change still holds the file, as the next service does.
    async fn open_when_free(&self, identity: &StateIdentity) -> Arc<dyn StateStore> {
        let mut opened = self.files.open(identity.clone()).await;
        for _ in 0..1000 {
            if !matches!(opened, Err(StateError::Busy)) {
                break;
            }
            tokio::task::yield_now().await;
            opened = self.files.open(identity.clone()).await;
        }
        opened.unwrap()
    }
}

#[tokio::test]
async fn settled_waits_for_a_change_whose_caller_was_dropped() {
    let device = Device::new();
    let held = device.store.hold_write(is_mac_key, 1);
    let files = device.files.clone();
    let opening = tokio::spawn(async move { files.open(identity()).await.map(drop) });
    held.landed.await.unwrap();
    opening.abort();
    let _ = opening.await;

    let mut settling = Box::pin(device.files.settled());
    let while_held = std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut settling).poll(cx))).await;
    let _ = held.release.send(());
    if while_held.is_pending() {
        settling.await;
    }
    let state = device.files.open(identity()).await;

    assert!(while_held.is_pending(), "settled returned while the open was landing");
    assert_eq!(state.unwrap().opened(), &Opened::FRESH);
}

#[tokio::test]
async fn a_commit_dropped_once_its_pending_entry_landed_still_lands_and_the_file_opens_fresh() {
    let device = Device::new();
    let state = device.files.open(identity()).await.unwrap();
    put(&state, vec![store_row("connections")]).await;

    let committing = Arc::clone(&state);
    let ended = device
        .drop_at((is_root, 1), (is_root, 1), async move {
            put(&committing, vec![store_row("history")]).await
        })
        .await;
    drop(state);
    let state = device.open_when_free(&identity()).await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(
        get(&state, RowKey::Store("history".to_owned())).await,
        Some(store_row("history"))
    );
    assert!(ended, "the commit stopped halfway");
}

#[tokio::test]
async fn an_open_dropped_once_a_new_file_s_mac_key_landed_still_anchors_the_file() {
    let device = Device::new();

    let files = device.files.clone();
    let ended = device
        .drop_at((is_mac_key, 1), (is_root, 2), async move {
            files.open(identity()).await.map(drop)
        })
        .await;
    let state = device.open_when_free(&identity()).await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert!(ended, "the open stopped halfway");
}

#[tokio::test]
async fn a_delete_dropped_once_the_anchor_s_root_went_still_takes_the_whole_anchor() {
    let device = Device::new();
    let state = device.files.open(identity()).await.unwrap();
    put(&state, vec![store_row("connections")]).await;
    drop(state);

    let files = device.files.clone();
    let ended = device
        .drop_at(
            (is_root, 1),
            (is_mac_key, 1),
            async move { files.delete(identity()).await },
        )
        .await;
    let state = device.open_when_free(&identity()).await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(get(&state, RowKey::Store("connections".to_owned())).await, None);
    assert!(ended, "the delete stopped halfway");
}

// A move's commit holds the policy read it was checked under until it lands, so a policy change waits for it (0055).
#[tokio::test]
async fn a_commit_dropped_halfway_keeps_what_it_was_checked_under_until_it_lands() {
    let device = Device::new();
    let state = device.files.open(identity()).await.unwrap();
    put(&state, vec![store_row("connections")]).await;
    let (checked_under, mut released) = tokio::sync::oneshot::channel::<()>();

    let committing = Arc::clone(&state);
    let ended = device
        .drop_at((is_root, 1), (is_root, 1), async move {
            let mut txn = committing.begin().await.unwrap();
            txn.put(store_row("history")).await.unwrap();
            txn.commit_holding(Box::new(checked_under)).await
        })
        .await;
    let while_landing = released.try_recv();
    device.files.settled().await;
    let after = released.try_recv();

    assert_eq!(while_landing, Err(tokio::sync::oneshot::error::TryRecvError::Empty));
    assert_eq!(after, Err(tokio::sync::oneshot::error::TryRecvError::Closed));
    assert!(ended, "the commit stopped halfway");
}

#[tokio::test]
async fn a_move_to_a_new_row_dropped_once_its_pending_entry_landed_still_lands() {
    let device = Device::new();
    let state = device.files.open(on_row("dev_old")).await.unwrap();
    put(&state, vec![store_row("connections")]).await;

    let ended = device
        .drop_at((is_root, 1), (is_root, 1), async move {
            state.move_to_row(DeviceRowId("dev_new".to_owned())).await
        })
        .await;
    let state = device.open_when_free(&on_row("dev_new")).await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(
        get(&state, RowKey::Store("connections".to_owned())).await,
        Some(store_row("connections"))
    );
    assert!(ended, "the move stopped halfway");
}
