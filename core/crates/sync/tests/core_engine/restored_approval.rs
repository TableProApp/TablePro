// A device that holds no open keys when a restore opens a new epoch: it reads the personal scope's key objects only,
// and its own key calls go up in that epoch while its records wait for the whole refill (0051, Restore).

use std::sync::atomic::Ordering;

use secrecy::SecretString;
use serde_json::json;
use tablepro_keys::encoding::{AccountId, RequestId, TeamId, random_uuid};
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{EpochId, ScopeName};
use tablepro_sync::api::key_flows::{
    ApprovalFlows, DeviceFlows, KeyState, LockCause, ResetFlows, ResetKind, SessionPhase, ShownAs, TeamFlows,
};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{RowKey, RowRange, Table};
use tablepro_sync::api::team_library::TeamLibraryControl;
use tablepro_sync::api::transport::{RejectedCode, TransportError};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::{AfterPage, Device, PersonalLibrary};
use super::harness::{new_account, typed_back};
use super::team_library_sealed::{FIRST, joined, publish, query, sql};
use super::team_secrets::{pulled, secrets, with_password};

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
pub(super) async fn approve(n: &Device, a: &Device, request: RequestId) {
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
    n.pass().await;
}

// N's person confirmed the words, and A's did not yet.
async fn confirmed_by_n(n: &Device, a: &Device) -> RequestId {
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;
    a.keys.choose_request(request).await.unwrap();
    n.pass().await;
    n.keys.approval_session(request).await.unwrap();
    let confirmed = n.keys.confirm_session(request).await.unwrap().phase;
    assert_eq!(confirmed, SessionPhase::Confirmed);
    request
}

