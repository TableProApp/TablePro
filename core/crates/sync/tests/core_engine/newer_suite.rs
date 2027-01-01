// Key objects of a suite this build does not know (0051, Key suites): each waits in the state file, whole, until a build
// that reads it takes it, and nothing is written meanwhile under a key it may have replaced.

use serde_json::{Value, json};
use tablepro_keys::KeysError;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, TeamId, Version, random_uuid, uuid_to_wire};
use tablepro_sync::api::control::{PassReason, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, CancelWith, DeviceFlows, KeyState, LockCause, MemberKeyStatus, ResetFlows, ResetKind,
    ResetState, ShownAs, TeamFlows, TeamKeys, VaultKeyAt,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{HeldRow, KeyVersionState, Row, RowKey, RowRange, StoppedCause, Table};
use tablepro_sync::api::team_encryption::TeamAccess;
use tablepro_sync::api::team_library::{LibraryPlace, QueryMoveState, TeamLibraryControl, TeamLibraryError};
use tablepro_sync::keys::{Clock as _, SystemClock};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{ScopeOwner, StoredRecord};

use super::device::Device;
use super::harness::{new_account, typed_back};
use super::team_encryption::key_is;
use super::team_library_sealed::{FIRST, QUERY, SECOND, World, id, mover, moving, publish, query, shared_world, sql};

const NEWER: &str = "tp2";

pub(super) async fn held(device: &Device, scope: ScopeName) -> Vec<HeldRow> {
    device
        .state
        .begin()
        .await
        .unwrap()
        .scan(&RowRange::Scope(Table::Held, scope))
        .await
        .unwrap()
        .into_iter()
        .filter_map(|row| match row {
            Row::Held(row) if row.key.kind.is_key() => Some(row),
            _ => None,
        })
        .collect()
}

fn owner_of(scope: ScopeName, account: AccountId) -> ScopeOwner {
    ScopeOwner::of(scope, account)
}

fn kind_of(name: &str) -> tablepro_records::Kind {
    tablepro_sync::api::ids::KindName::parse(name).unwrap().known().unwrap()
}

// One id of each kind of key object, in the scope it lives in.
fn one_of_each(account: AccountId, team: TeamId) -> Vec<(ScopeName, &'static str, String)> {
    let me = account.to_wire();
    let team_id = uuid_to_wire(team.0);
    let other = AccountId(random_uuid().unwrap()).to_wire();
    let device = KeyDeviceId(random_uuid().unwrap()).to_wire();
    let session = uuid_to_wire(random_uuid().unwrap());
    let reset = uuid_to_wire(random_uuid().unwrap());
    let personal = ScopeName::Personal;
    let in_team = ScopeName::Team(team);
    vec![
        (personal, "key.account", format!("{me}/2")),
        (personal, "key.device", format!("{me}/{device}/2")),
        (personal, "key.recovery", format!("{me}/2")),
        (personal, "key.reset", format!("{me}/{reset}")),
        (personal, "key.cancel", format!("{me}/{reset}")),
        (personal, "key.request", session.clone()),
        (personal, "key.sas", format!("{session}/nonce")),
        (personal, "key.sas", format!("{session}/reveal")),
        (personal, "key.sas", format!("{session}/cancel")),
        (personal, "key.version", format!("{me}/personal/2")),
        (personal, "key.version", format!("{me}/history/2")),
        (personal, "key.ring", format!("{me}/personal/2")),
        (personal, "key.wrap", format!("{me}/personal/2/account/{me}/2")),
        (personal, "key.wrap", format!("{me}/account/2/device/{device}/2")),
        (personal, "key.wrap", format!("{me}/trust/2/device/{device}/2")),
        (in_team, "key.member", format!("{other}/1")),
        (in_team, "key.version", format!("{team_id}/team/2")),
        (in_team, "key.ring", format!("{team_id}/team/2")),
        (in_team, "key.wrap", format!("{team_id}/team/2/account/{me}/1")),
    ]
}

fn newer_body(record_id: &str) -> Value {
    json!({"suite": NEWER, "made_up": record_id})
}

async fn lost(device: &Device, objects: &[(ScopeName, &'static str, String)]) -> Vec<String> {
    let mut lost = Vec::new();
    for (scope, kind, id) in objects {
        let kept = held(device, *scope).await.into_iter().any(|row| {
            row.key.kind.as_str() == *kind
                && row.key.record_id == *id
                && row
                    .record
                    .fields_json
                    .as_deref()
                    .is_some_and(|text| serde_json::from_str::<Value>(text).unwrap() == newer_body(id))
        });
        if !kept {
            lost.push(format!("{kind} {id}"));
        }
    }
    lost
}

pub(super) async fn owner_with_team(server: &std::sync::Arc<FakeServer>) -> (AccountId, TeamId, Device) {
    let account = new_account();
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);
    let mac = Device::new(server, account, "dev_mac").await;
    mac.genesis().await;
    mac.pass().await;
    mac.keys.create_team_keys(team).await.unwrap();
    mac.pass().await;
    (account, team, mac)
}

#[tokio::test]
async fn an_object_of_each_kind_waits_after_the_cursor_passed_it_and_the_app_restarted() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let objects = one_of_each(account, team);
    for (scope, kind, id) in &objects {
        server.plant(owner_of(*scope, account), kind_of(kind), id, newer_body(id));
    }

    mac.pass().await;
    let mac = mac.restarted().await;
    mac.pass().await;

    assert_eq!(lost(&mac, &objects).await, Vec::<String>::new());
}

// The server can make such a version up, so live editing waits for it and never takes a batch under it for empty (0164).
#[tokio::test]
async fn a_live_batch_under_a_version_past_this_suite_waits_for_an_update() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let id = format!("{}/team/2", uuid_to_wire(team.0));
    server.plant(
        owner_of(ScopeName::Team(team), account),
        kind_of("key.version"),
        &id,
        newer_body(&id),
    );
    mac.pass().await;

    let at = |version: u32| mac.keys.vault_key_at(team, Version::new(version).unwrap());
    assert!(matches!(at(2).await.unwrap(), VaultKeyAt::NeedsUpdate));
    assert!(matches!(at(1).await.unwrap(), VaultKeyAt::Held(_)));
    let sealing = mac.keys.vault_sealing_key(team).await.unwrap_err();
    assert_eq!(sealing.code(), "sync.not_allowed");
}

