// Key objects of a suite this build does not know (0051, Key suites): each waits in the state file, whole, until a build
// that reads it takes it, and nothing is written meanwhile under a key it may have replaced.

use serde_json::{Value, json};
use tablepro_keys::KeysError;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version, random_uuid, uuid_to_wire};
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, KeyState, LockCause, MemberKeyStatus, ResetFlows, ResetKind, TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{HeldRow, Row, RowRange, Table};
use tablepro_sync::api::team_encryption::TeamAccess;
use tablepro_sync::api::team_library::{TeamLibraryControl, TeamLibraryError};
use tablepro_sync::keys::{Clock as _, SystemClock};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::harness::new_account;
use super::team_library_sealed::{FIRST, QUERY, World, id, publish, query, shared_world, sql};

const NEWER: &str = "tp2";

async fn held(device: &Device, scope: ScopeName) -> Vec<HeldRow> {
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
    owner.keys.confirm_member(team, member_id).await.unwrap();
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
}

#[tokio::test]
async fn a_team_rotation_is_read_again_by_a_build_that_knows_its_suite() {
    let rotated = rotated_in_a_newer_suite().await;
    let scope = ScopeName::Team(rotated.team);
    rotated.member.pass().await;
    let before = rotated.member.scope(scope).await.key_version;

    rotated.as_signed();
    let held = held(&rotated.member, scope).await;
    let mut txn = rotated.member.state.begin().await.unwrap();
    for mut row in held {
        let (_, _, fields) = rotated
            .signed
            .iter()
            .find(|(kind, id, _)| *kind == row.key.kind.as_str() && *id == row.key.record_id)
            .unwrap();
        row.record.fields_json = Some(fields.to_string());
        row.record.fields = Some(fields.clone());
        txn.put(Row::Held(row)).await.unwrap();
    }
    txn.commit().await.unwrap();
    let member = rotated.member.restarted().await;
    member.pass().await;

    let keys = member.keys.team_keys(rotated.team).await.unwrap();
    assert_eq!(before, Some(Version::FIRST));
    assert_eq!((keys.version, keys.holder), (Version::new(2).ok(), true), "{keys:?}");
    assert_eq!(member.scope(scope).await.key_version, Version::new(2).ok());
}

const UPDATE_NEEDED: KeyState = KeyState::Locked {
    cause: LockCause::UpdateNeeded,
};

fn needs_update<T: std::fmt::Debug>(outcome: Result<T, SyncError>) -> bool {
    matches!(
        outcome,
        Err(SyncError::Keys(KeysError::Suite { .. })
            | SyncError::Locked {
                cause: LockCause::UpdateNeeded
            })
    )
}

fn plant(server: &FakeServer, account: AccountId, scope: ScopeName, kind: &str, id: &str) {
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

    // The server lost it, as in a restore: this device was still shown it.
    server.lose(ScopeOwner::Personal(account), "key.account", &format!("{me}/2"));
    server.expire_cursors();
    let _ = mac.try_pass().await;
    mac.pass().await;
    assert_eq!(mac.key_state().await, UPDATE_NEEDED);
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
    owner.keys.confirm_member(team, member_id).await.unwrap();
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
    let status = |account| {
        keys.members
            .iter()
            .find(|member| member.account == account)
            .unwrap()
            .status
    };
    assert_eq!(status(newer_id), MemberKeyStatus::UpdateNeeded);
    assert_eq!(status(member_id), MemberKeyStatus::Holder);
    assert!(!keys.needs_update);
    assert!(needs_update(owner.keys.confirm_member(team, newer_id).await));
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
    owner.keys.rotate_team(team, vec![member_id]).await.unwrap();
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
