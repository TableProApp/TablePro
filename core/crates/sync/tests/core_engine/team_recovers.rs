// The person whose app signed every confirmation of a team starts on a new computer with the recovery key (0108):
// teammates keep reading, and nobody the new computer can't prove a holder is given the next key by it.

use std::sync::Arc;

use secrecy::SecretString;
use serde_json::json;
use tablepro_keys::body::{KeyBody, KeyObject, VersionBody, WrapBody};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, KeyPurpose, TeamId, Version, random_uuid, uuid_to_wire};
use tablepro_keys::keys::{AccountKeys, ScopeKey};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use tablepro_keys::wrap::{Wrap, Wrapper, scope_key_target};
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::key_flows::{
    ApprovalFlows, DeviceFlows, MemberKeyStatus, SessionPhase, ShownAs, TeamFlows, TeamKeys,
};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::KeyVersionState;
use tablepro_sync::api::team_encryption::TeamAccess;
use tablepro_sync::api::team_library::{LibraryPlace, TeamLibraryControl};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::{Device, PersonalLibrary};
use super::harness::{new_account, origin};
use super::team_library_sealed::{FIRST, QUERY, SECOND, World, id, joined, moving, publish, query, sql, v};
use super::team_rejoin::{AFTER, BEFORE, password, recovered_on, share, shop};

// An owner's old computer that made the team's key and confirmed an editor and a viewer, and the owner's recovery key.
pub(super) async fn owned(sealed: bool) -> (World, SecretString) {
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
    owner
        .keys
        .confirm_member(team, editor_id, ShownAs::default())
        .await
        .unwrap();
    owner
        .keys
        .confirm_member(team, viewer_id, ShownAs::default())
        .await
        .unwrap();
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

pub(super) async fn keys(device: &Device, world: &World) -> TeamKeys {
    device.keys.team_keys(world.team).await.unwrap()
}

pub(super) async fn status(device: &Device, world: &World, of: AccountId) -> MemberKeyStatus {
    let keys = keys(device, world).await;
    keys.members.iter().find(|member| member.account == of).unwrap().status
}

pub(super) async fn confirm(device: &Device, world: &World, members: &[&Device]) {
    for member in members {
        device
            .keys
            .confirm_member(world.team, member.account, ShownAs::default())
            .await
            .unwrap();
    }
}

pub(super) async fn settle(devices: &[&Device]) {
    for _ in 0..4 {
        for device in devices {
            device.pass().await;
        }
    }
}

// Every device holds the version in force, no rotation is owed, and each reads what was shared before and after.
pub(super) async fn all_read(world: &World, devices: &[&Device], case: &str) {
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

// The version of the team's key each password of the connection is sealed under on the server.
fn sealed_under(world: &World, id: u128) -> Vec<u64> {
    let connection = Uuid::from_u128(id).simple().to_string();
    world
        .server
        .records(ScopeOwner::Team(world.team))
        .into_iter()
        .filter(|record| record.kind.as_str() == "secret_envelope")
        .filter(|record| record.record_id.replace('-', "").to_lowercase().contains(&connection))
        .filter_map(|record| record.fields?.get("kv")?.as_u64())
        .collect()
}

pub(super) fn holds_version(world: &World, version: u32) -> bool {
    let id = format!("{}/team/{version}", uuid_to_wire(world.team.0));
    world
        .server
        .stored(ScopeOwner::Team(world.team), "key.version", &id)
        .is_some()
}

// The person confirmed both teammates under the keys the lost computer has. Everybody reads on, nobody is dropped, and
// nothing is sealed or rotated until the person confirmed each again.
#[tokio::test]
async fn teammates_read_on_after_the_only_owner_recovers_and_the_key_rotates_once_each_is_confirmed() {
    for (sealed, rotated) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("sealed {sealed}, rotated {rotated}");
        let (world, key) = owned(sealed).await;
        if rotated {
            world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
            settle(&[&world.owner, &world.editor, &world.viewer]).await;
        }
        let before = v(if rotated { 2 } else { 1 });
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.editor, &world.viewer]).await;

        for device in [&new, &world.editor, &world.viewer] {
            let keys = keys(device, &world).await;
            assert!(keys.holder && keys.rotation_due, "{case}: {keys:?}");
            assert_eq!(
                (keys.version, keys.state),
                (Some(before), KeyVersionState::Ok),
                "{case}"
            );
            assert_eq!(
                password(device, &world, BEFORE).await.as_deref(),
                Some("before"),
                "{case}"
            );
        }
        for member in [&world.editor, &world.viewer] {
            assert_eq!(
                status(&new, &world, member.account).await,
                MemberKeyStatus::AwaitingConfirmation,
                "{case}"
            );
        }
        // The server says nothing is due, which this device knows better.
        world.server.set_rotation_due(world.team, false);
        settle(&[&new]).await;
        assert!(new.keys.team_writing_version(world.team).await.is_err(), "{case}");
        world.server.set_rotation_due(world.team, true);
        let by_hand = new.keys.rotate_team(world.team, Vec::new()).await;
        assert_eq!(by_hand.map_err(|error| error.code()), Err("sync.not_allowed"), "{case}");

        confirm(&new, &world, &[&world.editor]).await;
        settle(&[&new]).await;
        assert_eq!(keys(&new, &world).await.version, Some(before), "{case}");
        confirm(&new, &world, &[&world.viewer]).await;
        assert_eq!(keys(&new, &world).await.version, before.next().ok(), "{case}");

        settle(&[&new, &world.editor, &world.viewer]).await;
        all_read(&world, &[&new, &world.editor, &world.viewer], &case).await;
    }
}

