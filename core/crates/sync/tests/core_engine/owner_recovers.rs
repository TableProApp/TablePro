// The person whose app signed every confirmation of a team starts on a new computer with the recovery key (0108):
// teammates keep reading, and nobody the new computer can't prove a holder is given the next key by it.

use secrecy::SecretString;
use tablepro_keys::body::{KeyBody, KeyObject, VersionBody, WrapBody};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, TeamId, Version, random_uuid, uuid_to_wire};
use tablepro_keys::keys::{AccountKeys, ScopeKey};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use tablepro_keys::wrap::{Wrap, Wrapper, scope_key_target};
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::key_flows::{ApprovalFlows, MemberKeyStatus, SessionPhase, TeamFlows, TeamKeys};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::KeyVersionState;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::harness::{new_account, origin};
use super::team_library_sealed::{World, joined, v};
use super::team_rejoin::{AFTER, BEFORE, password, recovered_on, share};

// An owner's old computer that made the team's key and confirmed an editor and a viewer, and the owner's recovery key.
async fn owned(sealed: bool) -> (World, SecretString) {
    let server = FakeServer::new();
    let (owner_id, editor_id, viewer_id) = (new_account(), new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(
        team,
        &[
            (owner_id, Role::Owner),
            (editor_id, Role::Editor),
            (viewer_id, Role::Member),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let owner = Device::with_team_library(&server, owner_id, "dev_owner", dir.path()).await;
    let key = owner.genesis().await;
    owner.pass().await;
    owner.keys.create_team_keys(team).await.unwrap();
    let editor = joined(&server, editor_id, "dev_editor", dir.path()).await;
    let viewer = joined(&server, viewer_id, "dev_viewer", dir.path()).await;
    owner.pass().await;
    owner.keys.confirm_member(team, editor_id).await.unwrap();
    owner.keys.confirm_member(team, viewer_id).await.unwrap();
    server.set_sealed_library(sealed);
    server.set_library(team, sealed.then_some(LibraryState::Sealed));
    editor.pass().await;
    viewer.pass().await;
    let world = World {
        server,
        team,
        owner,
        editor,
        viewer,
        dir,
    };
    share(&world.owner, &world, BEFORE, "before").await;
    (world, key)
}

async fn keys(device: &Device, world: &World) -> TeamKeys {
    device.keys.team_keys(world.team).await.unwrap()
}

async fn status(device: &Device, world: &World, of: AccountId) -> MemberKeyStatus {
    let keys = keys(device, world).await;
    keys.members.iter().find(|member| member.account == of).unwrap().status
}

async fn settle(devices: &[&Device]) {
    for _ in 0..4 {
        for device in devices {
            device.pass().await;
        }
    }
}

// Every device holds the version in force, no rotation is owed, and each reads what was shared before and after.
async fn all_read(world: &World, devices: &[&Device], case: &str) {
    let version = keys(devices[0], world).await.version;
    for device in devices {
        let keys = keys(device, world).await;
        assert!(keys.holder && !keys.rotation_due, "{case}: {keys:?}");
        assert_eq!((keys.version, keys.state), (version, KeyVersionState::Ok), "{case}");
        for other in devices {
            assert_eq!(
                status(device, world, other.account).await,
                MemberKeyStatus::Holder,
                "{case}"
            );
        }
    }
    share(devices[0], world, AFTER, "after").await;
    for device in devices {
        assert_eq!(
            password(device, world, BEFORE).await.as_deref(),
            Some("before"),
            "{case}"
        );
        assert_eq!(password(device, world, AFTER).await.as_deref(), Some("after"), "{case}");
    }
    assert!(world.server.stop_reports(world.team).is_empty(), "{case}");
}

// The versions of the team's key the server holds a wrap to `account` of, and under which `av` of whom.
fn wraps_to(world: &World, account: AccountId) -> Vec<(u32, AccountId, u32)> {
    let mut wraps: Vec<_> = world
        .server
        .records(ScopeOwner::Team(world.team))
        .into_iter()
        .filter(|record| record.kind.as_str() == "key.wrap")
        .filter_map(|record| {
            let fields = serde_json::to_vec(&record.fields?).unwrap();
            KeyObject::parse("key.wrap", &record.record_id, &fields).unwrap().wrap()
        })
        .filter(|wrap| wrap.target.recipient == tablepro_keys::wrap::Recipient::Account(account))
        .map(|wrap| (wrap.target.version.get(), wrap.wrapper.account, wrap.wrapper.av.get()))
        .collect();
    wraps.sort_unstable();
    wraps
}

fn holds_version(world: &World, version: u32) -> bool {
    let id = format!("{}/team/{version}", uuid_to_wire(world.team.0));
    world
        .server
        .stored(ScopeOwner::Team(world.team), "key.version", &id)
        .is_some()
}

#[tokio::test]
async fn teammates_read_on_after_the_only_owner_recovers() {
    for (sealed, rotated) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("sealed {sealed}, rotated {rotated}");
        let (world, key) = owned(sealed).await;
        if rotated {
            world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
            settle(&[&world.owner, &world.editor, &world.viewer]).await;
        }
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);

        settle(&[&new, &world.editor, &world.viewer]).await;

        let before = v(if rotated { 2 } else { 1 });
        assert!(keys(&new, &world).await.version > Some(before), "{case}");
        all_read(&world, &[&new, &world.editor, &world.viewer], &case).await;
    }
}

// Nobody else has synced since. The owner reads everything at once, no version that drops anyone goes up, and nothing
// is written under the key the lost computer may have.
#[tokio::test]
async fn a_recovered_owner_reads_and_waits_until_one_teammate_syncs() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;

        let waiting = keys(&new, &world).await;
        // The server says nothing is due, which this device knows better.
        world.server.set_rotation_due(world.team, false);
        settle(&[&new]).await;
        let sealing = new.keys.team_writing_version(world.team).await;
        world.server.set_rotation_due(world.team, true);
        assert!(waiting.holder && waiting.rotation_due, "{waiting:?}");
        assert_eq!((waiting.version, waiting.state), (Some(v(1)), KeyVersionState::Ok));
        assert!(sealing.is_err(), "{sealing:?}");
        assert_eq!(password(&new, &world, BEFORE).await.as_deref(), Some("before"));
        assert_eq!(
            status(&new, &world, world.viewer.account).await,
            MemberKeyStatus::AwaitingConfirmation
        );
        assert!(!holds_version(&world, 2));

        settle(&[&new, &world.viewer]).await;
        assert_eq!(keys(&new, &world).await.version, Some(v(2)));

        settle(&[&world.editor]).await;
        all_read(&world, &[&new, &world.editor, &world.viewer], "one synced").await;
    }
}

