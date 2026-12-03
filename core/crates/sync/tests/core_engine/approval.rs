// A new device whose person confirmed the words before a pass brought the approver's change set in, and whose app
// quit before it read the session again: the next pass takes the approval (0054, `key_pending`; 0056, Approving a
// device).

use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_records::envelope::SecretKind;
use tablepro_sync::api::control::{PassReason, SyncControl};
use tablepro_sync::api::ids::{KindName, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{ApprovalFlows, KeyState, LockCause, MemberKeyStatus, SessionPhase, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{
    HeldReason, HeldRow, KeyVersionRow, Row, RowKey, RowRange, ScopeRow, StoppedCause, Table,
};
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecret, TeamSecrets};
use tablepro_sync::api::transport::{Proof, PullRequest, Transport};
use tablepro_sync_testing::FakeServer;
use uuid::Uuid;

use super::device::{Call, Device};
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

// E2E O9: the server allows 120 calls a minute per sign-in and the sheet polls every 1.5 s, so each poll reads the
// scopes body and the personal scope only, where the session's steps arrive, whatever teams the account is in. A pass
// over everything also reads the team.
#[tokio::test]
async fn an_approval_poll_reads_the_scopes_body_and_the_personal_scope_alone() {
    let server = FakeServer::new();
    let account = new_account();
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let a = Device::with_team_library(&server, account, "dev_a", dir.path()).await;
    a.genesis().await;
    a.pass().await;
    let n = Device::with_team_library(&server, account, "dev_n", dir.path()).await;
    n.try_pass().await.unwrap();
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();

    let brought = calls_of(&n, PassReason::ApprovalPoll).await;
    let idle = calls_of(&n, PassReason::ApprovalPoll).await;
    let words = n.keys.approval_session(request).await.unwrap().phase;
    let full = calls_of(&n, PassReason::KeyFlow).await;

    // A page that brings records is followed by the one that says the pull caught up.
    assert_eq!(brought.first(), Some(&Call::Scopes), "{brought:?}");
    assert!(
        brought[1..].iter().all(|call| *call == Call::Pull(ScopeName::Personal)),
        "{brought:?}"
    );
    assert_eq!(idle, [Call::Scopes, Call::Pull(ScopeName::Personal)]);
    assert!(matches!(words, SessionPhase::Compare { .. }), "{words:?}");
    assert!(full.contains(&Call::Pull(ScopeName::Team(team))), "{full:?}");
}

// A team stopped on catching up has its report sent again on every pass that sends them; the approver's sheet poll
// sends none, nor anything else beside its two reads.
#[tokio::test]
async fn an_approval_poll_sends_no_team_s_stop_report() {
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
    let scope = ScopeName::Team(team);
    let mut txn = a.state.begin().await.unwrap();
    let Some(Row::KeyVersion(mut row)) = txn.get(&RowKey::KeyVersion(scope, KeyPurpose::Team)).await.unwrap() else {
        panic!("no team version");
    };
    row.stop(StoppedCause::CatchUp);
    txn.put(Row::KeyVersion(row)).await.unwrap();
    txn.commit().await.unwrap();
    calls_of(&a, PassReason::ApprovalPoll).await;

    let polled = calls_of(&a, PassReason::ApprovalPoll).await;
    let full = calls_of(&a, PassReason::KeyFlow).await;

    assert_eq!(polled, [Call::Scopes, Call::Pull(ScopeName::Personal)]);
    assert!(full.contains(&Call::ReportStopped(team)), "{full:?}");
}

async fn calls_of(device: &Device, why: PassReason) -> Vec<Call> {
    let before = device.wire.calls().len();
    device.sync.run_pass(why).await.unwrap();
    device.wire.calls()[before..].to_vec()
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
// and was then approved by A's words. The folder holds both Team Library stores, which outlive each pass.
async fn approved_after_a_team_key() -> (AccountId, TeamId, Device, Device, tempfile::TempDir) {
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
    (account, team, a, n, dir)
}

// E2E W12: nothing new comes from the team after the approval, so N holds the key once approved, with no restart and no
// snapshot of the team pulled again.
#[tokio::test]
async fn a_device_approved_after_its_account_made_a_team_key_holds_that_key_at_once() {
    let (account, team, _a, n, _dir) = approved_after_a_team_key().await;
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
    let (_account, team, _a, n, _dir) = approved_after_a_team_key().await;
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

// A's connection with its password, published to the team.
async fn publish_with_password(a: &Device, team: TeamId) -> Uuid {
    let id = Uuid::new_v4();
    let connection = TeamConnection {
        id,
        settings: json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432,
            "database": "shop", "username": "app"}),
        secrets: TeamSecrets::Set(vec![TeamSecret {
            kind: SecretKind::Password,
            value: SecretString::from("s3cret".to_owned()),
        }]),
    };
    let published = a.sync.publish_team_connections(team, vec![connection]).await.unwrap();
    assert_eq!(
        (published.unsent, published.secrets_left_out),
        (0, None),
        "{published:?}"
    );
    id
}

// N's pass, then the person approves the team's change in the Review sheet.
async fn pulled_and_approved(n: &Device) {
    n.pass().await;
    for approval in n.sync.approvals().await.unwrap() {
        n.sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
}

async fn team_passwords(n: &Device, team: TeamId, id: Uuid) -> Vec<(SecretKind, String)> {
    n.sync
        .team_connection_secrets(team, id.hyphenated().to_string())
        .await
        .unwrap()
        .into_iter()
        .map(|secret| (secret.kind, secret.value.expose_secret().to_owned()))
        .collect()
}

// E2E W12b: N's team pull before the approval met the version record A signed, which N could not verify with no pin of
// its own account, so it placed no version in force. Once approved N holds the key, and the password A publishes after
// opens on N with no relaunch.
#[tokio::test]
async fn a_team_password_published_after_a_device_was_approved_opens_on_it() {
    let (_account, team, a, n, _dir) = approved_after_a_team_key().await;
    n.pass().await;
    let id = publish_with_password(&a, team).await;

    pulled_and_approved(&n).await;
    let again = n.pass().await;

    assert_eq!(
        team_passwords(&n, team, id).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
    assert_eq!(n.scope(ScopeName::Team(team)).await.key_version, Version::new(1).ok());
    assert_eq!(again.pulled, 0, "{again:?}");
}

async fn held_envelopes(n: &Device, team: TeamId) -> Vec<HeldReason> {
    let mut txn = n.state.begin().await.unwrap();
    txn.scan(&RowRange::Scope(Table::Held, ScopeName::Team(team)))
        .await
        .unwrap()
        .into_iter()
        .filter_map(|row| match row {
            Row::Held(row) if row.key.kind.as_str() == "secret_envelope" => Some(row.reason),
            _ => None,
        })
        .collect()
}

// What an earlier build left on the PC in E2E W12b: no version in force at the team's cursor, and A's password, served
// in order after the approval, held as unreadable. After a relaunch the next pass reads the team again and opens it.
#[tokio::test]
async fn a_team_password_an_earlier_build_held_as_unreadable_opens_after_a_relaunch() {
    let (_account, team, a, n, _dir) = approved_after_a_team_key().await;
    n.pass().await;
    let id = publish_with_password(&a, team).await;
    let scope = ScopeName::Team(team);
    let row = n.scope(scope).await;
    let page = n
        .wire
        .pull(PullRequest {
            scope,
            cursor: row.cursor.clone(),
            limit: None,
            proof: Proof::None,
        })
        .await
        .unwrap();
    let envelope = page
        .records
        .into_iter()
        .find(|record| record.kind.as_str() == "secret_envelope")
        .unwrap();
    let mut txn = n.state.begin().await.unwrap();
    txn.put(Row::Scope(ScopeRow {
        key_version: None,
        ..row
    }))
    .await
    .unwrap();
    txn.put(Row::Held(HeldRow {
        key: RecordKey::new(
            scope,
            KindName::parse("secret_envelope").unwrap(),
            envelope.record_id.clone(),
        ),
        reason: HeldReason::Unreadable,
        record: envelope,
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    let n = n.restarted().await;

    pulled_and_approved(&n).await;

    assert_eq!(
        team_passwords(&n, team, id).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
    assert_eq!(held_envelopes(&n, team).await, Vec::new());
}
