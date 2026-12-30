// A device that holds no open keys when a restore opens a new epoch: it reads the personal scope's key objects only,
// and its own key calls go up in that epoch while its records wait for the whole refill (0051, Restore).

use secrecy::SecretString;
use serde_json::json;
use tablepro_keys::encoding::{AccountId, RequestId, TeamId, random_uuid};
use tablepro_records::Kind;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{EpochId, ScopeName};
use tablepro_sync::api::key_flows::{
    ApprovalFlows, DeviceFlows, KeyState, LockCause, ResetFlows, ResetKind, SessionPhase, TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::transport::{RejectedCode, TransportError};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::{AfterPage, Device, PersonalLibrary};
use super::harness::{new_account, typed_back};

async fn approver_and_waiting(server: &std::sync::Arc<FakeServer>) -> (AccountId, Device, SecretString, Device) {
    let account = new_account();
    let a = Device::new(server, account, "dev_a").await;
    let recovery = a.genesis().await;
    a.pass().await;
    let n = Device::new(server, account, "dev_n").await;
    n.pass().await;
    (account, a, recovery, n)
}

// The rest of an approval once N asked, each step after a pass.
async fn approve(n: &Device, a: &Device, request: RequestId) {
    n.pass().await;
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    let words = n.keys.approval_session(request).await.unwrap().phase;
    a.pass().await;
    assert_eq!(a.keys.approval_session(request).await.unwrap().phase, words);
    a.keys.confirm_session(request).await.unwrap();
    n.pass().await;
    let approved = n.keys.confirm_session(request).await.unwrap().phase;
    assert_eq!(approved, SessionPhase::Approved);
    n.approve().await;
    n.pass().await;
}

async fn assert_whole(device: &Device, scope: ScopeName, epoch: EpochId) {
    let row = device.scope(scope).await;
    assert_eq!((row.epoch, row.refill), (Some(epoch), false), "{scope}");
    assert_eq!(row.lineage.last().map(|held| held.id), Some(epoch), "{scope}");
    assert!(
        matches!(device.key_state().await, KeyState::Approved { .. }),
        "{:?}",
        device.key_state().await
    );
}

#[tokio::test]
async fn a_waiting_device_asks_and_is_approved_after_a_restore() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_waiting_device_that_restarted_after_a_restore_asks_and_is_approved() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let n = n.restarted().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// No pass ran since the restore, so the first call still names the old epoch: the request waits for the next pass
// instead of failing once and then reading as already pending.
#[tokio::test]
async fn a_request_made_before_the_device_met_the_new_epoch_goes_up_on_the_next_pass() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// The restart loses the request's comparison, so it ends, and the person asks again.
#[tokio::test]
async fn a_request_that_never_went_up_before_a_restart_leaves_the_device_free_to_ask_again() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    n.keys.request_approval().await.unwrap();
    let n = n.restarted().await;
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_request_the_restore_lost_ends_so_the_device_asks_again() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let lost = n.keys.request_approval().await.unwrap();

    let epoch = server.restore(&backup);
    n.pass().await;
    let ended = n.keys.approval_session(lost).await.unwrap().phase;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_eq!(ended, SessionPhase::Expired);
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_request_the_restore_kept_goes_on() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let request = n.keys.request_approval().await.unwrap();

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let again = n.keys.request_approval().await;
    approve(&n, &a, request).await;

    assert!(
        matches!(
            again,
            Err(SyncError::Rejected {
                code: RejectedCode::RequestPending
            })
        ),
        "{again:?}"
    );
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// A confirmed session waits for the approval, which its approver may put back, until the request's own time is over.
#[tokio::test]
async fn a_confirmed_request_the_restore_lost_ends_once_its_time_is_over() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let lost = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(lost).await.unwrap();
    n.pass().await;
    n.keys.approval_session(lost).await.unwrap();
    n.keys.confirm_session(lost).await.unwrap();

    let epoch = server.restore(&backup);
    n.pass().await;
    let waits = n.keys.approval_session(lost).await.unwrap().phase;
    server.advance_clock(601 * 1_000_000);
    n.pass().await;
    n.pass().await;
    let ended = n.keys.approval_session(lost).await.unwrap().phase;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_eq!(waits, SessionPhase::Confirmed);
    assert_eq!(ended, SessionPhase::Expired);
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn the_recovery_key_opens_a_waiting_device_after_a_restore() {
    let server = FakeServer::new();
    let (_, _a, recovery, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    n.keys.recover(recovery).await.unwrap();
    n.approve().await;
    n.pass().await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// The recovery's own push meets the new epoch first: its change set waits, and the next pass sends it.
#[tokio::test]
async fn a_recovery_made_before_the_device_met_the_new_epoch_applies_on_the_next_pass() {
    let server = FakeServer::new();
    let (_, _a, recovery, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    let first = n.keys.recover(recovery).await;
    n.pass().await;
    n.approve().await;
    n.pass().await;

    assert!(
        matches!(first, Err(SyncError::Transport(TransportError::EpochChanged))),
        "{first:?}"
    );
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// A locked device that asks for nothing reaches no personal record, but it still learns the epoch its recovery needs.
#[tokio::test]
async fn the_recovery_key_opens_a_locked_device_after_a_restore() {
    let server = FakeServer::new();
    let (_, a, recovery, n) = approver_and_waiting(&server).await;
    let first = n.keys.request_approval().await.unwrap();
    approve(&n, &a, first).await;
    let recovery = a.replace(recovery).await;
    a.pass().await;
    server.unapprove(&n.row);
    n.pass().await;
    let locked = n.key_state().await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let read = n.scope(ScopeName::Personal).await;
    n.keys.recover(recovery).await.unwrap();
    n.approve().await;
    n.pass().await;

    assert_eq!(
        locked,
        KeyState::Locked {
            cause: LockCause::LeftOutOfRotation
        }
    );
    assert_eq!((read.epoch, read.refill), (Some(epoch), true));
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn the_first_set_up_of_keys_works_after_a_restore() {
    let server = FakeServer::new();
    let mac = Device::new(&server, new_account(), "dev_mac").await;
    mac.pass().await;

    let epoch = server.restore(&server.backup());
    mac.genesis().await;
    mac.pass().await;

    assert_whole(&mac, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_waiting_device_s_reset_goes_up_after_a_restore_and_again_when_a_restore_lost_it() {
    let server = FakeServer::new();
    let (account, _a, _, n) = approver_and_waiting(&server).await;
    server.set_step_up(&n.row, true);
    let resets = || {
        server
            .records(ScopeOwner::Personal(account))
            .into_iter()
            .filter(|record| record.kind.as_str() == "key.reset")
            .count()
    };

    let backup = server.backup();
    server.restore(&backup);
    n.pass().await;
    let draft = n.keys.begin_reset(ResetKind::StartEmpty).await.unwrap();
    n.keys
        .finish_reset_proposal(draft.draft, typed_back(&draft))
        .await
        .unwrap();
    let sent = resets();
    server.restore(&backup);
    let lost = resets();
    n.pass().await;
    n.pass().await;

    assert_eq!((sent, lost, resets()), (1, 0, 1));
}

// Before the approval the device neither takes the epoch as whole nor sends a record, whatever its keys-only reads
// brought.
#[tokio::test]
async fn a_waiting_device_holds_its_records_back_until_it_refilled_whole() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::with_library(&server, account, "dev_a", PersonalLibrary::new()).await;
    a.genesis().await;
    a.pass().await;
    let library = PersonalLibrary::new();
    let n = Device::with_library(&server, account, "dev_n", library.clone()).await;
    n.pass().await;
    let before = n.scope(ScopeName::Personal).await;
    let record = Uuid::from_u128(0xA1);
    library.connections.put(
        &tablepro_records::record_id::uuid_id(record),
        json!({"name": "Prod", "type": "PostgreSQL", "host": "db", "port": 5432, "username": "app"}),
    );
    library.vault.set(record, "secret");
    let data = || {
        server
            .records(ScopeOwner::Personal(account))
            .into_iter()
            .filter(|record| {
                record.deleted.is_none() && matches!(record.kind.known(), Some(Kind::Connection | Kind::SecretEnvelope))
            })
            .count()
    };

    let epoch = server.restore(&server.backup());
    n.pass().await;
    n.pass().await;
    let waiting = n.scope(ScopeName::Personal).await;
    let held = data();
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;
    n.pass().await;

    assert_eq!((waiting.epoch, waiting.refill), (Some(epoch), true));
    assert_eq!(waiting.lineage, before.lineage);
    assert_eq!(held, 0);
    assert_whole(&n, ScopeName::Personal, epoch).await;
    assert_eq!(data(), 2);
}

#[tokio::test]
async fn a_refill_cut_off_after_a_page_takes_no_epoch() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let before = n.scope(ScopeName::Personal).await.epoch;

    let epoch = server.restore(&server.backup());
    n.wire.after_next_page(AfterPage::LinkDown);
    let cut = n.try_pass().await;
    let half = n.scope(ScopeName::Personal).await;
    let n = n.restarted().await;
    let after_restart = n.scope(ScopeName::Personal).await;
    n.wire.set_offline(false);
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert!(cut.is_err(), "{cut:?}");
    assert_eq!((half.epoch, half.refill), (before, true));
    assert_eq!(after_restart, half);
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn an_epoch_that_changes_halfway_through_a_refill_is_the_one_taken() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;

    let first = server.restore(&server.backup());
    n.wire.after_next_page(AfterPage::NewEpoch);
    n.pass().await;
    let newest = server.epoch();
    let read = n.scope(ScopeName::Personal).await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_ne!(first, newest);
    assert_eq!((read.epoch, read.refill), (Some(newest), true));
    assert_whole(&n, ScopeName::Personal, newest).await;
}

// A team scope opens no key to be read, so it takes the epoch before the approval, and the team's key comes with it.
#[tokio::test]
async fn a_waiting_device_of_a_team_takes_both_scopes_epochs_and_the_team_s_key() {
    let server = FakeServer::new();
    let account = new_account();
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let a = Device::with_team_library(&server, account, "dev_a", dir.path()).await;
    a.genesis().await;
    a.pass().await;
    a.keys.create_team_keys(team).await.unwrap();
    a.pass().await;
    let n = Device::with_team_library(&server, account, "dev_n", dir.path()).await;
    n.pass().await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let n = n.restarted().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;
    n.pass().await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
    assert_whole(&n, ScopeName::Team(team), epoch).await;
    assert!(n.keys.team_keys(team).await.unwrap().holder);
}

// A member who waits for the team's key is approved in their own account, so both scopes refill whole and the team's
// key comes as it would have.
#[tokio::test]
async fn a_member_who_waits_for_the_team_s_key_gets_it_after_a_restore() {
    let server = FakeServer::new();
    let (owner, member) = (new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner, Role::Owner), (member, Role::Editor)]);
    let dir = tempfile::tempdir().unwrap();
    let a = Device::with_team_library(&server, owner, "dev_a", dir.path()).await;
    let b = Device::with_team_library(&server, member, "dev_b", dir.path()).await;
    for device in [&a, &b] {
        device.genesis().await;
        device.pass().await;
    }
    a.keys.create_team_keys(team).await.unwrap();
    a.pass().await;
    b.pass().await;

    let epoch = server.restore(&server.backup());
    b.pass().await;
    let waits = b.keys.team_keys(team).await.unwrap().holder;
    a.pass().await;
    a.keys.confirm_member(team, member).await.unwrap();
    a.pass().await;
    b.pass().await;

    assert!(!waits);
    assert_whole(&b, ScopeName::Personal, epoch).await;
    assert_whole(&b, ScopeName::Team(team), epoch).await;
    assert!(b.keys.team_keys(team).await.unwrap().holder);
}

// The restore forgot N's approval, which N does not know of, until its approver puts it back.
#[tokio::test]
async fn a_device_whose_approval_the_restore_lost_is_whole_once_its_approver_put_it_back() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    let epoch = server.restore(&backup);
    n.pass().await;
    a.pass().await;
    n.approve().await;
    n.pass().await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}