#[tokio::test]
async fn an_object_of_each_kind_waits_when_a_snapshot_brings_it() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let objects = one_of_each(account, team);
    for (scope, kind, id) in &objects {
        server.plant(owner_of(*scope, account), kind_of(kind), id, newer_body(id));
    }
    server.expire_cursors();

    let _ = mac.try_pass().await;
    mac.pass().await;

    assert_eq!(lost(&mac, &objects).await, Vec::<String>::new());
}

struct RotatedTeam {
    server: std::sync::Arc<FakeServer>,
    team: TeamId,
    member: Device,
    // Each object of the rotation as the owner signed it.
    signed: Vec<(String, String, Value)>,
}

// The owner's rotation reaches the member in a suite its build does not know: the objects are the owner's own, relabelled
// on the server, so a build that reads them is this one once `as_signed` puts the label back.
async fn rotated_in_a_newer_suite() -> RotatedTeam {
    let server = FakeServer::new();
    let (owner_id, member_id) = (new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner_id, Role::Owner), (member_id, Role::Member)]);
    let owner = Device::new(&server, owner_id, "dev_owner").await;
    owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let member = Device::new(&server, member_id, "dev_member").await;
    member.genesis().await;
    member.pass().await;
    owner.pass().await;
    owner
        .keys
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    member.pass().await;
    let scope = ScopeOwner::Team(team);
    let before = server.horizon(scope);
    owner.keys.rotate_team(team, Vec::new()).await.unwrap();
    let mut signed = Vec::new();
    for record in server
        .records(scope)
        .into_iter()
        .filter(|record| record.revision > before)
    {
        let fields = record.fields.unwrap();
        let mut newer = fields.clone();
        newer["suite"] = json!(NEWER);
        server.rewrite(scope, record.kind.as_str(), &record.record_id, newer);
        signed.push((record.kind.as_str().to_owned(), record.record_id, fields));
    }
    assert!(signed.len() > 2, "{signed:?}");
    RotatedTeam {
        server,
        team,
        member,
        signed,
    }
}

impl RotatedTeam {
    fn as_signed(&self) {
        for (kind, id, fields) in &self.signed {
            self.server
                .rewrite(ScopeOwner::Team(self.team), kind, id, fields.clone());
        }
    }

    // What an update changes for the rows the member holds: their suite is one it reads.
    async fn held_as_signed(&self) {
        let rows = held(&self.member, ScopeName::Team(self.team)).await;
        let mut txn = self.member.state.begin().await.unwrap();
        for mut row in rows {
            let (_, _, fields) = self
                .signed
                .iter()
                .find(|(kind, id, _)| *kind == row.key.kind.as_str() && *id == row.key.record_id)
                .unwrap();
            row.record.fields_json = Some(fields.to_string());
            row.record.fields = Some(fields.clone());
            txn.put(Row::Held(row)).await.unwrap();
        }
        txn.commit().await.unwrap();
    }
}

#[tokio::test]
async fn a_team_rotation_is_read_again_by_a_build_that_knows_its_suite() {
    let rotated = rotated_in_a_newer_suite().await;
    let scope = ScopeName::Team(rotated.team);
    rotated.member.pass().await;
    let before = rotated.member.scope(scope).await.key_version;

    rotated.as_signed();
    rotated.held_as_signed().await;
    let member = rotated.member.restarted().await;
    member.pass().await;

    let keys = member.keys.team_keys(rotated.team).await.unwrap();
    assert_eq!(before, Some(Version::FIRST));
    assert_eq!((keys.version, keys.holder), (Version::new(2).ok(), true), "{keys:?}");
    assert_eq!(member.scope(scope).await.key_version, Version::new(2).ok());
}

#[tokio::test]
async fn an_update_reads_a_held_rotation_that_the_server_no_longer_serves() {
    let rotated = rotated_in_a_newer_suite().await;
    let scope = ScopeName::Team(rotated.team);
    rotated.member.pass().await;
    for (kind, id, _) in &rotated.signed {
        rotated.server.lose(ScopeOwner::Team(rotated.team), kind, id);
    }

    rotated.held_as_signed().await;
    let member = rotated.member.restarted().await;
    member.pass().await;

    let keys = member.keys.team_keys(rotated.team).await.unwrap();
    assert_eq!((keys.version, keys.holder), (Version::new(2).ok(), true), "{keys:?}");
    assert_eq!(held(&member, scope).await, Vec::new());
}