// A version a teammate signed proves whom it wraps to, whoever confirmed them first, so there is nobody to wait for.
#[tokio::test]
async fn nobody_is_confirmed_again_when_a_teammate_signed_the_version_in_force() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        world.server.set_rotation_due(world.team, true);
        world.editor.keys.rotate_team(world.team, Vec::new()).await.unwrap();
        settle(&[&world.owner, &world.editor, &world.viewer]).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);

        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(keys(&new, &world).await.version, Some(v(3)), "{case}");
        assert!(!holds_version(&world, 4), "{case}");
        all_read(&world, &[&new, &world.editor, &world.viewer], &case).await;
    }
}

async fn access(device: &Device) -> Option<TeamAccess> {
    device.sync.team_library().await.unwrap().remove(0).access
}

async fn lists(device: &Device, id: u128) -> bool {
    let id = Uuid::from_u128(id);
    let teams = device.sync.team_library().await.unwrap();
    teams
        .iter()
        .flat_map(|team| &team.items)
        .any(|held| Uuid::parse_str(&held.item.id) == Ok(id))
}

async fn unsent(device: &Device) -> Vec<Uuid> {
    let edits = device.sync.unsent_team_edits().await.unwrap();
    edits
        .iter()
        .map(|edit| Uuid::parse_str(&edit.item.id).unwrap())
        .collect()
}

// The app shows whom the change waits for, keeps an edit made meanwhile, and says it all again after a restart.
#[tokio::test]
async fn an_edit_made_during_the_wait_outlives_a_restart_and_goes_up_after_the_confirmations() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let mut new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        let published = new
            .sync
            .publish_team_connections(world.team, vec![shop(AFTER, "after")])
            .await
            .unwrap();
        // A password alone waits too, and the team keeps the one it has.
        let changed = new
            .sync
            .publish_team_connections(world.team, vec![shop(BEFORE, "changed")])
            .await
            .unwrap();
        for publish in [&published, &changed] {
            assert_eq!(
                (publish.unsent > 0, publish.problem.is_some(), publish.secrets_left_out),
                (true, true, None),
                "{case}: {publish:?}"
            );
        }

        for restarted in [false, true] {
            if restarted {
                new = new.restarted().await;
            }
            settle(&[&new]).await;
            let keys = keys(&new, &world).await;
            let waits_for: Vec<_> = keys
                .members
                .iter()
                .filter(|member| member.holder && member.status == MemberKeyStatus::AwaitingConfirmation)
                .map(|member| member.account)
                .collect();
            assert!(keys.rotation_due, "{case}");
            assert_eq!(waits_for.len(), 2, "{case}: {waits_for:?}");
            if sealed {
                assert_eq!(access(&new).await, Some(TeamAccess::RotationBlocked), "{case}");
            }
            assert!(unsent(&new).await.contains(&Uuid::from_u128(AFTER)), "{case}");
            assert!(unsent(&new).await.contains(&Uuid::from_u128(BEFORE)), "{case}");
            // Teammates get the connection and its password together, never one that asks for a password.
            assert_eq!(password(&world.editor, &world, BEFORE).await.as_deref(), Some("before"));
            assert!(lists(&world.editor, BEFORE).await, "{case}");
            assert!(!lists(&world.editor, AFTER).await, "{case}");
            assert!(!holds_version(&world, 2), "{case}");
        }

        confirm(&new, &world, &[&world.editor, &world.viewer]).await;
        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(unsent(&new).await, Vec::<Uuid>::new(), "{case}");
        for device in [&new, &world.editor, &world.viewer] {
            assert_eq!(
                password(device, &world, AFTER).await.as_deref(),
                Some("after"),
                "{case}"
            );
            assert_eq!(
                password(device, &world, BEFORE).await.as_deref(),
                Some("changed"),
                "{case}"
            );
        }
    }
}

