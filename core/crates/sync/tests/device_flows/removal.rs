// Removing a device by its row (0056, Removing a device; 0102): the list names each key device's row as the server
// reads it, a list whose rows did not load shows no device as removed, a key device a row holds is never taken as
// lost, and a removal tried again after a lost answer finishes as the one that applied when it asks the same.

use secrecy::SecretString;
use tablepro_keys::encoding::KeyDeviceId;
use tablepro_sync::api::key_flows::{AccountFlows, DeviceFlows};
use tablepro_sync::api::transport::TransportError;
use tablepro_sync_testing::FakeServer;

use crate::harness::{Device, approve, new_account, typed_back, v};

async fn key_device(device: &Device) -> KeyDeviceId {
    device.service.device_keys().await.unwrap().current.unwrap().key_device
}

fn offline() -> TransportError {
    TransportError::Network {
        detail: "offline".to_owned(),
    }
}

async fn removal(device: &Device, recovery: &SecretString, lost: Vec<KeyDeviceId>, keep: Vec<KeyDeviceId>) -> String {
    let review = device.service.begin_removal(recovery.clone(), lost).await.unwrap();
    match device.service.finish_removal(review.review, keep, Vec::new()).await {
        Ok(()) => "ok".to_owned(),
        Err(error) => error.code().to_owned(),
    }
}

#[tokio::test]
async fn the_devices_list_names_each_key_device_s_row_from_the_server() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let b_device = key_device(&b).await;

    let listed = a.service.account_devices().await.unwrap();

    let b_row = listed.iter().find(|device| device.key_device == b_device).unwrap();
    assert_eq!(b_row.device, Some(b.row.clone()));
}

// The list stood for "removed, keys not changed yet" for every other device when the rows did not load, and Finish
// then skipped the row (0102).
#[tokio::test]
async fn a_devices_list_whose_rows_did_not_load_fails_instead_of_showing_them_removed() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    a.wire.fail_next_rows(offline());

    let error = a.service.account_devices().await.unwrap_err();

    assert_eq!(error.code(), "sync.network");
    assert_eq!(a.service.certified_key_devices().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_key_device_a_row_still_holds_is_never_taken_as_lost() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let b_device = key_device(&b).await;

    let error = a.service.begin_removal(r.clone(), vec![b_device]).await.unwrap_err();
    server.set_step_up(&a.row, true);
    a.service.remove_device_row(b.row.clone()).await.unwrap();
    let after_the_row = removal(&a, &r, vec![b_device], Vec::new()).await;

    assert_eq!(error.code(), "sync.key_device_held");
    assert_eq!(after_the_row, "ok");
    assert_eq!(a.av().await, 2);
}

// The same removal tried again after its answer was lost finishes: the rotation that applied is this one (0102).
#[tokio::test]
async fn a_removal_tried_again_after_a_lost_answer_finishes_as_the_one_that_applied() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let c = Device::new(&server, account, "dev_c").await;
    approve(&c, &a).await;
    let (b_device, c_device) = (key_device(&b).await, key_device(&c).await);
    server.set_step_up(&a.row, true);
    a.service.remove_device_row(c.row.clone()).await.unwrap();
    a.wire.lose_next_answer();
    let first = removal(&a, &r, vec![c_device], vec![b_device]).await;

    let again = removal(&a, &r, vec![c_device], vec![b_device]).await;

    assert_eq!(first, "sync.network");
    assert_eq!(again, "ok");
    assert_eq!(a.av().await, 2);
    assert_eq!(
        a.service.certified_key_devices().await.unwrap().len(),
        2,
        "this device and the one it kept"
    );
}

// Tried again asking for something the rotation that applied did not do, the removal says so and starts nothing.
#[tokio::test]
async fn a_removal_tried_again_with_other_choices_after_a_lost_answer_is_earlier_change_applied() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let c = Device::new(&server, account, "dev_c").await;
    approve(&c, &a).await;
    let (b_device, c_device) = (key_device(&b).await, key_device(&c).await);
    server.set_step_up(&a.row, true);
    a.service.remove_device_row(c.row.clone()).await.unwrap();
    a.wire.lose_next_answer();
    removal(&a, &r, vec![c_device], Vec::new()).await;

    let again = removal(&a, &r, vec![c_device], vec![b_device]).await;

    assert_eq!(again, "sync.earlier_change_applied");
    assert_eq!(a.av().await, 2);
    assert_eq!(
        a.service.certified_key_devices().await.unwrap(),
        vec![key_device(&a).await]
    );
    a.service.resume_rotation(v(2)).await.unwrap();
}

// The server took a replace and this device's own write after the answer failed: that is no refusal, so nothing of the
// replace is dropped, and the account follows it at the next pass (0102).
#[tokio::test]
async fn a_replace_whose_local_write_failed_after_the_server_took_it_is_kept() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    a.pull().await;
    let draft = a.service.begin_replace(r).await.unwrap();
    a.fail_commit_after(1);

    let failed = a
        .service
        .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
        .await;
    a.pull().await;
    a.service.resume_rotation(v(2)).await.unwrap();

    assert_eq!(failed.unwrap_err().code(), "sync.state.io");
    assert_eq!(a.av().await, 2);
}
