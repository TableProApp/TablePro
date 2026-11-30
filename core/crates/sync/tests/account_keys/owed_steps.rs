// What an account rotation still owes its teams outlives the keys of the row that wrote it (0100): a sign-in that takes
// over the file of a removed row keeps the removal's marks, and the file moves with them.

use std::sync::Arc;

use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_sync::api::device_store::HostDeviceStore;
use tablepro_sync::api::ids::DeviceRowId;
use tablepro_sync::api::state::{KeyPendingRow, PendingFlow, Row, RowKey, RowRange, StateFiles, StateIdentity, Table};
use tablepro_sync::api::transport::ServiceTransport;
use tablepro_sync::keys::open_service_state;
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::{FakeDeviceStore, FakeServer};
use uuid::Uuid;

use crate::harness::{Device, new_account, origin};

fn identity(account: AccountId, row: &str) -> StateIdentity {
    StateIdentity::Service {
        origin: origin(),
        sign_in: "sign-in".to_owned(),
        account,
        device_row: DeviceRowId(row.to_owned()),
    }
}

// A removal's flow as an earlier build wrote it: the member it marked in a team, nothing written yet.
fn marking(team: TeamId, member: AccountId) -> Vec<u8> {
    let mut state = vec![1];
    state.extend_from_slice(&1_u32.to_be_bytes());
    state.extend_from_slice(team.0.as_bytes());
    state.extend_from_slice(member.0.as_bytes());
    state.extend_from_slice(&0_u32.to_be_bytes());
    state
}

#[tokio::test]
async fn a_take_over_keeps_what_the_removed_row_s_rotation_owes_its_teams() {
    let server = FakeServer::new();
    let (account, member) = (new_account(), new_account());
    let team = TeamId(Uuid::from_u128(0x7e));
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeDeviceStore::new());
    let files = SqliteStateFiles::at(dir.path().to_path_buf(), Arc::clone(&store) as Arc<dyn HostDeviceStore>);
    let state = files.open(identity(account, "dev_a")).await.unwrap();
    let mac = Device::over(
        &server,
        account,
        DeviceRowId("dev_a".to_owned()),
        Arc::clone(&store),
        state,
    );
    mac.genesis().await;
    let av = Version::new(2).unwrap();
    mac.put(vec![Row::KeyPending(KeyPendingRow {
        flow: PendingFlow::AccountRotation { av },
        state: marking(team, member),
    })])
    .await;
    server.remove_row(&mac.row);
    drop(mac);

    let row = DeviceRowId("dev_b".to_owned());
    let transport: Arc<dyn ServiceTransport> = Arc::new(server.client(account, row.clone()));
    let device_store: Arc<dyn HostDeviceStore> = Arc::clone(&store) as _;
    let state = open_service_state(&files, identity(account, "dev_b"), &device_store, &transport)
        .await
        .unwrap();
    let mac = Device::over(&server, account, row, Arc::clone(&store), state);

    assert_eq!(mac.state.identity(), &identity(account, "dev_b"));
    assert!(
        mac.get(RowKey::KeyPending(PendingFlow::AccountRotation { av }))
            .await
            .is_none()
    );
    let Some(Row::KeyPending(kept)) = mac.get(RowKey::KeyPending(PendingFlow::OwedTeamSteps { av })).await else {
        panic!("the removal's marks are gone");
    };
    assert!(kept.state.windows(16).any(|bytes| bytes == member.0.as_bytes()));
    let mut txn = mac.txn().await;
    let mut others = 0;
    for table in Table::KEY {
        others += txn
            .scan(&RowRange::Table(table))
            .await
            .unwrap()
            .iter()
            .filter(|row| !matches!(row, Row::KeyPending(_)))
            .count();
    }
    assert_eq!(others, 0);
}