// A query on its way into the team or out of it is a change to its library like any other. It waits, a restart included,
// both places keep their copy meanwhile, and afterwards it is in one alone.
#[tokio::test]
async fn a_query_move_started_during_the_wait_ends_after_it_in_one_place() {
    for into_team in [true, false] {
        let case = format!("into the team: {into_team}");
        let (world, key) = owned(true).await;
        publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
        settle(&[&world.editor, &world.viewer]).await;
        let library = PersonalLibrary::with_saved_queries();
        let queries = Arc::clone(&library.saved_queries[0]);
        let account = world.owner.account;
        let mut new =
            Device::with_team_library_over(&world.server, account, "dev_new", world.dir.path(), Some(library)).await;
        new.pass().await;
        new.keys.recover(key).await.unwrap();
        new.approve().await;
        world.server.set_rotation_due(world.team, true);
        queries.put(
            &id(SECOND).to_uppercase(),
            json!({"name": "Revenue", "query": "select 2", "sort_order": 0}),
        );
        settle(&[&new, &world.editor, &world.viewer]).await;
        let (mine, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));
        let (record, request) = if into_team {
            (SECOND, moving(mine, team, SECOND))
        } else {
            (FIRST, moving(team, mine, FIRST))
        };
        // Moved out, the server keeps the row, sealed as a deletion.
        let sent = |world: &World| {
            let row = world.server.stored(world.scope(), QUERY, &id(record));
            row.map(|row| row.fields)
        };
        let before = sent(&world);

        let moved = new.sync.move_queries(request).await.unwrap();
        assert!(moved.refused.is_empty(), "{case}: {moved:?}");
        for restarted in [false, true] {
            if restarted {
                new = new.restarted().await;
            }
            settle(&[&new, &world.editor, &world.viewer]).await;
            assert_eq!(sent(&world), before, "{case}");
            assert_eq!(sql(&world.editor, world.team, record).is_some(), !into_team, "{case}");
            assert!(queries.get(&id(record).to_uppercase()).is_some(), "{case}");
            assert!(unsent(&new).await.contains(&Uuid::from_u128(record)), "{case}");
            assert!(!holds_version(&world, 2), "{case}");
        }

        confirm(&new, &world, &[&world.editor, &world.viewer]).await;
        settle(&[&new, &world.editor, &world.viewer]).await;

        assert_eq!(keys(&new, &world).await.version, Some(v(2)), "{case}");
        assert_eq!(sql(&world.editor, world.team, record).is_some(), into_team, "{case}");
        assert_eq!(queries.get(&id(record).to_uppercase()).is_some(), !into_team, "{case}");
        assert_eq!(unsent(&new).await, Vec::<Uuid>::new(), "{case}");
        assert!(new.sync.query_moves().await.unwrap().is_empty(), "{case}");
    }
}

// The viewer never answers. The owner removes them from the team, or leaves them out by name and confirms them later.
#[tokio::test]
async fn one_member_nobody_reaches_does_not_hold_the_team() {
    for (sealed, removed) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("sealed {sealed}, removed {removed}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        confirm(&new, &world, &[&world.editor]).await;
        settle(&[&new, &world.editor]).await;
        assert!(!holds_version(&world, 2), "{case}");

        let away = world.viewer.account;
        if removed {
            world.server.set_role(world.team, away, None);
        } else {
            new.keys.rotate_team(world.team, vec![away]).await.unwrap();
        }
        settle(&[&new, &world.editor]).await;

        assert_eq!(keys(&new, &world).await.version, Some(v(2)), "{case}");
        assert_eq!(wraps_to(&world, away), [(1, world.owner.account, 1)], "{case}");
        all_read(&world, &[&new, &world.editor], &case).await;
        if removed {
            continue;
        }
        settle(&[&world.viewer]).await;
        assert!(!keys(&world.viewer, &world).await.holder, "{case}");
        assert_eq!(
            status(&new, &world, away).await,
            MemberKeyStatus::AwaitingConfirmation,
            "{case}"
        );
        confirm(&new, &world, &[&world.viewer]).await;
        settle(&[&new, &world.editor, &world.viewer]).await;
        assert_eq!(
            password(&world.viewer, &world, AFTER).await.as_deref(),
            Some("after"),
            "{case}"
        );
    }
}

// The person uses the recovery key again before they confirmed everyone, on another new computer or because the first is
// gone. The first one left the key to the account's newest keys, so the next starts over with nobody dropped.
#[tokio::test]
async fn a_second_recovery_during_the_wait_takes_the_confirmations_itself() {
    for (sealed, first_is_gone) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("sealed {sealed}, first is gone {first_is_gone}");
        let (world, key) = owned(sealed).await;
        let first = recovered_on(&world, world.owner.account, key.clone(), "dev_first").await;
        world.server.set_rotation_due(world.team, true);
        let newcomer = stranger(&world).await;
        settle(&[&first]).await;
        confirm(&first, &world, &[&world.editor, &newcomer]).await;
        settle(&[&first]).await;
        assert_eq!(wraps_to(&world, newcomer.account), [], "{case}");

        let second = recovered_on(&world, world.owner.account, key, "dev_second").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&second, &world.editor, &world.viewer, &newcomer]).await;
        if !first_is_gone {
            approve(&second, &first).await;
            settle(&[&first, &second]).await;
        }

        assert!(!holds_version(&world, 2), "{case}");
        assert!(keys(&second, &world).await.holder, "{case}");
        assert_eq!(
            password(&second, &world, BEFORE).await.as_deref(),
            Some("before"),
            "{case}"
        );
        let by_hand = second.keys.rotate_team(world.team, Vec::new()).await;
        assert_eq!(by_hand.map_err(|error| error.code()), Err("sync.not_allowed"), "{case}");

        confirm(&second, &world, &[&newcomer, &world.editor, &world.viewer]).await;
        let mut all = vec![&second, &world.editor, &world.viewer, &newcomer];
        if !first_is_gone {
            all.push(&first);
        }
        settle(&all).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &all, &case).await;
    }
}