// Both teammates are away, so the owner says who they are.
#[tokio::test]
async fn one_confirmation_each_ends_the_wait_with_nobody_dropped() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;

        let by_hand = new.keys.rotate_team(world.team, Vec::new()).await;
        new.keys.confirm_member(world.team, world.editor.account).await.unwrap();
        let after_one = keys(&new, &world).await.version;
        new.keys.confirm_member(world.team, world.viewer.account).await.unwrap();
        let after_both = keys(&new, &world).await;
        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(by_hand.map_err(|error| error.code()), Err("sync.not_allowed"));
        assert_eq!(after_one, Some(v(1)));
        assert_eq!((after_both.version, after_both.rotation_due), (Some(v(2)), false));
        all_read(&world, &[&new, &world.editor, &world.viewer], "confirmed").await;
    }
}

// What an app from before this rule wrote: version 2 to the owner alone. Leaving both out by name writes the same.
#[tokio::test]
async fn one_confirmation_each_brings_back_teammates_an_earlier_app_dropped() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        new.pass().await;
        let others = vec![world.editor.account, world.viewer.account];
        new.keys.rotate_team(world.team, others).await.unwrap();
        settle(&[&world.editor, &world.viewer, &new]).await;
        let dropped = keys(&world.editor, &world).await;

        for member in [&world.editor, &world.viewer] {
            new.keys.confirm_member(world.team, member.account).await.unwrap();
        }
        settle(&[&world.editor, &world.viewer, &new]).await;

        assert_eq!((dropped.version, dropped.holder), (Some(v(2)), false), "{dropped:?}");
        assert_eq!(keys(&new, &world).await.version, Some(v(2)));
        all_read(&world, &[&new, &world.editor, &world.viewer], "brought back").await;
    }
}

async fn approved_by(world: &World, approver: &Device, row: &str) -> Device {
    let device = Device::with_team_library(&world.server, approver.account, row, world.dir.path()).await;
    device.pass().await;
    let request = device.keys.request_approval().await.unwrap();
    approver.pass().await;
    approver.keys.choose_request(request).await.unwrap();
    device.pass().await;
    device.keys.approval_session(request).await.unwrap();
    approver.pass().await;
    approver.keys.approval_session(request).await.unwrap();
    approver.keys.confirm_session(request).await.unwrap();
    device.keys.confirm_session(request).await.unwrap();
    approver.pass().await;
    device.pass().await;
    let phase = device.keys.approval_session(request).await.map(|session| session.phase);
    assert!(!matches!(phase, Ok(SessionPhase::Compare { .. })), "{phase:?}");
    device
}

