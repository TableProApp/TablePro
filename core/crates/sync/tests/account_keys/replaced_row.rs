// E2E F36: a Mac whose row the server removed signs itself out (F33), then signs in again to the same account on a new
// row. The state file still named the removed row, so every call answered `sync.state.wrong_identity` for good. The
// sign-in now takes the file over as a new device: the removed row's keys go as Sign Out takes them, with no revoke,
// and the file's sync rows move to the new row.

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use tablepro_keys::encoding::{AccountId, Version};
use tablepro_keys::keys::AccountKeys;
use tablepro_records::Kind;
use tablepro_sync::api::device_store::{DeviceItem, HostDeviceStore};
use tablepro_sync::api::error::{StateError, SyncError};
use tablepro_sync::api::ids::{ChangeTag, DeviceRowId, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::KeyState;
use tablepro_sync::api::state::{BaseRow, Row, RowKey, RowRange, StateFiles, StateIdentity, Table};
use tablepro_sync::api::transport::ServiceTransport;
use tablepro_sync::keys::open_service_state;
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::{FakeDeviceStore, FakeServer};

use crate::harness::{CutOff, Device, new_account, origin};

fn identity(account: AccountId, row: &str) -> StateIdentity {
    StateIdentity::Service {
        origin: origin(),
        sign_in: "sign-in".to_owned(),
        account,
        device_row: DeviceRowId(row.to_owned()),
    }
}

fn files_at(dir: &Path, store: &Arc<FakeDeviceStore>) -> SqliteStateFiles {
    SqliteStateFiles::at(dir.to_path_buf(), Arc::clone(store) as Arc<dyn HostDeviceStore>)
}

fn base() -> Row {
    Row::Base(BaseRow {
        key: RecordKey::new(ScopeName::Personal, Kind::Connection, "conn-1"),
        tag: ChangeTag::Service("t1".to_owned()),
        version: Some(1),
        revision: Some(1),
        epoch: None,
        deleted: None,
        fields: Some(json!({"name": "Prod"})),
        created_ms: None,
    })
}

async fn key_rows(device: &Device) -> usize {
    let mut txn = device.txn().await;
    let mut count = 0;
    for table in Table::KEY {
        count += txn.scan(&RowRange::Table(table)).await.unwrap().len();
    }
    count
}

fn key_items(account: AccountId, row: &str) -> [DeviceItem; 2] {
    [
        DeviceItem::DeviceKeys {
            origin: origin(),
            account,
            device_row: DeviceRowId(row.to_owned()),
        },
        DeviceItem::AccountKeys {
            origin: origin(),
            account,
            av: Version::FIRST,
        },
    ]
}

// An approved Mac on `dev_a` with a base its next pass judges the person's edits by, whose row the server removed.
async fn removed_mac(
    server: &Arc<FakeServer>,
    account: AccountId,
    files: &SqliteStateFiles,
    store: &Arc<FakeDeviceStore>,
) {
    let state = files.open(identity(account, "dev_a")).await.unwrap();
    let mac = Device::over(
        server,
        account,
        DeviceRowId("dev_a".to_owned()),
        Arc::clone(store),
        state,
    );
    mac.genesis().await;
    mac.put(vec![base()]).await;
    server.remove_row(&mac.row);
}

async fn signed_in_again(
    server: &Arc<FakeServer>,
    account: AccountId,
    files: &SqliteStateFiles,
    store: &Arc<FakeDeviceStore>,
) -> Result<Device, SyncError> {
    let row = DeviceRowId("dev_b".to_owned());
    let transport: Arc<dyn ServiceTransport> = Arc::new(server.client(account, row.clone()));
    let device_store: Arc<dyn HostDeviceStore> = Arc::clone(store) as _;
    let state = open_service_state(files, identity(account, "dev_b"), &device_store, &transport).await?;
    Ok(Device::over(server, account, row, Arc::clone(store), state))
}

#[tokio::test]
async fn a_sign_in_on_a_new_row_takes_over_the_removed_row_s_file_as_a_new_device() {
    let server = FakeServer::new();
    let account = new_account();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeDeviceStore::new());
    let files = files_at(dir.path(), &store);
    removed_mac(&server, account, &files, &store).await;
    let refused = files.open(identity(account, "dev_b")).await.err();

    let mac = signed_in_again(&server, account, &files, &store).await.unwrap();

    assert_eq!(refused, Some(StateError::WrongIdentity));
    assert_eq!(mac.state.identity(), &identity(account, "dev_b"));
    for item in key_items(account, "dev_a") {
        assert!(!store.holds(&item), "{item:?}");
    }
    assert_eq!(key_rows(&mac).await, 0);
    // What the person's unsent edits are judged by stays, so none is lost or sent again as new.
    assert_eq!(
        mac.get(RowKey::Base(RecordKey::new(
            ScopeName::Personal,
            Kind::Connection,
            "conn-1"
        )))
        .await,
        Some(base())
    );
    let Some(Row::Scope(scope)) = mac.get(RowKey::Scope(ScopeName::Personal)).await else {
        panic!("the scope row stays");
    };
    assert!(scope.cursor.is_none() && scope.key_version.is_none() && !scope.caught_up);
    mac.pull().await;
    assert_eq!(mac.key_state().await, KeyState::NeedsApproval { request: None });
    drop(mac);
    assert_eq!(
        files.open(identity(account, "dev_a")).await.err(),
        Some(StateError::WrongIdentity)
    );
    assert!(files.open(identity(account, "dev_b")).await.is_ok());
}