// Removing a computer moves the account's keys once more during the wait, and the team's key has to follow them.
#[tokio::test]
async fn keys_that_move_again_during_the_wait_get_a_copy_of_their_own() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let owner = world.owner.account;
        let first = recovered_on(&world, owner, key.clone(), "dev_first").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&first]).await;
        let sold = Device::with_team_library(&world.server, owner, "dev_sold", world.dir.path()).await;
        approve(&first, &sold).await;
        let review = first.keys.begin_removal(key.clone(), Vec::new()).await.unwrap();
        let removed = vec![Lost::of(&sold).await.key_device];
        first
            .keys
            .finish_removal(review.review, removed, Vec::new())
            .await
            .unwrap();
        settle(&[&first, &world.editor, &world.viewer]).await;
        assert_eq!(
            wraps_to(&world, owner),
            [(1, owner, 1), (1, owner, 2), (1, owner, 3)],
            "{case}"
        );
        assert!(!holds_version(&world, 2), "{case}");

        let second = recovered_on(&world, owner, key, "dev_second").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&second]).await;
        assert!(!holds_version(&world, 2), "{case}");
        confirm(&second, &world, &[&world.editor, &world.viewer]).await;
        let all = [&second, &world.editor, &world.viewer];
        settle(&all).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &all, &case).await;
    }
}

// A replace leaves the rotation to any holder (0056), so a teammate's app answers for the person, by what it counted.
#[tokio::test]
async fn a_new_recovery_key_during_the_wait_lets_a_teammate_rotate_to_everyone() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key.clone(), "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.editor, &world.viewer]).await;
        assert!(!holds_version(&world, 2), "{case}");

        new.replace(key).await;
        world.server.set_rotation_due(world.team, true);
        let all = [&new, &world.editor, &world.viewer];
        settle(&all).await;

        let signers: Vec<_> = wraps_to(&world, world.viewer.account)
            .into_iter()
            .filter(|(version, ..)| *version == 2)
            .map(|(_, signer, _)| signer)
            .collect();
        assert!(!signers.is_empty(), "{case}");
        assert!(!signers.contains(&world.owner.account), "{case}");
        all_read(&world, &all, &case).await;
    }
}

// The recovering computer read no team before its recovery was done, so nothing of that recovery is left to run.
#[tokio::test]
async fn a_team_listed_after_the_recovery_ended_gets_its_copy_too() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let owner = world.owner.account;
        world.server.set_listed(world.team, false);
        let first = recovered_on(&world, owner, key.clone(), "dev_first").await;
        settle(&[&first]).await;
        world.server.set_listed(world.team, true);
        world.server.set_rotation_due(world.team, true);
        settle(&[&first]).await;
        assert!(!holds_version(&world, 2), "{case}");
        assert_eq!(wraps_to(&world, owner), [(1, owner, 1), (1, owner, 2)], "{case}");

        let second = recovered_on(&world, owner, key, "dev_second").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&second]).await;
        confirm(&second, &world, &[&world.editor, &world.viewer]).await;
        let all = [&second, &world.editor, &world.viewer];
        settle(&all).await;

        all_read(&world, &all, &case).await;
    }
}

// The first computer was gone before it read the team, so nothing wrapped the key to the account's newest keys. A
// teammate the person makes an admin rotates (0100). So does any teammate once the person replaces the recovery key,
// which leaves the rotation to them.
#[tokio::test]
async fn a_second_recovery_before_the_first_read_the_team_waits_for_an_admin_or_a_new_recovery_key() {
    for (sealed, replaces) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("sealed {sealed}, replaces {replaces}");
        let (world, key) = owned(sealed).await;
        drop(recovered_on(&world, world.owner.account, key.clone(), "dev_first").await);
        let second = recovered_on(&world, world.owner.account, key.clone(), "dev_second").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&second, &world.editor, &world.viewer]).await;

        assert!(!holds_version(&world, 2), "{case}");
        let waiting = keys(&second, &world).await;
        assert!(!waiting.holder && waiting.holders_known, "{case}: {waiting:?}");
        let refused = second
            .keys
            .confirm_member(world.team, world.editor.account, ShownAs::default())
            .await;
        assert_eq!(refused.map_err(|error| error.code()), Err("keys.not_holder"), "{case}");

        if replaces {
            second.replace(key).await;
        } else {
            world
                .server
                .set_role(world.team, world.viewer.account, Some(Role::Admin));
        }
        let all = [&second, &world.editor, &world.viewer];
        settle(&all).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &all, &case).await;
    }
}