fn assert_epoch_changed<T: std::fmt::Debug>(answer: &Result<T, SyncError>) {
    assert!(
        matches!(answer, Err(SyncError::Transport(TransportError::EpochChanged))),
        "{answer:?}"
    );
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

// No approval can answer a request the server lost, so a confirmed one ends without waiting out its time.
#[tokio::test]
async fn a_confirmed_request_the_restore_lost_ends_so_the_device_asks_again() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let lost = confirmed_by_n(&n, &a).await;

    let epoch = server.restore(&backup);
    n.pass().await;
    n.pass().await;
    let ended = n.keys.approval_session(lost).await.unwrap().phase;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert_eq!(ended, SessionPhase::Expired);
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_confirmed_request_the_restore_lost_leaves_the_recovery_key_free() {
    let server = FakeServer::new();
    let (_, a, recovery, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    confirmed_by_n(&n, &a).await;

    let epoch = server.restore(&backup);
    n.pass().await;
    n.pass().await;
    n.keys.recover(recovery).await.unwrap();
    n.pass().await;

    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn the_recovery_key_opens_a_waiting_device_after_a_restore() {
    let server = FakeServer::new();
    let (_, _a, recovery, n) = approver_and_waiting(&server).await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    n.keys.recover(recovery).await.unwrap();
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
    n.pass().await;
    let locked = n.key_state().await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let read = n.scope(ScopeName::Personal).await;
    n.keys.recover(recovery).await.unwrap();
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
    add_connection(&library, LATE);

    let epoch = server.restore(&server.backup());
    n.pass().await;
    n.pass().await;
    let waiting = n.scope(ScopeName::Personal).await;
    let held = personal_data(&server, account);
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;
    n.pass().await;

    assert_eq!((waiting.epoch, waiting.refill), (Some(epoch), true));
    assert_eq!(waiting.lineage, before.lineage);
    assert_eq!(held, 0);
    assert_whole(&n, ScopeName::Personal, epoch).await;
    assert_eq!(personal_data(&server, account), 2);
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

// The owner's confirmation names the epoch its team scope holds, so the first one asks for a pass that reads the new one.
#[tokio::test]
async fn an_owner_s_confirmation_in_the_old_epoch_asks_for_a_pass_and_works_after_it() {
    let server = FakeServer::new();
    let (owner, member) = (new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner, Role::Owner), (member, Role::Editor)]);
    let dir = tempfile::tempdir().unwrap();
    let a = joined(&server, owner, "dev_a", dir.path()).await;
    let b = joined(&server, member, "dev_b", dir.path()).await;
    a.keys.create_team_keys(team).await.unwrap();
    a.pass().await;
    b.pass().await;

    let epoch = server.restore(&server.backup());
    a.wake.take();
    let first = a.keys.confirm_member(team, member, ShownAs::default()).await;
    let asked = a.wake.take();
    a.pass().await;
    a.keys.confirm_member(team, member, ShownAs::default()).await.unwrap();
    b.pass().await;

    assert_epoch_changed(&first);
    assert!(asked.is_some());
    assert_whole(&b, ScopeName::Personal, epoch).await;
    assert_whole(&b, ScopeName::Team(team), epoch).await;
    assert!(b.keys.team_keys(team).await.unwrap().holder);
}

// The approver has not read the new epoch when its person chooses and confirms.
#[tokio::test]
async fn an_approver_s_calls_in_the_old_epoch_ask_for_a_pass_that_sends_them() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let request = n.keys.request_approval().await.unwrap();
    a.pass().await;

    server.restore(&server.backup());
    a.wake.take();
    let chosen = a.keys.choose_request(request).await;
    let asked_to_choose = a.wake.take();
    a.pass().await;
    a.pass().await;
    n.pass().await;
    n.pass().await;
    n.keys.approval_session(request).await.unwrap();
    a.pass().await;
    a.keys.approval_session(request).await.unwrap();
    n.keys.confirm_session(request).await.unwrap();
    let epoch = server.restore(&server.backup());
    a.wake.take();
    let confirmed = a.keys.confirm_session(request).await;
    let asked_to_confirm = a.wake.take();
    a.pass().await;
    a.pass().await;
    n.pass().await;
    n.pass().await;
    n.pass().await;

    assert_epoch_changed(&chosen);
    assert_epoch_changed(&confirmed);
    assert!(asked_to_choose.is_some() && asked_to_confirm.is_some());
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// A pass that could not read the new epoch sends a queued call in the old one again, which must not ask for another
// pass each time.
#[tokio::test]
async fn a_call_repeated_in_the_same_old_epoch_asks_for_one_pass() {
    let server = FakeServer::new();
    let (_, _a, recovery, n) = approver_and_waiting(&server).await;

    server.restore(&server.backup());
    n.wake.take();
    let first = n.keys.recover(recovery.clone()).await;
    let asked = n.wake.take();
    let second = n.keys.recover(recovery).await;
    let asked_again = n.wake.take();

    assert_epoch_changed(&first);
    assert_epoch_changed(&second);
    assert!(asked.is_some());
    assert_eq!(asked_again, None);
}

// The backup holds N's sign-in and not its approval. N keeps the keys it has, and is approved again with a new key
// device.
struct ApprovedAfterBackup {
    server: std::sync::Arc<FakeServer>,
    account: AccountId,
    team: TeamId,
    a: Device,
    recovery: SecretString,
    n: Device,
    library: PersonalLibrary,
    epoch: EpochId,
    _dir: tempfile::TempDir,
}

const LATE: Uuid = Uuid::from_u128(0xA2);

impl ApprovedAfterBackup {
    // N's approval and its first connection are lost, and a second connection waits on N.
    async fn restored() -> Self {
        let server = FakeServer::new();
        let account = new_account();
        let team = TeamId(random_uuid().unwrap());
        server.add_team(team, &[(account, Role::Owner)]);
        let dir = tempfile::tempdir().unwrap();
        let a =
            Device::with_team_library_over(&server, account, "dev_a", dir.path(), Some(PersonalLibrary::new())).await;
        let recovery = a.genesis().await;
        a.pass().await;
        a.keys.create_team_keys(team).await.unwrap();
        a.pass().await;
        let library = PersonalLibrary::new();
        let n = Device::with_team_library_over(&server, account, "dev_n", dir.path(), Some(library.clone())).await;
        n.pass().await;
        let backup = server.backup();
        let request = n.keys.request_approval().await.unwrap();
        approve(&n, &a, request).await;
        n.pass().await;
        add_connection(&library, Uuid::from_u128(0xA1));
        n.pass().await;
        let world = Self {
            epoch: server.restore(&backup),
            server,
            account,
            team,
            a,
            recovery,
            n,
            library,
            _dir: dir,
        };
        add_connection(&world.library, LATE);
        world
    }

    fn data(&self) -> usize {
        personal_data(&self.server, self.account)
    }

    async fn assert_waits_with_its_keys(&self) {
        assert!(
            matches!(self.n.key_state().await, KeyState::NeedsApproval { request: None }),
            "{:?}",
            self.n.key_state().await
        );
        let row = self.n.scope(ScopeName::Personal).await;
        assert_eq!((row.epoch, row.refill), (Some(self.epoch), true));
        let mut txn = self.n.state.begin().await.unwrap();
        assert!(txn.get(&RowKey::KeyPin(self.account)).await.unwrap().is_some());
        assert!(!txn.scan(&RowRange::Table(Table::KeyVersions)).await.unwrap().is_empty());
        assert_eq!(self.data(), 0);
        assert_eq!(self.library.vault.password(LATE).as_deref(), Some("secret"));
    }

    async fn assert_all_back(&self) {
        assert_whole(&self.n, ScopeName::Personal, self.epoch).await;
        assert_whole(&self.n, ScopeName::Team(self.team), self.epoch).await;
        assert!(self.n.keys.team_keys(self.team).await.unwrap().holder);
        assert_eq!(self.data(), 4);
        let stored = self.server.records(ScopeOwner::Personal(self.account));
        assert!(
            stored
                .iter()
                .all(|record| !format!("{:?}", record.fields).contains("\"secret\""))
        );
    }
}

fn add_connection(library: &PersonalLibrary, record: Uuid) {
    library.connections.put(
        &tablepro_records::record_id::uuid_id(record),
        json!({"name": "Prod", "type": "PostgreSQL", "host": "db", "port": 5432, "username": "app"}),
    );
    library.vault.set(record, "secret");
}

fn personal_data(server: &FakeServer, account: AccountId) -> usize {
    server
        .records(ScopeOwner::Personal(account))
        .into_iter()
        .filter(|record| {
            record.deleted.is_none() && matches!(record.kind.known(), Some(Kind::Connection | Kind::SecretEnvelope))
        })
        .count()
}

#[tokio::test]
async fn a_device_whose_approval_the_restore_lost_asks_again_and_keeps_what_it_holds() {
    let world = ApprovedAfterBackup::restored().await;
    world.n.pass().await;
    world.n.pass().await;
    world.assert_waits_with_its_keys().await;

    let request = world.n.keys.request_approval().await.unwrap();
    approve(&world.n, &world.a, request).await;
    world.n.pass().await;

    world.assert_all_back().await;
}

#[tokio::test]
async fn a_device_whose_approval_the_restore_lost_asks_again_after_a_restart() {
    let mut world = ApprovedAfterBackup::restored().await;
    world.n.pass().await;
    world.n.pass().await;
    world.n = world.n.restarted().await;
    world.n.pass().await;
    world.assert_waits_with_its_keys().await;

    let request = world.n.keys.request_approval().await.unwrap();
    approve(&world.n, &world.a, request).await;
    world.n.pass().await;

    world.assert_all_back().await;
}

#[tokio::test]
async fn the_recovery_key_opens_a_device_whose_approval_the_restore_lost() {
    let world = ApprovedAfterBackup::restored().await;
    world.n.pass().await;
    world.n.pass().await;
    world.assert_waits_with_its_keys().await;

    world.n.keys.recover(world.recovery.clone()).await.unwrap();
    world.n.pass().await;
    world.n.pass().await;

    world.assert_all_back().await;
}

// The server lost the account's `av` 2, which N read and only A can put back.
#[tokio::test]
async fn a_backup_older_than_the_keys_a_waiting_device_read_sends_it_to_a_device_that_has_them() {
    let server = FakeServer::new();
    let (_, a, recovery, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let newer = a.replace(recovery).await;
    a.pass().await;
    n.pass().await;

    let epoch = server.restore(&backup);
    n.pass().await;
    let recovered = n.keys.recover(newer.clone()).await;
    let reset = n.keys.begin_reset(ResetKind::StartEmpty).await;
    a.pass().await;
    n.pass().await;
    n.keys.recover(newer).await.unwrap();
    n.pass().await;

    assert!(matches!(recovered, Err(SyncError::KeysNotRestored)), "{recovered:?}");
    assert!(matches!(reset, Err(SyncError::KeysNotRestored)), "{reset:?}");
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// A put the keys back and N did not read them yet, so N's first try asks for the pass that does.
#[tokio::test]
async fn a_recovery_tried_before_the_device_read_the_keys_put_back_asks_for_a_pass_and_works_after_it() {
    let server = FakeServer::new();
    let (_, a, recovery, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let newer = a.replace(recovery).await;
    a.pass().await;
    n.pass().await;

    let epoch = server.restore(&backup);
    n.pass().await;
    a.pass().await;
    n.wake.take();
    let first = n.keys.recover(newer.clone()).await;
    let asked = n.wake.take();
    n.pass().await;
    n.keys.recover(newer).await.unwrap();
    n.pass().await;

    assert!(matches!(first, Err(SyncError::KeysNotRestored)), "{first:?}");
    assert!(asked.is_some());
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_new_sign_in_recovers_from_a_backup_older_than_the_keys_when_no_device_has_them() {
    let server = FakeServer::new();
    let (account, a, recovery, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    let newer = a.replace(recovery.clone()).await;
    a.pass().await;
    n.pass().await;

    let epoch = server.restore(&backup);
    drop(a);
    n.pass().await;
    let stuck = n.keys.recover(newer).await;
    let fresh = Device::new(&server, account, "dev_n2").await;
    fresh.pass().await;
    fresh.keys.recover(recovery).await.unwrap();
    fresh.pass().await;

    assert!(matches!(stuck, Err(SyncError::KeysNotRestored)), "{stuck:?}");
    assert_whole(&fresh, ScopeName::Personal, epoch).await;
}

#[tokio::test]
async fn a_waiting_device_killed_before_it_took_the_epoch_takes_it_on_the_next_pass() {
    let server = FakeServer::new();
    let (_, a, _, n) = approver_and_waiting(&server).await;
    let before = n.scope(ScopeName::Personal).await;

    let epoch = server.restore(&server.backup());
    n.kill_adoption.store(true, Ordering::SeqCst);
    let killed = n.try_pass().await;
    let n = n.restarted().await;
    let kept = n.scope(ScopeName::Personal).await;
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert!(killed.is_err(), "{killed:?}");
    assert_eq!((kept.epoch, kept.refill), (before.epoch, true));
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// A's rotation went back and the epoch did not land, so the next pass pushes the same objects back again.
#[tokio::test]
async fn an_approver_killed_between_its_push_back_and_the_epoch_pushes_back_again() {
    let server = FakeServer::new();
    let (_, a, recovery, n) = approver_and_waiting(&server).await;
    let backup = server.backup();
    a.replace(recovery).await;
    a.pass().await;

    let epoch = server.restore(&backup);
    a.kill_adoption.store(true, Ordering::SeqCst);
    let killed = a.try_pass().await;
    let a = a.restarted().await;
    let kept = a.scope(ScopeName::Personal).await;
    a.pass().await;
    assert_whole(&a, ScopeName::Personal, epoch).await;
    n.pass().await;
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;

    assert!(killed.is_err(), "{killed:?}");
    assert!(kept.refill && kept.epoch != Some(epoch));
    assert_whole(&n, ScopeName::Personal, epoch).await;
}

// The server answers in the new epoch, then in the old one again. N opened nothing in either, so it follows, and holds
// its records back all the same.
#[tokio::test]
async fn a_waiting_device_follows_an_epoch_that_flips_back_and_sends_nothing_before_its_approval() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::with_library(&server, account, "dev_a", PersonalLibrary::new()).await;
    a.genesis().await;
    a.pass().await;
    let library = PersonalLibrary::new();
    let n = Device::with_library(&server, account, "dev_n", library.clone()).await;
    n.pass().await;
    add_connection(&library, LATE);
    let old = server.backup();
    let first = server.epoch();

    let second = server.restore(&old);
    n.pass().await;
    let flipped = n.scope(ScopeName::Personal).await;
    server.serve_again(&old);
    n.pass().await;
    n.pass().await;
    let back = n.scope(ScopeName::Personal).await;
    let held = personal_data(&server, account);
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;
    n.pass().await;

    assert_eq!((flipped.epoch, flipped.refill), (Some(second), true));
    assert_eq!((back.epoch, back.refill), (Some(first), true));
    assert_eq!(held, 0);
    assert_whole(&n, ScopeName::Personal, first).await;
    assert_eq!(personal_data(&server, account), 2);
}

#[tokio::test]
async fn a_waiting_device_of_a_team_with_passwords_and_sealed_items_opens_them_all_once_approved() {
    let server = FakeServer::new();
    let account = new_account();
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let a = joined(&server, account, "dev_a", dir.path()).await;
    a.keys.create_team_keys(team).await.unwrap();
    a.pass().await;
    server.set_sealed_library(true);
    server.set_library(team, Some(LibraryState::Sealed));
    a.pass().await;
    a.sync
        .publish_team_connections(team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    publish(&a, team, vec![query(FIRST, "Users", "select 1")]).await;
    let n = Device::with_team_library(&server, account, "dev_n", dir.path()).await;
    n.pass().await;

    let epoch = server.restore(&server.backup());
    n.pass().await;
    let waiting = (sql(&n, team, FIRST), secrets(&n, team).await);
    let request = n.keys.request_approval().await.unwrap();
    approve(&n, &a, request).await;
    pulled(&n).await;
    n.pass().await;

    assert_eq!(waiting, (None, Vec::new()));
    assert_eq!(sql(&n, team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(
        secrets(&n, team).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
    assert_whole(&n, ScopeName::Team(team), epoch).await;
}