#[tokio::test]
async fn a_take_over_cut_off_partway_finishes_at_the_next_sign_in() {
    let server = FakeServer::new();
    let account = new_account();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeDeviceStore::new());
    let files = files_at(dir.path(), &store);
    removed_mac(&server, account, &files, &store).await;
    let state = files.open(identity(account, "dev_a")).await.unwrap();
    let cut_off = Device::over(
        &server,
        account,
        DeviceRowId("dev_a".to_owned()),
        Arc::clone(&store),
        state,
    )
    .restarted_over(Arc::new(CutOff {
        store: Arc::clone(&store),
        armed: Mutex::new(true),
    }));
    let stopped = cut_off.service.erase_replaced_row().await.unwrap_err();
    drop(cut_off);

    let mac = signed_in_again(&server, account, &files, &store).await.unwrap();

    assert_eq!(stopped.code(), "sync.device_store.failed");
    for item in key_items(account, "dev_a") {
        assert!(!store.holds(&item), "{item:?}");
    }
    assert_eq!(key_rows(&mac).await, 0);
    assert_eq!(mac.state.identity(), &identity(account, "dev_b"));
}

#[tokio::test]
async fn a_replaced_row_s_keys_go_as_sign_out_takes_them_with_no_revoke() {
    let server = FakeServer::new();
    let account = new_account();
    let device = Device::new(&server, account, "dev_a").await;
    device.genesis().await;
    server.remove_row(&device.row);

    device.service.erase_replaced_row().await.unwrap();

    assert!(device.transport.revokes.lock().unwrap().is_empty());
    assert!(device.store.is_empty());
    assert_eq!(key_rows(&device).await, 0);
}

// A file repaired from its checkpoint keeps the pin but no older certificate; the keys of every `av` up to the pin's
// still go.
#[tokio::test]
async fn account_keys_of_every_av_up_to_the_pin_go_with_the_replaced_row() {
    let server = FakeServer::new();
    let account = new_account();
    let device = Device::new(&server, account, "dev_a").await;
    device.genesis().await;
    let mut pin = device.pin(account).await.unwrap();
    pin.av = Version::new(4).unwrap();
    device.put(vec![Row::KeyPin(pin)]).await;
    for av in [2, 3, 4] {
        device
            .service
            .store_account_keys(Version::new(av).unwrap(), &AccountKeys::generate().unwrap())
            .await
            .unwrap();
    }

    device.service.erase_replaced_row().await.unwrap();

    assert!(device.store.is_empty());
}

// A file put back from an older copy keeps no `key_pending`, so only the store's own listing names the keys of a reset
// that row proposed, or of an `av` above the pin it kept. They go with the row, another account's staying (0087).
#[tokio::test]
async fn keys_no_key_table_names_go_with_the_replaced_row() {
    let server = FakeServer::new();
    let account = new_account();
    let device = Device::new(&server, account, "dev_a").await;
    device.genesis().await;
    let reset = tablepro_keys::encoding::ResetId(tablepro_keys::encoding::random_uuid().unwrap());
    let proposal = tablepro_sync::keys::ResetKeys {
        account: AccountKeys::generate().unwrap(),
        device: tablepro_keys::keys::DeviceKeys::generate().unwrap(),
    };
    device.service.store_reset_keys(reset, &proposal).await.unwrap();
    device
        .service
        .store_account_keys(Version::new(6).unwrap(), &AccountKeys::generate().unwrap())
        .await
        .unwrap();
    let theirs = DeviceItem::ResetKeys {
        origin: origin(),
        account: new_account(),
        reset,
    };
    device
        .store
        .store(theirs.clone(), zeroize::Zeroizing::new(vec![1]))
        .await
        .unwrap();
    server.remove_row(&device.row);

    device.service.erase_replaced_row().await.unwrap();

    assert!(device.transport.revokes.lock().unwrap().is_empty());
    assert_eq!(device.store.len(), 1);
    assert!(device.store.holds(&theirs));
    assert_eq!(key_rows(&device).await, 0);
}

#[tokio::test]
async fn a_file_keeps_its_row_while_it_holds_key_state() {
    let server = FakeServer::new();
    let account = new_account();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeDeviceStore::new());
    let files = files_at(dir.path(), &store);
    removed_mac(&server, account, &files, &store).await;
    let state = files.open(identity(account, "dev_a")).await.unwrap();

    let refused = state.move_to_row(DeviceRowId("dev_b".to_owned())).await.err();

    assert_eq!(refused, Some(StateError::WrongIdentity));
    drop(state);
    assert!(files.open(identity(account, "dev_a")).await.is_ok());
}

#[tokio::test]
async fn only_a_file_another_row_of_the_account_left_names_that_row() {
    let account = new_account();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeDeviceStore::new());
    let files = files_at(dir.path(), &store);

    let before = files.other_row(&identity(account, "dev_b")).await.unwrap();
    let made = files.path(&identity(account, "dev_b")).exists();
    drop(files.open(identity(account, "dev_a")).await.unwrap());
    let own = files.other_row(&identity(account, "dev_a")).await.unwrap();
    let other = files.other_row(&identity(account, "dev_b")).await.unwrap();
    let another_account = files.other_row(&identity(new_account(), "dev_b")).await.unwrap();

    assert_eq!(before, None);
    assert!(!made, "a read makes no file");
    assert_eq!(own, None);
    assert_eq!(other, Some(identity(account, "dev_a")));
    assert_eq!(another_account, None);
}