// Apps up to 0.94.0-beta.1 read the copy for the owner's new keys as the end of the wait, and rotate to whoever they
// counted. A rotation by the editor's hand writes the same version.
#[tokio::test]
async fn a_released_app_that_rotates_on_the_copy_drops_nobody() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.editor, &world.viewer]).await;
        let owner = world.owner.account;
        assert_eq!(wraps_to(&world, owner), [(1, owner, 1), (1, owner, 2)], "{case}");
        assert!(!holds_version(&world, 2), "{case}");

        world.editor.keys.rotate_team(world.team, Vec::new()).await.unwrap();
        let all = [&new, &world.editor, &world.viewer];
        settle(&all).await;

        assert_eq!(keys(&new, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &all, &case).await;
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

        confirm(&new, &world, &[&world.editor, &world.viewer]).await;
        settle(&[&world.editor, &world.viewer, &new]).await;

        assert_eq!((dropped.version, dropped.holder), (Some(v(2)), false), "{dropped:?}");
        assert_eq!(keys(&new, &world).await.version, Some(v(2)));
        all_read(&world, &[&new, &world.editor, &world.viewer], "brought back").await;
    }
}

async fn approve(approver: &Device, device: &Device) {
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
    device.approve().await;
    let phase = device.keys.approval_session(request).await.map(|session| session.phase);
    assert!(!matches!(phase, Ok(SessionPhase::Compare { .. })), "{phase:?}");
}

// The second computer is approved while the first still waits for the person, and waits with it. Either takes their
// word, and the other follows.
#[tokio::test]
async fn a_second_computer_approved_meanwhile_waits_too_and_either_takes_the_confirmations() {
    for (sealed, on_second) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("sealed {sealed}, on the second {on_second}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        let second = Device::with_team_library(&world.server, new.account, "dev_second", world.dir.path()).await;
        approve(&new, &second).await;
        settle(&[&second, &new, &world.editor, &world.viewer]).await;

        let waiting = keys(&second, &world).await;
        assert!(waiting.holder && waiting.rotation_due, "{case}: {waiting:?}");
        for member in [&world.editor, &world.viewer] {
            assert_eq!(
                status(&second, &world, member.account).await,
                MemberKeyStatus::AwaitingConfirmation,
                "{case}"
            );
        }
        assert!(!holds_version(&world, 2), "{case}");

        let asked = if on_second { &second } else { &new };
        confirm(asked, &world, &[&world.editor, &world.viewer]).await;
        settle(&[&second, &new, &world.editor, &world.viewer]).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &[&second, &new, &world.editor, &world.viewer], &case).await;
    }
}

// The computer that took the last word has no recovery of its own to finish, and the first one still waits.
#[tokio::test]
async fn a_computer_approved_meanwhile_sends_the_rotation_again_when_it_failed() {
    for (sealed, viewer_leaves) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("sealed {sealed}, viewer leaves {viewer_leaves}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        let second = Device::with_team_library(&world.server, new.account, "dev_second", world.dir.path()).await;
        approve(&new, &second).await;
        settle(&[&second, &new]).await;

        confirm(&second, &world, &[&world.editor]).await;
        if viewer_leaves {
            world.server.set_role(world.team, world.viewer.account, None);
        } else {
            second.wire.cut_next_push();
            confirm(&second, &world, &[&world.viewer]).await;
        }
        assert!(!holds_version(&world, 2), "{case}");
        settle(&[&new]).await;
        assert!(!holds_version(&world, 2), "{case}");

        let mut all = vec![&second, &new, &world.editor];
        if !viewer_leaves {
            all.push(&world.viewer);
        }
        settle(&all).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &all, &case).await;
    }
}

// A computer that was in the team before the recovery counted everyone itself, and can't tell whom the lost computer
// confirmed. So it rotates only when the person says so there, and never answers a confirmation as if it had helped.
#[tokio::test]
async fn an_older_computer_approved_again_leaves_the_rotation_to_the_person() {
    for (sealed, by_hand) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("sealed {sealed}, by hand {by_hand}");
        let (world, key) = owned(sealed).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        approve(&new, &world.owner).await;
        let newcomer = stranger(&world).await;
        settle(&[&world.owner, &new, &world.editor, &world.viewer]).await;

        let old = keys(&world.owner, &world).await;
        assert!(old.holder && old.rotation_due, "{case}: {old:?}");
        for member in [&world.editor, &newcomer] {
            let told = world
                .owner
                .keys
                .confirm_member(world.team, member.account, ShownAs::default())
                .await;
            assert_eq!(
                told.map_err(|error| error.code()),
                Err("sync.team_key_change_first"),
                "{case}"
            );
        }
        settle(&[&world.owner]).await;
        assert!(!holds_version(&world, 2), "{case}");
        assert!(wraps_to(&world, newcomer.account).is_empty(), "{case}");

        if by_hand {
            world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
        } else {
            confirm(&new, &world, &[&world.editor, &world.viewer]).await;
        }
        settle(&[&world.owner, &new, &world.editor, &world.viewer]).await;

        assert_eq!(keys(&world.owner, &world).await.version, Some(v(2)), "{case}");
        let all = [&world.owner, &new, &world.editor, &world.viewer];
        all_read(&world, &all, &case).await;
        confirm(&world.owner, &world, &[&newcomer]).await;
        settle(&[&newcomer]).await;
        assert!(keys(&newcomer, &world).await.holder, "{case}");
    }
}