// The second computer is approved while the first still waits for a teammate. It drops nobody either, and takes the
// version the teammate writes.
#[tokio::test]
async fn a_second_computer_approved_meanwhile_drops_nobody_and_follows_the_teammate() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        let second = approved_by(&world, &new, "dev_second").await;
        settle(&[&second, &new]).await;
        let waiting = keys(&second, &world).await;
        let early = holds_version(&world, 2);

        settle(&[&second, &world.editor, &new, &world.viewer]).await;

        assert_eq!((waiting.version, waiting.state), (Some(v(1)), KeyVersionState::Ok));
        assert!(!early);
        all_read(&world, &[&second, &new, &world.editor, &world.viewer], "second").await;
    }
}

// The admin's own confirmations are what their new computer can't prove; the owner made the key and never moved.
#[tokio::test]
async fn an_admin_who_recovers_drops_nobody_they_confirmed() {
    let (world, _) = owned(false).await;
    let admin_id = new_account();
    world.server.set_role(world.team, admin_id, Some(Role::Admin));
    let old = Device::with_team_library(&world.server, admin_id, "dev_old", world.dir.path()).await;
    let key = old.genesis().await;
    old.pass().await;
    world.owner.pass().await;
    world.owner.keys.confirm_member(world.team, admin_id).await.unwrap();
    old.pass().await;
    let guest_id = new_account();
    world.server.set_role(world.team, guest_id, Some(Role::Editor));
    let guest = joined(&world.server, guest_id, "dev_guest", world.dir.path()).await;
    old.pass().await;
    old.keys.confirm_member(world.team, guest_id).await.unwrap();
    settle(&[&guest, &world.owner]).await;

    let new = recovered_on(&world, admin_id, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    let early = holds_version(&world, 2);
    settle(&[&new, &guest, &world.owner, &world.editor, &world.viewer]).await;

    assert!(!early);
    all_read(
        &world,
        &[&new, &guest, &world.owner, &world.editor, &world.viewer],
        "admin",
    )
    .await;
}

// The creator is an editor by the time they recover, so they may not write the wrap that hands the rotation over. Their
// device asks the new owner instead, and takes the question back.
#[tokio::test]
async fn a_creator_who_recovers_after_giving_the_team_away_asks_the_new_owner() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        world
            .server
            .set_role(world.team, world.owner.account, Some(Role::Editor));
        world
            .server
            .set_role(world.team, world.editor.account, Some(Role::Owner));
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.viewer]).await;
        let asked: Vec<_> = world
            .server
            .stop_reports(world.team)
            .iter()
            .map(|report| (report.account, report.version))
            .collect();
        let early = holds_version(&world, 2);

        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(asked, [(world.owner.account, v(1))]);
        assert!(!early);
        all_read(&world, &[&new, &world.editor, &world.viewer], "given away").await;
    }
}

// The teammate's rotation goes to the owner's old keys, so the new computer owes the team one more, and by then it can
// prove everyone.
#[tokio::test]
async fn a_teammate_s_rotation_during_the_recovery_is_followed_by_one_to_the_new_keys() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        world.server.set_rotation_due(world.team, true);
        world.editor.pass().await;
        assert!(holds_version(&world, 2));

        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(keys(&new, &world).await.version, Some(v(3)));
        all_read(&world, &[&new, &world.editor, &world.viewer], "meanwhile").await;
    }
}

// The account keys a lost computer keeps.
struct Lost {
    account: AccountId,
    av: Version,
    keys: AccountKeys,
    key_device: KeyDeviceId,
}

impl Lost {
    async fn of(device: &Device) -> Self {
        let mut txn = device.state.begin().await.unwrap();
        let own = device.keys.own_account(txn.as_mut()).await.unwrap().unwrap();
        Self {
            account: device.account,
            av: own.av,
            keys: own.keys,
            key_device: own.device.key_device,
        }
    }

    fn version(&self, team: TeamId, number: u32, key: &ScopeKey) -> KeyObject {
        let record = VersionRecord::sign(
            &origin(),
            team_key(team, number),
            Start::Next,
            key,
            self.account,
            self.av,
            &self.keys.ask,
        )
        .unwrap();
        KeyObject {
            id: KeyRecordId::Version(record.key),
            body: KeyBody::Version(VersionBody::of(&record)),
        }
    }

    fn wrap(&self, team: TeamId, number: u32, key: &ScopeKey, to: &Self) -> KeyObject {
        let target = scope_key_target(team_key(team, number), to.account, to.av);
        let wrapper = Wrapper {
            account: self.account,
            av: self.av,
            key_device: self.key_device,
        };
        let aek = to.keys.public().unwrap().aek;
        let wrap = Wrap::seal_scope_key(&origin(), target, &aek, key, wrapper, &self.keys.ask).unwrap();
        KeyObject {
            id: KeyRecordId::Wrap(target),
            body: KeyBody::Wrap(WrapBody::of(&wrap)),
        }
    }
}

