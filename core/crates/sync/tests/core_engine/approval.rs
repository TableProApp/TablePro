// A new device whose person confirmed the words before a pass brought the approver's change set in, and whose app
// quit before it read the session again: the next pass takes the approval (0054, `key_pending`; 0056, Approving a
// device).

use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{ApprovalFlows, KeyState, LockCause, MemberKeyStatus, SessionPhase, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyVersionRow, Row, RowKey};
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

// Replace Recovery Key leaves N out, so N locks and asks again from A. The server no longer approves the key device N
// holds, so its passes read the personal scope's key objects only: A's `nonce` step, then its approval (0056, Rotation,
// A device left out; 0051, Before approval).
#[tokio::test]
async fn a_device_a_rotation_left_out_asks_again_and_is_approved() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let recovery = a.genesis().await;
    let n = Device::new(&server, account, "dev_n").await;
    n.pass().await;
    let first = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(first).await.unwrap();
    n.pass().await;
    n.keys.approval_session(first).await.unwrap();
    a.pass().await;
    a.keys.approval_session(first).await.unwrap();
    a.keys.confirm_session(first).await.unwrap();
    n.pass().await;
    n.keys.confirm_session(first).await.unwrap();
    n.approve().await;
    n.pass().await;
    a.replace(recovery).await;
    a.pass().await;
    server.unapprove(&n.row);
    n.pass().await;
    let locked = n.key_state().await;

    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    let n_words = n.keys.approval_session(request).await.unwrap().phase;
    a.pass().await;
    let a_words = a.keys.approval_session(request).await.unwrap().phase;
    a.keys.confirm_session(request).await.unwrap();
    n.pass().await;
    let approved = n.keys.confirm_session(request).await.unwrap().phase;

    assert_eq!(
        locked,
        KeyState::Locked {
            cause: LockCause::LeftOutOfRotation
        }
    );
    assert!(matches!(n_words, SessionPhase::Compare { .. }), "{n_words:?}");
    assert_eq!(n_words, a_words);
    assert_eq!(approved, SessionPhase::Approved);
    assert!(
        matches!(n.key_state().await, KeyState::Approved { av, .. } if av.get() == 2),
        "{:?}",
        n.key_state().await
    );
}

// An account whose device A made a team's key, and its device N, which pulled the team's key objects while it waited
// and was then approved by A's words.
async fn approved_after_a_team_key() -> (AccountId, TeamId, Device, Device) {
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
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    n.keys.approval_session(request).await.unwrap();
    a.pass().await;
    a.keys.approval_session(request).await.unwrap();
    a.keys.confirm_session(request).await.unwrap();
    n.pass().await;
    let approved = n.keys.confirm_session(request).await.unwrap().phase;
    assert_eq!(approved, SessionPhase::Approved);
    (account, team, a, n)
}

// E2E W12: nothing new comes from the team after the approval, so N holds the key once approved, with no restart and no
// snapshot of the team pulled again.
#[tokio::test]
async fn a_device_approved_after_its_account_made_a_team_key_holds_that_key_at_once() {
    let (account, team, _a, n) = approved_after_a_team_key().await;
    n.pass().await;

    let keys = n.keys.team_keys(team).await.unwrap();

    assert!(keys.holder && keys.holders_known, "{keys:?}");
    assert!(
        keys.members
            .iter()
            .any(|member| member.account == account && member.status == MemberKeyStatus::Holder),
        "{keys:?}"
    );
}

// A device an earlier build left holding a team's version with no holders read, though it holds the key objects that say
// who does: its next pass reads them once the team's pull caught up, with nothing new from the team.
#[tokio::test]
async fn a_team_version_left_with_no_holders_read_is_read_at_the_next_pass() {
    let (_account, team, _a, n) = approved_after_a_team_key().await;
    n.pass().await;
    let scope = ScopeName::Team(team);
    let mut txn = n.state.begin().await.unwrap();
    let Some(Row::KeyVersion(row)) = txn.get(&RowKey::KeyVersion(scope, KeyPurpose::Team)).await.unwrap() else {
        panic!("no team version");
    };
    txn.put(Row::KeyVersion(KeyVersionRow {
        holders: Vec::new(),
        ..row
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    let left = n.keys.team_keys(team).await.unwrap();

    n.pass().await;

    let keys = n.keys.team_keys(team).await.unwrap();
    assert!(!left.holder && !left.holders_known, "{left:?}");
    assert!(keys.holder && keys.holders_known, "{keys:?}");
}