// The server says nothing is due, so only the account's own keys tell the older computer that a rotation is. A wrap from
// it would make the older ones read as stale to the next computer, which would then drop whom they name.
#[tokio::test]
async fn an_older_computer_confirms_nobody_when_the_server_hides_that_the_key_has_to_change() {
    let (world, key) = owned(false).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    approve(&new, &world.owner).await;
    let newcomer = stranger(&world).await;
    world.server.set_rotation_due(world.team, false);
    settle(&[&world.owner, &new]).await;

    let told = world
        .owner
        .keys
        .confirm_member(world.team, newcomer.account, ShownAs::default())
        .await;

    assert_eq!(told.map_err(|error| error.code()), Err("sync.team_key_change_first"));
    assert!(wraps_to(&world, newcomer.account).is_empty());
    let later = Device::with_team_library(&world.server, new.account, "dev_later", world.dir.path()).await;
    approve(&new, &later).await;
    settle(&[&later]).await;
    let waits: Vec<AccountId> = keys(&later, &world)
        .await
        .members
        .iter()
        .filter(|member| member.holder && member.status == MemberKeyStatus::AwaitingConfirmation)
        .map(|member| member.account)
        .collect();
    assert_eq!(waits.len(), 2, "{waits:?}");
    for member in [&world.editor, &world.viewer] {
        assert!(waits.contains(&member.account));
    }
    confirm(&later, &world, &[&world.editor, &world.viewer]).await;
    settle(&[&later, &new, &world.owner, &world.editor, &world.viewer]).await;
    let all = [&later, &new, &world.owner, &world.editor, &world.viewer];
    all_read(&world, &all, "hidden").await;
}

// The lost computer signs a confirmation once the older computer knows the account's new keys. It counts for nothing
// there, a rotation by hand included.
#[tokio::test]
async fn an_older_computer_counts_nobody_the_lost_one_confirms_after_the_recovery() {
    let (world, key) = owned(true).await;
    let invented = stranger(&world).await;
    let (lost, theirs) = (Lost::of(&world.owner).await, Lost::of(&invented).await);
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    approve(&new, &world.owner).await;
    settle(&[&world.owner, &new]).await;

    plant(
        &world,
        &lost.wrap(world.team, 1, &ScopeKey::generate().unwrap(), &theirs),
    );
    settle(&[&world.owner, &new]).await;
    assert_eq!(
        status(&world.owner, &world, invented.account).await,
        MemberKeyStatus::AwaitingConfirmation
    );
    let told = world
        .owner
        .keys
        .confirm_member(world.team, invented.account, ShownAs::default())
        .await;
    assert_eq!(told.map_err(|error| error.code()), Err("sync.team_key_change_first"));

    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    settle(&[&world.owner, &new, &world.editor, &world.viewer]).await;

    assert_eq!(wraps_to(&world, invented.account), [(1, world.owner.account, 1)]);
    let all = [&world.owner, &new, &world.editor, &world.viewer];
    all_read(&world, &all, "planted").await;
}

// Asked again about someone it already took the person's word for, the computer sends the rotation that failed, and
// says so when nothing came of it.
#[tokio::test]
async fn a_confirmation_that_changes_nothing_is_never_a_success_while_the_rotation_is_due() {
    let (world, key) = owned(false).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    let again = |member: AccountId| new.keys.confirm_member(world.team, member, ShownAs::default());

    confirm(&new, &world, &[&world.editor]).await;
    let told = again(world.editor.account).await;
    assert_eq!(told.map_err(|error| error.code()), Err("sync.team_key_change_first"));
    new.wire.cut_next_push();
    confirm(&new, &world, &[&world.viewer]).await;
    new.wire.cut_next_push();
    assert!(again(world.viewer.account).await.is_err());
    assert!(!holds_version(&world, 2));
    again(world.viewer.account).await.unwrap();
    assert!(holds_version(&world, 2));
    again(world.viewer.account).await.unwrap();

    settle(&[&new, &world.editor, &world.viewer]).await;
    all_read(&world, &[&new, &world.editor, &world.viewer], "again").await;
}