// The epoch moved on because the server went back to a backup, and a locked account's refill stays open until it opens.
#[tokio::test]
async fn a_restore_from_before_a_held_key_ends_no_hold_until_a_later_look() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let in_team = ScopeName::Team(team);
    let backup = server.backup();
    let certificate = format!("{}/2", account.to_wire());
    let version = format!("{}/team/2", uuid_to_wire(team.0));
    plant(&server, account, ScopeName::Personal, "key.account", &certificate);
    plant(&server, account, in_team, "key.version", &version);
    mac.pass().await;

    server.restore(&backup);
    let _ = mac.try_pass().await;
    mac.pass().await;
    mac.pass().await;

    assert_eq!(held(&mac, ScopeName::Personal).await.len(), 1);
    assert_eq!(held(&mac, in_team).await.len(), 1);
    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
    assert!(needs_update(mac.keys.rotate_team(team, Vec::new()).await));

    let mac = mac.restarted().await;
    mac.pass().await;
    assert_eq!(held(&mac, in_team).await, Vec::new());
}

const UPDATE_NEEDED: KeyState = KeyState::Locked {
    cause: LockCause::UpdateNeeded,
};

// Its id, of a version of the team's key in a suite this build does not know.
pub(super) fn newer_version(
    server: &FakeServer,
    account: AccountId,
    team: TeamId,
    version: u32,
    suite: &str,
) -> String {
    let id = format!("{}/team/{version}", uuid_to_wire(team.0));
    let scope = ScopeName::Team(team);
    server.plant(
        owner_of(scope, account),
        kind_of("key.version"),
        &id,
        json!({"suite": suite}),
    );
    id
}

pub(super) fn relabel_newer(server: &FakeServer, scope: ScopeOwner, moved: impl Fn(&StoredRecord) -> bool) {
    for record in server.records(scope).into_iter().filter(|record| moved(record)) {
        if let Some(mut fields) = record.fields.filter(|_| record.kind.is_key()) {
            fields["suite"] = json!(NEWER);
            server.rewrite(scope, record.kind.as_str(), &record.record_id, fields);
        }
    }
}

fn needs_update<T: std::fmt::Debug>(outcome: Result<T, SyncError>) -> bool {
    matches!(
        outcome,
        Err(SyncError::Keys(KeysError::Suite { .. })
            | SyncError::Locked {
                cause: LockCause::UpdateNeeded
            })
    )
}

pub(super) fn plant(server: &FakeServer, account: AccountId, scope: ScopeName, kind: &str, id: &str) {
    server.plant(owner_of(scope, account), kind_of(kind), id, newer_body(id));
}

#[tokio::test]
async fn a_malformed_object_is_refused_and_changes_nothing() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let me = account.to_wire();
    let other = AccountId(random_uuid().unwrap()).to_wire();
    let (personal, in_team) = (ScopeName::Personal, ScopeName::Team(team));
    let odd = ["", "tp", "tp0", "tp02", "tp1", "TP2", "tp2 ", "bogus"];
    for (n, suite) in (2_u32..).zip(odd) {
        for (scope, kind, id) in [
            (personal, "key.account", format!("{me}/{n}")),
            (in_team, "key.version", format!("{}/team/{n}", uuid_to_wire(team.0))),
        ] {
            server.plant(owner_of(scope, account), kind_of(kind), &id, json!({"suite": suite}));
        }
    }
    // Another account's certificate in this one's scope, and another team's version in this team's.
    plant(&server, account, personal, "key.account", &format!("{other}/2"));
    plant(&server, account, in_team, "key.version", &format!("{other}/team/2"));

    mac.pass().await;

    assert_eq!(held(&mac, personal).await, Vec::new());
    assert_eq!(held(&mac, in_team).await, Vec::new());
    assert!(matches!(mac.key_state().await, KeyState::Approved { .. }));
    assert!(!mac.keys.team_keys(team).await.unwrap().needs_update);
    assert_eq!(mac.sync.status().unsynced.unreadable, 0);
}

#[tokio::test]
async fn an_account_past_this_suite_locks_a_new_device_and_offers_it_no_genesis_reset_or_approval() {
    let server = FakeServer::new();
    let account = new_account();
    let me = account.to_wire();
    for (kind, id) in [
        ("key.account", format!("{me}/1")),
        ("key.recovery", format!("{me}/1")),
        ("key.version", format!("{me}/personal/1")),
        ("key.version", format!("{me}/history/1")),
    ] {
        plant(&server, account, ScopeName::Personal, kind, &id);
    }
    let mac = Device::new(&server, account, "dev_new").await;

    mac.pass().await;
    let before = server.horizon(ScopeOwner::Personal(account));

    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
    assert!(mac.keys.begin_genesis().await.is_err());
    assert!(mac.keys.begin_reset(ResetKind::StartEmpty).await.is_err());
    assert!(mac.keys.request_approval().await.is_err());
    assert_eq!(server.horizon(ScopeOwner::Personal(account)), before);
    assert_eq!(mac.sync.status().unsynced.unreadable, 1);
}

