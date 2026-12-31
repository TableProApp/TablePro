// A device that waits for someone runs no pass of its own accord: once what it had to settle is settled, the next pass is
// the poll's, an event's or the person's (0054, Scheduling).

use tablepro_keys::encoding::{KeyPurpose, TeamId, random_uuid};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{ApprovalFlows, KeyState, LockCause, TeamFlows, VaultKey};
use tablepro_sync::api::state::{PendingFlow, Row, RowKey, StoppedCause};
use tablepro_sync::api::transport::TransportError;
use tablepro_sync_testing::FakeServer;

use super::device::Device;
use super::harness::new_account;
use super::newer_suite::{owner_with_team, plant};
use super::team_library_sealed::v;
use super::team_recovers::{owned, settle};
use super::team_rejoin::recovered_on;
use super::vault_keys::{match_words, waiting_on_the_owner};

// Runs passes as the scheduler does, one for each that was asked for, until none is. No later pass then asks for
// another.
async fn assert_settles(device: &Device, case: &str) {
    const ENOUGH: usize = 8;
    device.wake.take();
    let mut passes = 0;
    loop {
        drop(device.try_pass().await);
        passes += 1;
        if device.wake.take().is_none() {
            break;
        }
        assert!(passes < ENOUGH, "{case}: pass {passes} still asked for another");
    }
    for _ in 0..3 {
        drop(device.try_pass().await);
        assert_eq!(device.wake.take(), None, "{case}");
    }
}

// The recovery still owes the team its step when the device store loses the device's keys. The rotation is this device's
// own and its pin stands at it, so every pass meets it again and none can finish it.
#[tokio::test]
async fn a_device_that_lost_its_keys_with_a_team_step_owed_settles() {
    let (world, key) = owned(false).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    let flow = RowKey::KeyPending(PendingFlow::AccountRotation { av: v(2) });
    let new = new.without_its_keys().await;
    let owed = async || new.state.begin().await.unwrap().get(&flow).await.unwrap().is_some();
    assert!(owed().await);

    assert_settles(&new, "keys lost").await;

    assert!(owed().await);
    assert!(!matches!(new.key_state().await, KeyState::Approved { .. }));
    new.keys.request_approval().await.unwrap();
    assert_settles(&new, "keys lost, asking for approval").await;
}

#[tokio::test]
async fn a_device_a_recovery_left_out_settles() {
    let (world, key) = owned(false).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    settle(&[&new]).await;

    assert_settles(&world.owner, "left out").await;

    assert_eq!(
        world.owner.key_state().await,
        KeyState::Locked {
            cause: LockCause::LeftOutOfRotation
        }
    );
    world.owner.keys.request_approval().await.unwrap();
    assert_settles(&world.owner, "left out, asking for approval").await;
}

#[tokio::test]
async fn a_device_waiting_for_approval_settles() {
    let server = FakeServer::new();
    let account = new_account();
    Device::new(&server, account, "dev_a").await.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;

    assert_settles(&n, "not asked yet").await;
    n.keys.request_approval().await.unwrap();
    assert_settles(&n, "asked").await;

    assert!(matches!(
        n.key_state().await,
        KeyState::NeedsApproval { request: Some(_) }
    ));
}

#[tokio::test]
async fn a_vault_settles_while_it_waits_for_its_key_and_once_it_has_it() {
    let j = waiting_on_the_owner(Some(TeamId(random_uuid().unwrap()))).await;

    assert_settles(&j.editor, "waiting for the key").await;
    assert!(!j.editor.keys.team_keys(j.scope).await.unwrap().holder);

    match_words(&j.editor, j.owner_id).await;
    assert_settles(&j.editor, "the key taken").await;
    assert_eq!(
        j.editor.keys.vault_key(j.scope).await.unwrap(),
        Some(VaultKey::Held { newcomers_wait: None })
    );
}

#[tokio::test]
async fn a_device_with_a_stopped_team_key_settles() {
    let server = FakeServer::new();
    let (_, team, a) = owner_with_team(&server).await;
    let key = RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team);
    let mut txn = a.state.begin().await.unwrap();
    let Some(Row::KeyVersion(mut row)) = txn.get(&key).await.unwrap() else {
        panic!("no team version");
    };
    row.stop(StoppedCause::CatchUp);
    txn.put(Row::KeyVersion(row)).await.unwrap();
    txn.commit().await.unwrap();

    assert_settles(&a, "stopped").await;
}

#[tokio::test]
async fn a_removed_device_settles() {
    let server = FakeServer::new();
    let (_, _, a) = owner_with_team(&server).await;
    server.remove_row(&a.row);

    assert_settles(&a, "removed").await;

    let refused = a.try_pass().await.err();
    assert_eq!(refused, Some(SyncError::Transport(TransportError::DeviceRemoved)));
}

#[tokio::test]
async fn an_account_past_this_suite_settles() {
    let server = FakeServer::new();
    let (account, _, a) = owner_with_team(&server).await;
    let certificate = format!("{}/2", account.to_wire());
    plant(&server, account, ScopeName::Personal, "key.account", &certificate);

    assert_settles(&a, "past this suite").await;

    assert_eq!(
        a.key_state().await,
        KeyState::Locked {
            cause: LockCause::UpdateNeeded
        }
    );
}