// The last word may prove whoever that member confirmed too. And the server clears its mark with nothing rotated, so
// only this computer knows that one is still to come.
#[tokio::test]
async fn a_rotation_that_failed_stays_due_on_the_computer_that_took_the_last_word() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = owned(sealed).await;
        let (admin, _, guest) = with_admin(&world).await;
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new]).await;
        let second = Device::with_team_library(&world.server, new.account, "dev_second", world.dir.path()).await;
        approve(&new, &second).await;
        settle(&[&second, &new]).await;
        confirm(&second, &world, &[&world.editor, &world.viewer]).await;
        assert_eq!(
            status(&second, &world, guest.account).await,
            MemberKeyStatus::AwaitingConfirmation,
            "{case}"
        );

        second.wire.cut_next_push();
        confirm(&second, &world, &[&admin]).await;
        world.server.set_rotation_due(world.team, false);
        assert!(!holds_version(&world, 2), "{case}");
        let waiting = keys(&second, &world).await;
        assert!(waiting.rotation_due, "{case}: {waiting:?}");
        assert!(second.keys.team_writing_version(world.team).await.is_err(), "{case}");

        // Whatever pass sends the password, the lost computer's key never seals it.
        share(&second, &world, AFTER, "after").await;
        let all = [&second, &new, &admin, &guest, &world.editor, &world.viewer];
        settle(&all).await;

        assert_eq!(keys(&second, &world).await.version, Some(v(2)), "{case}");
        assert_eq!(sealed_under(&world, AFTER), [2], "{case}");
        for device in all {
            assert_eq!(
                password(device, &world, AFTER).await.as_deref(),
                Some("after"),
                "{case}"
            );
        }
    }
}

// Both computers take everyone's word, and the second sends its rotation when the first one's has landed.
#[tokio::test]
async fn two_computers_that_rotate_at_once_write_one_version() {
    let (world, key) = owned(false).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    let second = Device::with_team_library(&world.server, new.account, "dev_second", world.dir.path()).await;
    approve(&new, &second).await;
    settle(&[&second, &new]).await;

    for device in [&new, &second] {
        confirm(device, &world, &[&world.editor, &world.viewer]).await;
    }
    let all = [&second, &new, &world.editor, &world.viewer];
    settle(&all).await;

    assert_eq!(keys(&second, &world).await.version, Some(v(2)));
    assert!(!holds_version(&world, 3));
    all_read(&world, &all, "at once").await;
}

// An admin, and an editor that admin confirmed. The owner confirmed the others.
async fn with_admin(world: &World) -> (Device, SecretString, Device) {
    let admin_id = new_account();
    world.server.set_role(world.team, admin_id, Some(Role::Admin));
    let admin = Device::with_team_library(&world.server, admin_id, "dev_admin", world.dir.path()).await;
    let key = admin.genesis().await;
    admin.pass().await;
    world.owner.pass().await;
    confirm(&world.owner, world, &[&admin]).await;
    admin.pass().await;
    let guest_id = new_account();
    world.server.set_role(world.team, guest_id, Some(Role::Editor));
    let guest = joined(&world.server, guest_id, "dev_guest", world.dir.path()).await;
    admin.pass().await;
    confirm(&admin, world, &[&guest]).await;
    settle(&[&guest, &world.owner, &world.editor, &world.viewer]).await;
    (admin, key, guest)
}

// The owner's confirmations are proven, since the owner's keys never moved.
#[tokio::test]
async fn an_admin_who_recovers_confirms_only_whom_they_confirmed() {
    let (world, _) = owned(false).await;
    let (admin, key, guest) = with_admin(&world).await;
    let new = recovered_on(&world, admin.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new, &world.owner]).await;
    assert!(!holds_version(&world, 2));
    assert_eq!(
        status(&new, &world, world.editor.account).await,
        MemberKeyStatus::Holder
    );

    confirm(&new, &world, &[&guest]).await;

    let all = [&new, &guest, &world.owner, &world.editor, &world.viewer];
    settle(&all).await;
    assert_eq!(keys(&new, &world).await.version, Some(v(2)));
    all_read(&world, &all, "admin").await;
}

#[tokio::test]
async fn whoever_a_confirmed_admin_confirmed_needs_no_confirmation_of_their_own() {
    let (world, key) = owned(false).await;
    let (admin, _, guest) = with_admin(&world).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;

    confirm(&new, &world, &[&world.editor, &world.viewer, &admin]).await;

    assert_eq!(keys(&new, &world).await.version, Some(v(2)));
    let all = [&new, &admin, &guest, &world.editor, &world.viewer];
    settle(&all).await;
    all_read(&world, &all, "through the admin").await;
}