#[tokio::test]
async fn an_account_that_moves_past_this_suite_locks_an_approved_device_until_an_update() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let me = account.to_wire();
    plant(&server, account, ScopeName::Personal, "key.account", &format!("{me}/2"));

    mac.pass().await;
    let mac = mac.restarted().await;
    mac.pass().await;

    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
    let other = TeamId(random_uuid().unwrap());
    server.add_team(other, &[(account, Role::Owner)]);
    mac.pass().await;
    assert!(needs_update(mac.keys.create_team_keys(other).await));
    assert!(needs_update(mac.keys.rotate_team(team, Vec::new()).await));
    assert!(mac.keys.team_keys(team).await.unwrap().needs_update);

    // The server serves it no longer, so nothing says that the account moved.
    server.lose(ScopeOwner::Personal(account), "key.account", &format!("{me}/2"));
    server.expire_cursors();
    let _ = mac.try_pass().await;
    mac.pass().await;
    assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
    assert!(matches!(mac.key_state().await, KeyState::Approved { .. }));
    mac.keys.create_team_keys(other).await.unwrap();
}

const MADE_UP: &str = "tp65535";

fn make_up(server: &FakeServer, account: AccountId, scope: ScopeName, kind: &str, id: &str) {
    server.plant(owner_of(scope, account), kind_of(kind), id, json!({"suite": MADE_UP}));
}

#[tokio::test]
async fn a_made_up_object_the_server_stops_serving_holds_nothing_back_once_the_app_starts_again() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let in_team = ScopeName::Team(team);
    let certificate = format!("{}/2147483647", account.to_wire());
    let version = format!("{}/team/2147483647", uuid_to_wire(team.0));
    make_up(&server, account, ScopeName::Personal, "key.account", &certificate);
    make_up(&server, account, in_team, "key.version", &version);
    mac.pass().await;
    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
    assert!(mac.keys.team_keys(team).await.unwrap().needs_update);

    server.lose(ScopeOwner::Personal(account), "key.account", &certificate);
    server.lose(ScopeOwner::Team(team), "key.version", &version);
    let mac = mac.restarted().await;
    mac.pass().await;
    mac.pass().await;

    assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
    assert_eq!(held(&mac, in_team).await, Vec::new());
    assert!(matches!(mac.key_state().await, KeyState::Approved { .. }));
    assert!(!mac.keys.team_keys(team).await.unwrap().needs_update);
    mac.keys.rotate_team(team, Vec::new()).await.unwrap();
}

#[tokio::test]
async fn a_held_key_the_server_still_serves_costs_one_snapshot_a_start() {
    let server = FakeServer::new();
    let (account, _, mac) = owner_with_team(&server).await;
    let certificate = format!("{}/2", account.to_wire());
    plant(&server, account, ScopeName::Personal, "key.account", &certificate);
    let mac = mac.restarted().await;
    mac.pass().await;

    // Only a snapshot could show this, as a later record keeps the cursor within what the server holds.
    let later = format!("{}/3", account.to_wire());
    plant(&server, account, ScopeName::Personal, "key.account", &later);
    server.lose(ScopeOwner::Personal(account), "key.account", &certificate);
    mac.sync.run_pass(PassReason::Poll).await.unwrap();

    assert_eq!(held(&mac, ScopeName::Personal).await.len(), 2);
    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
}

#[tokio::test]
async fn signing_out_or_a_replaced_row_drops_every_held_key() {
    for replaced in [false, true] {
        let server = FakeServer::new();
        let (account, team, mac) = owner_with_team(&server).await;
        let in_team = ScopeName::Team(team);
        let certificate = format!("{}/2", account.to_wire());
        let version = format!("{}/team/2", uuid_to_wire(team.0));
        make_up(&server, account, ScopeName::Personal, "key.account", &certificate);
        make_up(&server, account, in_team, "key.version", &version);
        mac.pass().await;
        assert_eq!(held(&mac, ScopeName::Personal).await.len(), 1);
        assert_eq!(held(&mac, in_team).await.len(), 1);

        if replaced {
            mac.keys.erase_replaced_row().await.unwrap();
        } else {
            mac.keys.sign_out().await.unwrap();
        }

        assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
        assert_eq!(held(&mac, in_team).await, Vec::new());
        server.lose(ScopeOwner::Personal(account), "key.account", &certificate);
        server.lose(ScopeOwner::Team(team), "key.version", &version);
        mac.pass().await;
        assert!(
            matches!(mac.key_state().await, KeyState::NeedsApproval { .. }),
            "{:?}",
            mac.key_state().await
        );
    }
}

#[tokio::test]
async fn a_team_that_leaves_drops_its_held_keys_and_reads_them_when_it_is_back() {
    let rotated = rotated_in_a_newer_suite().await;
    let (server, team, member) = (&rotated.server, rotated.team, &rotated.member);
    let scope = ScopeName::Team(team);
    member.pass().await;
    assert!(!held(member, scope).await.is_empty());

    server.set_role(team, member.account, None);
    member.pass().await;
    assert_eq!(held(member, scope).await, Vec::new());

    // Under the revisions the member's cursor had passed.
    rotated.as_signed();
    server.set_role(team, member.account, Some(Role::Member));
    // Their leaving asked for one, which any holder makes.
    server.set_rotation_due(team, false);
    member.pass().await;
    let keys = member.keys.team_keys(team).await.unwrap();
    assert_eq!((keys.version, keys.holder), (Version::new(2).ok(), true), "{keys:?}");
}

async fn change_row(device: &Device, key: RowKey, change: impl Fn(&mut Row)) {
    let mut txn = device.state.begin().await.unwrap();
    let mut row = txn.get(&key).await.unwrap().unwrap();
    change(&mut row);
    txn.put(row).await.unwrap();
    txn.commit().await.unwrap();
}

