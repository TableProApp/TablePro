// A new device whose person confirmed the words before a pass brought the approver's change set in, and whose app
// quit before it read the session again: the next pass takes the approval (0054, `key_pending`; 0056, Approving a
// device).

use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::key_flows::{ApprovalFlows, KeyState, SessionPhase, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync_testing::FakeServer;

use super::device::Device;
use super::harness::new_account;

#[tokio::test]
async fn an_approval_confirmed_before_it_arrived_is_taken_by_the_pass_after_a_restart() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    n.keys.approval_session(request).await.unwrap();
    a.pass().await;
    a.keys.approval_session(request).await.unwrap();
    a.keys.confirm_session(request).await.unwrap();
    let confirmed = n.keys.confirm_session(request).await.unwrap().phase;
    let n = n.restarted().await;

    let pass = n.try_pass().await;

    assert_eq!(confirmed, SessionPhase::Confirmed);
    assert!(pass.is_ok(), "{pass:?}");
    assert!(
        matches!(n.key_state().await, KeyState::Approved { .. }),
        "{:?}",
        n.key_state().await
    );
}

// The same for an account in a team whose key another of its devices made: the team scope holds that device's copy of
// the account's certificate (`key.member`) and the team key's objects, which N pulls before the merge brings it the
// account's pin. N's passes before and after the confirm read them and go on.
#[tokio::test]
async fn an_approval_confirmed_before_it_arrived_is_taken_by_the_pass_after_a_restart_in_a_team() {
    let server = FakeServer::new();
    let account = new_account();
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let a = Device::with_team_library(&server, account, "dev_a", dir.path()).await;
    a.genesis().await;
    a.pass().await;
    a.keys.create_team_keys(team).await.unwrap();
    a.pass().await;
    let n = Device::with_team_library(&server, account, "dev_n", dir.path()).await;
    let asked = n.try_pass().await;
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    let chosen = n.try_pass().await;
    n.keys.approval_session(request).await.unwrap();
    a.pass().await;
    a.keys.approval_session(request).await.unwrap();
    a.keys.confirm_session(request).await.unwrap();
    let confirmed = n.keys.confirm_session(request).await.unwrap().phase;
    let n = n.restarted().await;

    let pass = n.try_pass().await;

    assert!(asked.is_ok(), "{asked:?}");
    assert!(chosen.is_ok(), "{chosen:?}");
    assert_eq!(confirmed, SessionPhase::Confirmed);
    assert!(pass.is_ok(), "{pass:?}");
    assert!(
        matches!(n.key_state().await, KeyState::Approved { .. }),
        "{:?}",
        n.key_state().await
    );
}