// Both owners recover before either is done. Each waits for their own word, and the first to give it lets the other in.
#[tokio::test]
async fn two_owners_who_recover_at_once_drop_nobody() {
    for both_confirm in [false, true] {
        let case = format!("both confirm {both_confirm}");
        let (world, key) = owned(false).await;
        let (other, other_key, guest) = with_admin(&world).await;
        world.server.set_role(world.team, other.account, Some(Role::Owner));
        let one = recovered_on(&world, world.owner.account, key, "dev_one").await;
        let two = recovered_on(&world, other.account, other_key, "dev_two").await;
        world.server.set_rotation_due(world.team, true);
        let all = [&one, &two, &guest, &world.editor, &world.viewer];
        settle(&all).await;
        assert!(!holds_version(&world, 2), "{case}");

        if both_confirm {
            // The first owner signed the version, so nobody has to confirm them.
            assert_eq!(status(&two, &world, one.account).await, MemberKeyStatus::Holder);
            confirm(&two, &world, &[&guest, &world.editor]).await;
        }
        confirm(&one, &world, &[&two, &guest, &world.editor, &world.viewer]).await;
        if both_confirm {
            // The first owner's rotation answered already, so this may find nothing left to confirm.
            let _ = two
                .keys
                .confirm_member(world.team, world.viewer.account, ShownAs::default())
                .await;
        }
        settle(&all).await;

        all_read(&world, &all, &case).await;
    }
}

// An admin rotates by hand while the owner's new computer waits. The version is that admin's own word on who holds it.
#[tokio::test]
async fn an_admin_s_rotation_by_hand_ends_the_wait() {
    for sealed in [false, true] {
        let (world, key) = owned(sealed).await;
        world
            .server
            .set_role(world.team, world.editor.account, Some(Role::Admin));
        let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
        world.server.set_rotation_due(world.team, true);
        settle(&[&new, &world.editor]).await;
        assert!(!holds_version(&world, 2));

        world.editor.keys.rotate_team(world.team, Vec::new()).await.unwrap();

        settle(&[&new, &world.editor, &world.viewer]).await;
        assert_eq!(keys(&new, &world).await.version, Some(v(2)));
        all_read(&world, &[&new, &world.editor, &world.viewer], "by hand").await;
    }
}

// The creator is an editor by the time they recover, so they can confirm nobody. Their device asks the new owner, whose
// own computer counted everyone, and takes the question back.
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
pub(super) struct Lost {
    account: AccountId,
    av: Version,
    keys: AccountKeys,
    key_device: KeyDeviceId,
}

impl Lost {
    pub(super) async fn of(device: &Device) -> Self {
        let mut txn = device.state.begin().await.unwrap();
        let own = device.keys.own_account(txn.as_mut()).await.unwrap().unwrap();
        Self {
            account: device.account,
            av: own.av,
            keys: own.keys,
            key_device: own.device.key_device,
        }
    }

    pub(super) fn version(&self, team: TeamId, number: u32, key: &ScopeKey) -> KeyObject {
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

// The server adds an account of its own to the roster, and the lost computer signs its confirmation, which a teammate
// who has not read the owner's new keys counts. The new computer lists it with the others when it joined after that, and
// gives it nothing before the person's word.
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
        if !before {
            plant(&world, &wrap);
        }
        settle(&[&new, &world.editor, &world.viewer]).await;
        let owner = world.owner.account;
        assert!(!holds_version(&world, 2));
        assert_eq!(wraps_to(&world, owner), [(1, owner, 1), (1, owner, 2)]);

        confirm(&new, &world, &[&world.editor, &world.viewer]).await;
        settle(&[&new, &world.editor, &world.viewer]).await;
        assert_eq!(holds_version(&world, 2), !before);
        if before {
            world.server.set_role(world.team, invented.account, None);
            settle(&[&new, &world.editor, &world.viewer]).await;
        }

        assert_eq!(keys(&new, &world).await.version, Some(v(2)));
        assert_eq!(
            wraps_to(&world, invented.account),
            [(1, world.owner.account, 1)],
            "before {before}"
        );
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
    confirm(&new, &world, &[&world.editor]).await;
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

// Planted before the join, that confirmation counts as any other the old keys signed. The account it names may sign the
// version this device takes next, and is then given the ones after it (0108). The key in force before stays unread.
#[tokio::test]
async fn a_version_from_an_account_planted_before_the_join_is_taken_as_at_the_join() {
    let (world, key) = owned(true).await;
    let invented = stranger(&world).await;
    let (lost, theirs) = (Lost::of(&world.owner).await, Lost::of(&invented).await);
    let forged = ScopeKey::generate().unwrap();
    plant(&world, &lost.wrap(world.team, 1, &forged, &theirs));
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    world.server.set_rotation_due(world.team, true);
    settle(&[&new]).await;
    assert!(!holds_version(&world, 2));
    let own = Lost::of(&new).await;

    plant(&world, &theirs.version(world.team, 2, &forged));
    plant(&world, &theirs.wrap(world.team, 2, &forged, &own));
    settle(&[&new]).await;

    assert_eq!(keys(&new, &world).await.version, Some(v(3)));
    assert_eq!(status(&new, &world, invented.account).await, MemberKeyStatus::Holder);
    let owner = world.owner.account;
    assert_eq!(wraps_to(&world, invented.account), [(1, owner, 1), (3, owner, 2)]);
    for member in [&world.editor, &world.viewer] {
        assert_eq!(
            status(&new, &world, member.account).await,
            MemberKeyStatus::AwaitingConfirmation
        );
    }
}