#[tokio::test]
async fn an_alarm_stays_on_show_beside_a_held_key_which_still_ends() {
    for cause in [LockCause::OwnAccountReset, LockCause::PersonalStopped] {
        let server = FakeServer::new();
        let (account, _, mac) = owner_with_team(&server).await;
        let certificate = format!("{}/2", account.to_wire());
        make_up(&server, account, ScopeName::Personal, "key.account", &certificate);
        mac.pass().await;
        assert_eq!(mac.key_state().await, UPDATE_NEEDED);
        if cause == LockCause::OwnAccountReset {
            change_row(&mac, RowKey::KeyPin(account), |row| match row {
                Row::KeyPin(pin) => pin.alert = true,
                other => panic!("{other:?}"),
            })
            .await;
        } else {
            change_row(
                &mac,
                RowKey::KeyVersion(ScopeName::Personal, KeyPurpose::Personal),
                |row| match row {
                    Row::KeyVersion(row) => row.stop(StoppedCause::CatchUp),
                    other => panic!("{other:?}"),
                },
            )
            .await;
        }

        assert_eq!(mac.key_state().await, KeyState::Locked { cause });
        assert!(needs_update(mac.keys.request_approval().await));

        server.lose(ScopeOwner::Personal(account), "key.account", &certificate);
        let mac = mac.restarted().await;
        mac.pass().await;
        assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
        assert_eq!(mac.key_state().await, KeyState::Locked { cause });
    }
}

#[tokio::test]
async fn a_pending_reset_stays_on_show_and_can_be_stopped_while_an_update_is_needed() {
    let server = FakeServer::new();
    let (account, _, mac) = owner_with_team(&server).await;
    let other = Device::new(&server, account, "dev_other").await;
    other.pass().await;
    let draft = other.keys.begin_reset(ResetKind::StartEmpty).await.unwrap();
    let proposed = other
        .keys
        .finish_reset_proposal(draft.draft, typed_back(&draft))
        .await
        .unwrap();
    make_up(
        &server,
        account,
        ScopeName::Personal,
        "key.account",
        &format!("{}/2", account.to_wire()),
    );
    mac.pass().await;
    assert_eq!(mac.key_state().await, UPDATE_NEEDED);

    let pending = mac.keys.pending_reset().await.unwrap().unwrap();
    assert_eq!((pending.reset, pending.state), (proposed.reset, ResetState::Pending));

    mac.keys
        .cancel_reset(proposed.reset, CancelWith::ThisDevice)
        .await
        .unwrap();
    let cancel = format!("{}/{}", account.to_wire(), uuid_to_wire(proposed.reset.0));
    assert!(
        server
            .stored(ScopeOwner::Personal(account), "key.cancel", &cancel)
            .is_some()
    );
}

#[tokio::test]
async fn an_account_past_this_suite_offers_no_reset_or_approval_that_it_would_offer_without() {
    let server = FakeServer::new();
    let (account, _, mac) = owner_with_team(&server).await;
    let before = Device::new(&server, account, "dev_before").await;
    before.pass().await;
    assert!(before.keys.begin_reset(ResetKind::StartEmpty).await.is_ok());
    assert!(before.keys.request_approval().await.is_ok());

    plant(
        &server,
        account,
        ScopeName::Personal,
        "key.account",
        &format!("{}/2", account.to_wire()),
    );
    let after = Device::new(&server, account, "dev_after").await;
    after.pass().await;
    mac.pass().await;
    let horizon = server.horizon(ScopeOwner::Personal(account));

    assert_eq!(after.key_state().await, UPDATE_NEEDED);
    assert!(needs_update(after.keys.begin_reset(ResetKind::StartEmpty).await));
    assert!(needs_update(after.keys.request_approval().await));
    assert!(needs_update(mac.keys.begin_reset(ResetKind::KeepScopeKeys).await));
    assert_eq!(server.horizon(ScopeOwner::Personal(account)), horizon);
}

#[tokio::test]
async fn a_removal_lists_a_device_past_this_suite_as_one_it_cannot_keep() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    let recovery_key = mac.genesis().await;
    let phone = Device::new(&server, account, "dev_phone").await;
    server.approve(&phone.row, [7; 32]);
    let key_device = KeyDeviceId(random_uuid().unwrap());
    server.plant(
        ScopeOwner::Personal(account),
        kind_of("key.device"),
        &format!("{}/{}/1", account.to_wire(), key_device.to_wire()),
        json!({"suite": NEWER, "dsk": "BwcH".repeat(10) + "Bwc"}),
    );
    mac.pass().await;

    let review = mac.keys.begin_removal(recovery_key, Vec::new()).await.unwrap();

    let listed = review
        .devices
        .iter()
        .find(|reviewed| reviewed.device.key_device == key_device)
        .unwrap();
    assert_eq!(listed.device.device.as_ref(), Some(&phone.row));
    assert!(!listed.can_keep && !listed.keep_by_default);
    let refused = mac
        .keys
        .finish_removal(review.review, vec![key_device], Vec::new())
        .await;
    assert!(refused.is_err());
}

#[tokio::test]
async fn a_replace_waits_while_another_device_s_certificate_is_past_this_suite() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    let recovery_key = mac.genesis().await;
    mac.pass().await;
    let device = KeyDeviceId(random_uuid().unwrap()).to_wire();
    let certificate = format!("{}/{device}/1", account.to_wire());
    plant(&server, account, ScopeName::Personal, "key.device", &certificate);
    mac.pass().await;

    assert!(matches!(mac.key_state().await, KeyState::Approved { .. }));
    assert!(needs_update(mac.keys.begin_replace(recovery_key.clone()).await));

    // The other device signed out.
    server.delete_as_user(ScopeOwner::Personal(account), "key.device", &certificate);
    mac.pass().await;
    assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
    assert!(mac.keys.begin_replace(recovery_key).await.is_ok());
}

