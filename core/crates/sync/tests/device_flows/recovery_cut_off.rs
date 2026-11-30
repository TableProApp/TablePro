// A recovery on a file with no anchor, cut off at any of its commits: once the server took it, the resume settles the
// anchor and makes the device keys it drew current, so the device holds the account's keys and is not left locked
// (0100).

use tablepro_keys::record_id::KeyRecordId;
use tablepro_sync::api::key_flows::{AccountFlows, DeviceFlows, KeyState};
use tablepro_sync::api::state::KeyTrust;
use tablepro_sync_testing::FakeServer;

use crate::harness::{Device, approve, new_account, opened_with, stored, v};

// Whether the server took the recovery cut off after `landing` commits, and the key state once it resumed.
async fn recovery_cut_off_after(landing: i64) -> (bool, KeyState) {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let b = b.reopen(opened_with(KeyTrust::Unanchored)).await;
    b.fail_commit_after(landing);

    let _ = b.service.recover(r).await;
    // The commit that adopts the recovery moves the own pin and settles the anchor together; until it lands the file
    // opens with no anchor again.
    let settled = b.pin(account).await.is_some_and(|pin| pin.av == v(2));
    let b = b
        .reopen(opened_with(if settled {
            KeyTrust::Trusted
        } else {
            KeyTrust::Unanchored
        }))
        .await;
    b.server_approves().await;
    let _ = b.service.resume_rotation(v(2)).await;

    let id = KeyRecordId::Account { account, av: v(2) };
    let taken = stored(&server, account, "key.account", &id.to_wire()).is_some();
    (taken, b.service.key_state().await.unwrap())
}

#[tokio::test]
async fn a_recovery_the_server_took_is_never_left_locked_by_a_cut_off() {
    let mut taken_at = Vec::new();
    for landing in 0..8 {
        let (taken, state) = recovery_cut_off_after(landing).await;
        if taken {
            taken_at.push(landing);
            assert!(
                matches!(state, KeyState::Approved { .. }),
                "cut off after {landing} commits: {state:?}"
            );
        }
    }

    assert!(!taken_at.is_empty());
}
