// The key state a device reads once a pass has run, whatever its personal provider: the key objects live in the
// personal scope on TablePro Sync even on a Mac whose personal data is on iCloud or Off (0056, What the server stores).

use tablepro_sync::api::key_flows::KeyState;
use tablepro_sync_testing::FakeServer;

use super::device::Device;
use super::harness::new_account;

#[tokio::test]
async fn a_mac_on_icloud_reads_a_definite_key_state_after_its_first_pass() {
    let server = FakeServer::new();
    let mac = Device::teams_only(&server, new_account(), "dev_mac").await;
    let before = mac.key_state().await;

    mac.pass().await;

    assert_eq!(before, KeyState::Unknown);
    assert_eq!(mac.key_state().await, KeyState::NoKeys);
}

#[tokio::test]
async fn an_account_whose_plan_gives_no_keys_reads_as_not_included_after_a_pass() {
    let server = FakeServer::new();
    let account = new_account();
    server.set_plan_gives_keys(account, false);
    let mac = Device::teams_only(&server, account, "dev_mac").await;

    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::NotIncluded);
}

#[tokio::test]
async fn a_plan_that_starts_giving_keys_offers_them_at_the_next_pass() {
    let server = FakeServer::new();
    let account = new_account();
    server.set_plan_gives_keys(account, false);
    let mac = Device::teams_only(&server, account, "dev_mac").await;
    mac.pass().await;

    server.set_plan_gives_keys(account, true);
    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::NoKeys);
}

#[tokio::test]
async fn an_account_with_keys_reads_them_after_its_plan_lapses() {
    let server = FakeServer::new();
    let account = new_account();
    let first = Device::new(&server, account, "dev_first").await;
    first.genesis().await;
    server.set_plan_gives_keys(account, false);
    let mac = Device::teams_only(&server, account, "dev_mac").await;

    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::NeedsApproval { request: None });
}

// tablepro-cloud lists a license key's sign-in no personal scope and takes no key object from it, whatever its plan
// (0051, Interactive sign-in). That is no plan without keys: the account's own sign-in is what is missing (0112).
#[tokio::test]
async fn a_license_key_s_sign_in_reads_as_needing_the_account_sign_in_not_as_a_plan_without_keys() {
    let server = FakeServer::new();
    let mac = Device::teams_only(&server, new_account(), "dev_mac").await;
    server.set_license_key_sign_in(&mac.row, true);

    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::InteractiveSignInRequired);
}

#[tokio::test]
async fn an_account_sign_in_over_a_license_key_s_offers_the_keys_at_the_next_pass() {
    let server = FakeServer::new();
    let mac = Device::teams_only(&server, new_account(), "dev_mac").await;
    server.set_license_key_sign_in(&mac.row, true);
    mac.pass().await;

    server.set_license_key_sign_in(&mac.row, false);
    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::NoKeys);
}

// A plan with no keys still reads as one under a license key: the sign-in is the first thing to fix.
#[tokio::test]
async fn a_license_key_s_sign_in_on_a_plan_without_keys_still_asks_for_the_account_sign_in() {
    let server = FakeServer::new();
    let account = new_account();
    server.set_plan_gives_keys(account, false);
    let mac = Device::teams_only(&server, account, "dev_mac").await;
    server.set_license_key_sign_in(&mac.row, true);

    mac.pass().await;

    assert_eq!(mac.key_state().await, KeyState::InteractiveSignInRequired);
}