fn team_key(team: TeamId, version: u32) -> KeyRef {
    KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(version),
    }
}

fn plant(world: &World, object: &KeyObject) {
    world.server.plant_kind(
        ScopeOwner::Team(world.team),
        KindName::parse(object.id.kind().name()).unwrap(),
        &object.id.to_wire(),
        serde_json::from_str(&object.fields_json()).unwrap(),
    );
}

async fn stranger(world: &World) -> Device {
    let id = new_account();
    world.server.set_role(world.team, id, Some(Role::Editor));
    joined(&world.server, id, "dev_stranger", world.dir.path()).await
}

// The server adds an account of its own to the roster, and the lost computer signs its confirmation. The new computer
// can't tell it from a real one, so it wraps to neither, and the teammate's app never counted it.
#[tokio::test]
async fn a_member_the_server_and_the_lost_computer_invent_gets_no_new_key() {
    for before in [true, false] {
        let (world, key) = owned(true).await;
        let invented = stranger(&world).await;
        let (lost, theirs) = (Lost::of(&world.owner).await, Lost::of(&invented).await);
        let wrap = lost.wrap(world.team, 1, &ScopeKey::generate().unwrap(), &theirs);
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        if before {
            plant(&world, &wrap);
        }
        settle(&[&new]).await;
        let early = holds_version(&world, 2);
        if !before {
            plant(&world, &wrap);
        }

        settle(&[&new, &world.editor, &world.viewer]).await;
        settle(&[&invented]).await;

        assert!(!early);
        let to_invented: Vec<u32> = wraps_to(&world, invented.account).iter().map(|wrap| wrap.0).collect();
        assert_eq!(to_invented, [1]);
        assert_ne!(status(&new, &world, invented.account).await, MemberKeyStatus::Holder);
        all_read(&world, &[&new, &world.editor, &world.viewer], "invented").await;
    }
}

// The server lists a removed member again and hides the version that left them out. The confirmation it shows is real.
#[tokio::test]
async fn a_removed_member_s_old_confirmation_gives_them_nothing_while_their_removal_is_hidden() {
    let (world, key) = owned(true).await;
    let removed = world.viewer.account;
    world.server.set_role(world.team, removed, None);
    settle(&[&world.owner, &world.editor]).await;
    assert!(holds_version(&world, 2));
    world.server.set_role(world.team, removed, Some(Role::Editor));
    for record in world.server.records(ScopeOwner::Team(world.team)) {
        if record.kind.as_str().starts_with("key.") && record.record_id.contains("/team/2") {
            world
                .server
                .lose(ScopeOwner::Team(world.team), record.kind.as_str(), &record.record_id);
        }
    }

    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;

    assert_eq!(keys(&new, &world).await.version, Some(v(1)));
    assert!(!holds_version(&world, 2));
    assert_eq!(wraps_to(&world, removed), [(1, world.owner.account, 1)]);
}

// The removal itself is shown: whoever it left out is as good as never confirmed, on the roster or not.
#[tokio::test]
async fn a_removed_member_listed_again_is_left_out_of_every_later_version() {
    let (world, key) = owned(true).await;
    let removed = world.viewer.account;
    world.server.set_role(world.team, removed, None);
    settle(&[&world.owner, &world.editor]).await;
    world.server.set_role(world.team, removed, Some(Role::Editor));

    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new, &world.editor, &world.viewer]).await;

    assert_eq!(keys(&new, &world).await.version, Some(v(3)));
    assert_eq!(wraps_to(&world, removed), [(1, world.owner.account, 1)]);
    assert_eq!(
        status(&new, &world, removed).await,
        MemberKeyStatus::AwaitingConfirmation
    );
    all_read(&world, &[&new, &world.editor], "removed").await;
}

// Once the new computer has joined, a version the lost one signs moves it nowhere, and neither does one from an account
// confirmed only by then.
#[tokio::test]
async fn a_version_from_the_lost_computer_after_the_join_is_never_taken() {
    let (world, key) = owned(true).await;
    let invented = stranger(&world).await;
    let (lost, theirs) = (Lost::of(&world.owner).await, Lost::of(&invented).await);
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    let own = Lost::of(&new).await;
    let forged = ScopeKey::generate().unwrap();

    plant(&world, &lost.wrap(world.team, 1, &forged, &theirs));
    plant(&world, &theirs.version(world.team, 2, &forged));
    plant(&world, &theirs.wrap(world.team, 2, &forged, &own));
    settle(&[&new]).await;

    let keys = keys(&new, &world).await;
    assert_eq!(keys.version, Some(v(1)), "{keys:?}");
    assert!(new.keys.team_writing_version(world.team).await.is_err());
    assert_eq!(wraps_to(&world, invented.account).len(), 1);
}
