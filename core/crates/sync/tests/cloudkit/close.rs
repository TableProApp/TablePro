// The iCloud engine's close returns once a change to its state file that a dropped pass left landing is done, so the
// app's quit right after it cuts none (E2E F2).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use serde_json::json;
use tablepro_records::Kind;
use tablepro_sync::api::cloudkit::CloudKitTransport;
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::device_store::{DeviceItem, HostDeviceStore};
use tablepro_sync::api::state::{Opened, StateFiles};
use tablepro_sync::cloudkit::modify::CloudKitSync;
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::FakeDeviceStore;
use tablepro_sync_testing::device_store::HeldWrite;

use crate::support::{A, Rig, projected};

fn is_root(item: &DeviceItem) -> bool {
    matches!(item, DeviceItem::AnchorRoot { .. })
}

fn is_mac_key(item: &DeviceItem) -> bool {
    matches!(item, DeviceItem::StateMacKey { .. })
}

async fn polled<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
    std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *future).poll(cx))).await
}

struct Mac {
    _dir: tempfile::TempDir,
    store: Arc<FakeDeviceStore>,
    files: Arc<SqliteStateFiles>,
    sync: Arc<CloudKitSync>,
}

impl Mac {
    fn new(rig: &Rig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeDeviceStore::new());
        let files = Arc::new(SqliteStateFiles::at(
            dir.path().to_path_buf(),
            Arc::clone(&store) as Arc<dyn HostDeviceStore>,
        ));
        let sync = Arc::new(rig.sync_over(
            Arc::clone(&rig.cloud) as Arc<dyn CloudKitTransport>,
            Arc::clone(&files) as Arc<dyn StateFiles>,
            None,
        ));
        Self {
            _dir: dir,
            store,
            files,
            sync,
        }
    }

    // A pass the scheduler drops while the device store holds its write.
    async fn drop_pass_at(&self, held: HeldWrite) -> tokio::sync::oneshot::Sender<()> {
        let sync = Arc::clone(&self.sync);
        let pass = tokio::spawn(async move { sync.run_pass(PassReason::Launch).await });
        held.landed.await.unwrap();
        pass.abort();
        assert!(pass.await.is_err_and(|error| error.is_cancelled()));
        held.release
    }
}

#[tokio::test]
async fn a_close_waits_for_the_state_file_its_dropped_pass_was_opening() {
    let rig = Rig::new().await;
    let mac = Mac::new(&rig);
    let release = mac.drop_pass_at(mac.store.hold_write(is_mac_key, 1)).await;

    let mut closing = Box::pin(mac.sync.close());
    let while_held = polled(&mut closing).await;
    let _ = release.send(());
    if while_held.is_pending() {
        closing.await;
    }
    let state = mac.files.open(Rig::identity()).await.unwrap();

    assert!(while_held.is_pending(), "close returned while the open was landing");
    assert_eq!(state.opened(), &Opened::FRESH);
}

#[tokio::test]
async fn a_close_after_a_dropped_close_still_waits_for_a_commit_landing() {
    let rig = Rig::new().await;
    let mac = Mac::new(&rig);
    mac.sync.run_pass(PassReason::Launch).await.unwrap();
    rig.store(Kind::Group)
        .put(A, projected(Kind::Group, A, &json!({"name": "Work"})));
    let release = mac.drop_pass_at(mac.store.hold_write(is_root, 1)).await;

    let mut first = Box::pin(mac.sync.close());
    let first_held = polled(&mut first).await;
    drop(first);
    let mut second = Box::pin(mac.sync.close());
    let second_held = polled(&mut second).await;
    let _ = release.send(());
    if second_held.is_pending() {
        second.await;
    }
    let state = mac.files.open(Rig::identity()).await.unwrap();

    assert!(first_held.is_pending());
    assert!(
        second_held.is_pending(),
        "a second close returned while the commit was landing"
    );
    assert_eq!(state.opened(), &Opened::FRESH);
}