#[tokio::test]
async fn a_member_past_this_suite_is_not_one_with_no_keys_and_no_rotation_leaves_them_out() {
    let server = FakeServer::new();
    let (owner_id, member_id, newer_id) = (new_account(), new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(
        team,
        &[
            (owner_id, Role::Owner),
            (member_id, Role::Member),
            (newer_id, Role::Member),
        ],
    );
    let owner = Device::new(&server, owner_id, "dev_owner").await;
    owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let member = Device::new(&server, member_id, "dev_member").await;
    member.genesis().await;
    member.pass().await;
    owner.pass().await;
    owner
        .keys
        .confirm_member(team, member_id, ShownAs::default())
        .await
        .unwrap();
    let scope = ScopeName::Team(team);
    plant(
        &server,
        owner_id,
        scope,
        "key.member",
        &format!("{}/1", newer_id.to_wire()),
    );
    owner.pass().await;

    let keys = owner.keys.team_keys(team).await.unwrap();
    assert_eq!(standing(&keys, newer_id), (MemberKeyStatus::UpdateNeeded, false));
    assert_eq!(standing(&keys, member_id), (MemberKeyStatus::Holder, true));
    assert!(!keys.needs_update);
    assert!(needs_update(
        owner.keys.confirm_member(team, newer_id, ShownAs::default()).await
    ));
    // They hold no key yet, so a rotation takes none from them.
    owner.keys.rotate_team(team, Vec::new()).await.unwrap();

    plant(
        &server,
        owner_id,
        scope,
        "key.member",
        &format!("{}/2", member_id.to_wire()),
    );
    owner.pass().await;
    assert!(needs_update(owner.keys.rotate_team(team, Vec::new()).await));
    let keys = owner.keys.team_keys(team).await.unwrap();
    assert_eq!(standing(&keys, member_id), (MemberKeyStatus::UpdateNeeded, true));
    owner.keys.rotate_team(team, vec![member_id]).await.unwrap();
}

fn standing(keys: &TeamKeys, account: AccountId) -> (MemberKeyStatus, bool) {
    let member = keys.members.iter().find(|member| member.account == account).unwrap();
    (member.status, member.holder)
}

// A made-up certificate of a holder, while the team is due a rotation.
async fn due_and_blocked() -> (World, String) {
    let world = shared_world().await;
    let editor = world.editor.account;
    let certificate = format!("{}/2147483647", editor.to_wire());
    make_up(
        &world.server,
        editor,
        ScopeName::Team(world.team),
        "key.member",
        &certificate,
    );
    world.server.set_rotation_due(world.team, true);
    world.owner.pass().await;
    (world, certificate)
}

#[tokio::test]
async fn a_due_rotation_a_member_past_this_suite_blocks_says_so_and_names_them() {
    let (world, _) = due_and_blocked().await;
    let (owner, team) = (&world.owner, world.team);

    let keys = owner.keys.team_keys(team).await.unwrap();
    assert!(keys.rotation_due && !keys.needs_update, "{keys:?}");
    assert_eq!(
        standing(&keys, world.editor.account),
        (MemberKeyStatus::UpdateNeeded, true)
    );
    assert_eq!(standing(&keys, world.viewer.account), (MemberKeyStatus::Holder, true));
    assert!(!owner.keys.team_needs_update(team).await.unwrap());
    assert_eq!(access(owner).await, Some(TeamAccess::RotationBlocked));
    assert!(needs_update(owner.keys.rotate_team(team, Vec::new()).await));

    owner.keys.rotate_team(team, vec![world.editor.account]).await.unwrap();
    owner.pass().await;
    let keys = owner.keys.team_keys(team).await.unwrap();
    assert_eq!((keys.version, keys.rotation_due), (Version::new(2).ok(), false));
    assert!(standing(&keys, world.viewer.account).1);
    assert!(!standing(&keys, world.editor.account).1);
    assert_eq!(access(owner).await, Some(TeamAccess::Ready));
}

#[tokio::test]
async fn a_blocked_rotation_never_covers_that_a_member_waits_for_confirmation() {
    let world = shared_world().await;
    let (owner, team) = (&world.owner, world.team);
    owner.keys.rotate_team(team, vec![world.editor.account]).await.unwrap();
    owner.pass().await;
    let viewer = world.viewer.account;
    make_up(
        &world.server,
        viewer,
        ScopeName::Team(team),
        "key.member",
        &format!("{}/2147483647", viewer.to_wire()),
    );
    world.server.set_rotation_due(team, true);
    owner.pass().await;
    world.editor.pass().await;

    assert_eq!(access(owner).await, Some(TeamAccess::RotationBlocked));
    assert_eq!(access(&world.editor).await, Some(TeamAccess::WaitingForConfirmation));
}

#[tokio::test]
async fn a_stopped_held_or_ended_team_key_shows_before_the_update_it_also_waits_for() {
    for (state, cause, shown, code) in [
        (
            KeyVersionState::Ended,
            None,
            TeamAccess::KeyEnded,
            TeamLibraryError::KeyEnded,
        ),
        (
            KeyVersionState::Stopped,
            Some(StoppedCause::CatchUp),
            TeamAccess::KeyStopped,
            TeamLibraryError::KeyStopped,
        ),
        (
            KeyVersionState::Stopped,
            Some(StoppedCause::RestartHeld),
            TeamAccess::RestartHeld,
            TeamLibraryError::NotConfirmed,
        ),
    ] {
        let world = past_this_suite().await;
        assert_eq!(access(&world.editor).await, Some(TeamAccess::UpdateNeeded));

        key_is(&world.editor, &world, state, cause).await;

        assert!(world.editor.keys.team_needs_update(world.team).await.unwrap());
        assert_eq!(access(&world.editor).await, Some(shown));
        let published = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
        assert_eq!(published.problem.as_deref(), Some(code.code()));
    }
}

#[tokio::test]
async fn a_due_rotation_goes_through_once_the_made_up_certificate_is_gone() {
    let (world, certificate) = due_and_blocked().await;
    world.server.lose(world.scope(), "key.member", &certificate);
    world.server.expire_cursors();
    let _ = world.owner.try_pass().await;
    world.owner.pass().await;

    let keys = world.owner.keys.team_keys(world.team).await.unwrap();
    assert_eq!((keys.version, keys.rotation_due), (Version::new(2).ok(), false));
    assert_eq!(standing(&keys, world.editor.account), (MemberKeyStatus::Holder, true));
}

async fn access(device: &Device) -> Option<TeamAccess> {
    device.sync.team_library().await.unwrap().remove(0).access
}

async fn past_this_suite() -> World {
    let world = shared_world().await;
    let team_id = uuid_to_wire(world.team.0);
    let scope = ScopeName::Team(world.team);
    let editor = world.editor.account;
    for (kind, id) in [
        ("key.version", format!("{team_id}/team/2")),
        ("key.wrap", format!("{team_id}/team/2/account/{}/1", editor.to_wire())),
    ] {
        plant(&world.server, editor, scope, kind, &id);
    }
    world.editor.pass().await;
    world
}

#[tokio::test]
async fn an_encrypted_team_past_this_suite_still_shows_and_sends_nothing() {
    let world = past_this_suite().await;
    let team = world.team;
    let before = world.server.horizon(world.scope());

    let published = publish(&world.editor, team, vec![query(FIRST, "Users", "select 2")]).await;
    world.editor.pass().await;

    let code = TeamLibraryError::UpdateNeeded.code();
    assert_eq!(published.unsent, 1);
    assert_eq!(published.problem.as_deref(), Some(code));
    assert_eq!(world.server.horizon(world.scope()), before, "nothing went up");
    world.assert_sealed();
    assert_eq!(sql(&world.editor, team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(world.editor.keys.team_writing_version(team).await.ok(), None);
    let library = world.editor.sync.team_library().await.unwrap().remove(0);
    assert_eq!(library.access, Some(TeamAccess::UpdateNeeded));
    assert!(world.editor.keys.team_keys(team).await.unwrap().needs_update);
}

#[tokio::test]
async fn a_move_from_a_team_this_account_opens_nothing_of_says_to_update() {
    let world = shared_world().await;
    let (editor, team) = (&world.editor, world.team);
    world.owner.keys.rotate_team(team, vec![editor.account]).await.unwrap();
    editor.pass().await;
    assert_eq!(access(editor).await, Some(TeamAccess::WaitingForConfirmation));
    let version = format!("{}/team/3", uuid_to_wire(team.0));
    plant(
        &world.server,
        editor.account,
        ScopeName::Team(team),
        "key.version",
        &version,
    );
    editor.pass().await;

    let out = |query| moving(LibraryPlace::Team(team), LibraryPlace::Personal, query);
    let opened_before = editor.sync.move_queries(out(FIRST)).await;
    let never_opened = editor.sync.move_queries(out(SECOND)).await;

    assert_eq!(access(editor).await, Some(TeamAccess::UpdateNeeded));
    let code = TeamLibraryError::UpdateNeeded.code();
    assert_eq!(opened_before.unwrap_err().code(), code);
    assert_eq!(never_opened.unwrap().refused[0].1, code);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waits {
    Team,
    Rotation,
    Account,
}

async fn wait_for_an_update(world: &World, device: &Device, waits: Waits) {
    let me = device.account;
    let team_id = uuid_to_wire(world.team.0);
    let in_team = ScopeName::Team(world.team);
    match waits {
        Waits::Team => {
            plant(&world.server, me, in_team, "key.version", &format!("{team_id}/team/2"));
            let wrap = format!("{team_id}/team/2/account/{}/1", me.to_wire());
            plant(&world.server, me, in_team, "key.wrap", &wrap);
        }
        Waits::Rotation => {
            let certificate = format!("{}/2147483647", world.viewer.account.to_wire());
            make_up(&world.server, world.viewer.account, in_team, "key.member", &certificate);
            world.server.set_rotation_due(world.team, true);
        }
        Waits::Account => {
            let certificate = format!("{}/2", me.to_wire());
            plant(&world.server, me, ScopeName::Personal, "key.account", &certificate);
        }
    }
    let _ = device.try_pass().await;
}

// Only an update ends each wait, so the move names it, and both places keep their copy (0157).
#[tokio::test]
async fn a_move_that_waits_for_an_update_says_so_and_deletes_nothing() {
    let team_code = TeamLibraryError::UpdateNeeded.code();
    for (waits, into_team, code) in [
        (Waits::Team, true, team_code),
        (Waits::Rotation, true, TeamLibraryError::RotationBlocked.code()),
        (Waits::Account, true, team_code),
        (Waits::Account, false, "sync.update_needed"),
    ] {
        let world = shared_world().await;
        let (editor, queries) = mover(&world).await;
        wait_for_an_update(&world, &editor, waits).await;
        let (mine, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));
        let (record, request) = if into_team {
            (SECOND, moving(mine, team, SECOND))
        } else {
            (FIRST, moving(team, mine, FIRST))
        };

        let done = editor.sync.move_queries(request).await.unwrap();
        let _ = editor.try_pass().await;
        let shown = editor.sync.query_moves().await.unwrap();

        let case = format!("{waits:?}, into the team: {into_team}");
        assert_eq!((done.waiting, done.problem.as_deref()), (1, Some(code)), "{case}");
        assert_eq!(
            shown[0].state,
            QueryMoveState::Blocked { code: code.to_owned() },
            "{case}"
        );
        assert!(queries.get(&id(record).to_uppercase()).is_some(), "{case}");
        assert!(sql(&editor, world.team, record).is_some(), "{case}");
        let sent = world.server.stored(world.scope(), QUERY, &id(record));
        assert_eq!(sent.is_some_and(|row| row.deleted.is_none()), !into_team, "{case}");

        // The server's word that the key has to change isn't kept over a restart.
        if waits != Waits::Rotation {
            let editor = editor.restarted().await;
            let shown = editor.sync.query_moves().await.unwrap();
            assert_eq!(
                shown[0].state,
                QueryMoveState::Blocked { code: code.to_owned() },
                "{case}"
            );
        }
    }
}

// My Queries does not wait for the team, and the deletion of the team's copy goes up after the update.
#[tokio::test]
async fn a_move_out_of_a_team_that_waits_for_an_update_ends_with_the_query_in_my_queries() {
    for waits in [Waits::Team, Waits::Rotation] {
        let world = shared_world().await;
        let (editor, queries) = mover(&world).await;
        wait_for_an_update(&world, &editor, waits).await;
        let out = moving(LibraryPlace::Team(world.team), LibraryPlace::Personal, FIRST);

        let done = editor.sync.move_queries(out).await.unwrap();
        let _ = editor.try_pass().await;

        assert_eq!((done.moved, done.problem), (1, None), "{waits:?}");
        assert_eq!(
            queries.get(&id(FIRST).to_uppercase()).unwrap()["query"],
            json!("select 1")
        );
        let mine = world.server.records(ScopeOwner::Personal(editor.account));
        let up = mine
            .iter()
            .filter(|row| row.kind.as_str() == "saved_query" && row.deleted.is_none());
        assert_eq!(up.count(), 2, "{waits:?}: the query and the one the device had");
        assert!(world.row(QUERY, &id(FIRST)).deleted.is_none(), "{waits:?}");
    }
}

#[tokio::test]
async fn an_edit_that_waited_for_the_update_goes_up_sealed_once_the_key_is_read() {
    let world = past_this_suite().await;
    let team = world.team;
    publish(&world.editor, team, vec![query(FIRST, "Users", "select 2")]).await;
    let team_id = uuid_to_wire(team.0);
    for (kind, id) in [
        ("key.version", format!("{team_id}/team/2")),
        (
            "key.wrap",
            format!("{team_id}/team/2/account/{}/1", world.editor.account.to_wire()),
        ),
    ] {
        world.server.lose(world.scope(), kind, &id);
    }
    world.owner.keys.rotate_team(team, Vec::new()).await.unwrap();
    let rows = held(&world.editor, ScopeName::Team(team)).await;
    let mut txn = world.editor.state.begin().await.unwrap();
    for mut row in rows {
        let signed = world.row(row.key.kind.as_str(), &row.key.record_id).fields.unwrap();
        row.record.fields_json = Some(signed.to_string());
        row.record.fields = Some(signed);
        txn.put(Row::Held(row)).await.unwrap();
    }
    txn.commit().await.unwrap();

    world.editor.pass().await;
    world.editor.pass().await;

    assert_eq!(held(&world.editor, ScopeName::Team(team)).await, Vec::new());
    world.assert_sealed();
    assert_eq!(
        world.open(FIRST).await.2,
        tablepro_sync::api::key_flows::RecordBody::Fields(
            json!({"name": "Users", "query": "select 2", "sort_order": 0})
        )
    );
    assert!(world.row(QUERY, &id(FIRST)).fields.is_some());
}

#[tokio::test]
async fn a_request_past_this_suite_is_let_go_once_the_server_drops_it() {
    let server = FakeServer::new();
    // The status reads the device's own clock.
    server.advance_clock(SystemClock.now_us() - server.now_us());
    let (account, _, mac) = owner_with_team(&server).await;
    let session = uuid_to_wire(random_uuid().unwrap());
    let scope = ScopeOwner::Personal(account);
    plant(&server, account, ScopeName::Personal, "key.request", &session);
    mac.pass().await;
    assert_eq!(mac.sync.status().unsynced.unreadable, 1);
    assert!(matches!(mac.key_state().await, KeyState::Approved { .. }));

    server.lose(scope, "key.request", &session);
    server.expire_cursors();
    let _ = mac.try_pass().await;
    mac.pass().await;

    assert_eq!(held(&mac, ScopeName::Personal).await, Vec::new());
    assert_eq!(mac.sync.status().unsynced.unreadable, 0);
}
