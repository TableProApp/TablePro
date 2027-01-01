// An account's keys change after the server went back to a backup that lost an earlier change of them (0051, Restore). A
// teammate may follow the lost one, and refuses another at its `av` for good.

use std::collections::HashSet;

use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, ResetId};
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, ApprovalFlows, DeviceFlows, KeyNoticeKind, KeyState, LockCause, MemberKeyStatus,
    ResetFlows, ResetKind, ResetState, ShownAs, TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{HeldReason, Row, RowKey, RowRange, Table};
use tablepro_sync::api::team_library::{
    TeamEdit, TeamItemRef, TeamLibraryControl, TeamPublish, TeamQuery, UnsentState,
};
use tablepro_sync::api::transport::{RejectedCode, TransportError};
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::Device;
use super::harness::{new_account, typed_back};
use super::restored_approval::approve;
use super::team_library_sealed::{FIRST, SECOND, World, holds, id, problem, publish, query, sql, v};
use super::team_recovers::{all_read, confirm, holds_version, keys, owned, settle, status};
use super::team_rejoin::{AFTER, BEFORE, password, recovered_on, share};

// The `av`s the server holds a certificate of the account at.
fn certificates(world: &World, account: AccountId) -> Vec<u32> {
    let mut avs: Vec<u32> = world
        .server
        .records(ScopeOwner::Personal(account))
        .into_iter()
        .filter(|record| record.kind.as_str() == "key.account")
        .filter_map(|record| record.record_id.rsplit('/').next()?.parse().ok())
        .collect();
    avs.sort_unstable();
    avs
}

async fn lost_a_recovery(sealed: bool) -> (World, SecretString) {
    lost_recoveries(sealed, &["dev_new"]).await
}

// The owner recovered on each new computer in turn and only the editor's saw it, then the server lost them all. The
// owner's old computer, which missed them too, is `world.owner`.
async fn lost_recoveries(sealed: bool, rows: &[&str]) -> (World, SecretString) {
    let (world, key) = owned(sealed).await;
    settle(&[&world.owner, &world.editor, &world.viewer]).await;
    let backup = world.server.backup();
    for row in rows {
        let lost = recovered_on(&world, world.owner.account, key.clone(), row).await;
        settle(&[&lost, &world.editor]).await;
    }
    assert_eq!(certificates(&world, world.owner.account).len(), rows.len() + 1);
    world.server.restore(&backup);
    settle(&[&world.editor, &world.viewer]).await;
    assert_eq!(certificates(&world, world.owner.account), [1]);
    (world, key)
}

async fn everyone_is_confirmed(new: &Device, world: &World, case: &str) {
    world.server.set_rotation_due(world.team, true);
    let everyone = [new, &world.editor, &world.viewer];
    settle(&everyone).await;
    assert!(!holds_version(world, 2), "{case}");
    confirm(new, world, &[&world.editor, &world.viewer]).await;
    settle(&everyone).await;
    assert_eq!(keys(new, world).await.version, Some(v(2)), "{case}");
    assert!(!holds_version(world, 3), "{case}");
    all_read(world, &everyone, case).await;
}

#[tokio::test]
async fn teammates_follow_a_second_recovery_whether_or_not_they_saw_the_one_the_server_lost() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = lost_a_recovery(sealed).await;

        let new = recovered_on(&world, world.owner.account, key, "dev_again").await;

        assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
        everyone_is_confirmed(&new, &world, &case).await;
    }
}

#[tokio::test]
async fn a_recovery_with_no_restore_changes_the_keys_once() {
    let (world, key) = owned(true).await;
    let new = recovered_on(&world, world.owner.account, key, "dev_new").await;
    settle(&[&new, &world.editor, &world.viewer]).await;
    assert_eq!(certificates(&world, world.owner.account), [1, 2]);
}

// The first change after a restore already took the `av` nobody saw.
#[tokio::test]
async fn only_the_first_change_after_a_restore_is_made_twice() {
    let (world, key) = lost_a_recovery(true).await;
    let new = recovered_on(&world, world.owner.account, key.clone(), "dev_again").await;
    settle(&[&new]).await;
    let review = new.keys.begin_removal(key, Vec::new()).await.unwrap();
    new.keys
        .finish_removal(review.review, Vec::new(), Vec::new())
        .await
        .unwrap();
    assert_eq!(certificates(&world, world.owner.account), [1, 2, 3, 4]);
}

// The owner's old computer never saw the recovery the server lost.
#[tokio::test]
async fn teammates_follow_a_removal_from_a_computer_that_missed_the_lost_change() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = lost_a_recovery(sealed).await;
        let everyone = [&world.owner, &world.editor, &world.viewer];
        settle(&[&world.owner]).await;

        let review = world.owner.keys.begin_removal(key, Vec::new()).await.unwrap();
        world
            .owner
            .keys
            .finish_removal(review.review, Vec::new(), Vec::new())
            .await
            .unwrap();
        settle(&everyone).await;

        assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
        assert_eq!(keys(&world.owner, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &everyone, &case).await;
    }
}

#[tokio::test]
async fn teammates_follow_a_replace_from_a_computer_that_missed_the_lost_change() {
    for sealed in [false, true] {
        let case = format!("sealed {sealed}");
        let (world, key) = lost_a_recovery(sealed).await;
        let everyone = [&world.owner, &world.editor, &world.viewer];
        settle(&[&world.owner]).await;

        world.owner.replace(key).await;
        settle(&everyone).await;

        assert_eq!(certificates(&world, world.owner.account), [1, 2, 3, 4], "{case}");
        assert_eq!(keys(&world.owner, &world).await.version, Some(v(2)), "{case}");
        all_read(&world, &everyone, &case).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Fault {
    FirstCut,
    FirstUnanswered,
    SecondCut,
    SecondUnanswered,
}

async fn recovers_with(new: &Device, key: SecretString, fault: Fault) -> Result<(), SyncError> {
    match fault {
        Fault::FirstCut => new.wire.cut_next_push(),
        Fault::FirstUnanswered => new.wire.lose_next_answer(),
        Fault::SecondCut | Fault::SecondUnanswered => {
            let (reached, release) = new.wire.hold_next_push();
            let meanwhile = async {
                reached.notified().await;
                if fault == Fault::SecondCut {
                    new.wire.cut_next_push();
                    release.notify_one();
                    return;
                }
                let (second, go) = new.wire.hold_next_push();
                release.notify_one();
                second.notified().await;
                new.wire.lose_next_answer();
                go.notify_one();
            };
            return tokio::join!(new.keys.recover(key), meanwhile).0;
        }
    }
    new.keys.recover(key).await
}

// The app dies with one of the two changes unanswered. The next start, or the recovery key once more, ends both, and
// nothing goes to the team between them.
#[tokio::test]
async fn a_change_cut_off_between_the_two_is_finished() {
    for fault in [
        Fault::FirstCut,
        Fault::FirstUnanswered,
        Fault::SecondCut,
        Fault::SecondUnanswered,
    ] {
        for typed_again in [false, true] {
            let case = format!("{fault:?}, typed again {typed_again}");
            let (world, key) = lost_a_recovery(true).await;
            let new =
                Device::with_team_library(&world.server, world.owner.account, "dev_again", world.dir.path()).await;
            new.pass().await;

            let answer = recovers_with(&new, key.clone(), fault).await;
            let first_applied = matches!(fault, Fault::SecondCut | Fault::SecondUnanswered);
            assert_eq!(answer.is_ok(), first_applied, "{case}: {answer:?}");
            if fault == Fault::SecondCut {
                new.approve().await;
                let early = new
                    .keys
                    .confirm_member(world.team, world.editor.account, ShownAs::default())
                    .await;
                assert_eq!(early.map_err(|error| error.code()), Err("sync.not_allowed"), "{case}");
            }

            let new = new.restarted().await;
            if typed_again && !first_applied {
                new.keys.recover(key).await.unwrap();
            }
            new.pass().await;
            new.approve().await;
            settle(&[&new]).await;

            assert!(matches!(new.key_state().await, KeyState::Approved { .. }), "{case}");
            assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
            everyone_is_confirmed(&new, &world, &case).await;
        }
    }
}

// The server refuses the second change, as when another computer took its place. The recovery is done all the same, and
// a new recovery key brings back who follows the lost one.
#[tokio::test]
async fn a_recovery_is_done_when_only_its_second_change_is_refused() {
    for on_a_later_pass in [false, true] {
        let case = format!("on a later pass {on_a_later_pass}");
        let (world, key) = lost_a_recovery(true).await;
        let new = Device::with_team_library(&world.server, world.owner.account, "dev_again", world.dir.path()).await;
        new.pass().await;

        if on_a_later_pass {
            let (reached, release) = new.wire.hold_next_push();
            let meanwhile = async {
                reached.notified().await;
                new.wire.set_offline(true);
                release.notify_one();
            };
            let (answer, ()) = tokio::join!(new.keys.recover(key.clone()), meanwhile);
            assert_eq!(answer, Ok(()), "{case}");
            new.wire.set_offline(false);
            new.wire.refuse_items(Some(RejectedCode::BadValue));
            new.approve().await;
            new.pass().await;
        } else {
            let (reached, release) = new.wire.hold_next_push();
            let meanwhile = async {
                reached.notified().await;
                let (second, go) = new.wire.hold_next_push();
                release.notify_one();
                second.notified().await;
                new.wire.refuse_items(Some(RejectedCode::BadValue));
                go.notify_one();
            };
            let (answer, ()) = tokio::join!(new.keys.recover(key.clone()), meanwhile);
            assert_eq!(answer, Ok(()), "{case}");
            new.approve().await;
        }
        new.wire.refuse_items(None);
        let new = new.restarted().await;
        let everyone = [&new, &world.editor, &world.viewer];
        settle(&everyone).await;
        assert!(matches!(new.key_state().await, KeyState::Approved { .. }), "{case}");
        assert_eq!(certificates(&world, world.owner.account), [1, 2], "{case}");

        // A teammate who counted everyone rotates the team for the person once the new certificate is there.
        new.replace(key).await;
        settle(&everyone).await;
        assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
        all_read(&world, &everyone, &case).await;
    }
}

// The backup lost one change more than the two make up for, so the editor's computer already follows other keys at both.
async fn stopped() -> (World, Device, SecretString) {
    let (world, key) = lost_recoveries(true, &["dev_new", "dev_newer"]).await;
    publish(&world.editor, world.team, vec![query(FIRST, "Orders", "select 1")]).await;
    let new = recovered_on(&world, world.owner.account, key.clone(), "dev_again").await;
    assert_eq!(certificates(&world, world.owner.account), [1, 2, 3]);
    world.server.set_rotation_due(world.team, true);
    settle(&[&new, &world.editor, &world.viewer]).await;
    confirm(&new, &world, &[&world.editor, &world.viewer]).await;
    settle(&[&new, &world.editor, &world.viewer]).await;
    assert_eq!(world.server.stop_reports(world.team).len(), 1);
    (world, new, key)
}

#[tokio::test]
async fn a_device_that_refuses_the_keys_that_confirmed_it_again_is_not_offered_that_once_more() {
    let (world, new, key) = stopped().await;

    let shown = keys(&new, &world).await.stopped;
    let answer = new
        .keys
        .confirm_member(world.team, world.editor.account, ShownAs::default())
        .await;
    assert_eq!(shown.len(), 1);
    assert!(!shown[0].can_reconfirm && shown[0].confirmed_again, "{shown:?}");
    assert_eq!(answer.map_err(|error| error.code()), Err("sync.not_allowed"));

    // What the apps say does it.
    new.replace(key).await;
    settle(&[&new, &world.editor, &world.viewer]).await;
    assert!(keys(&new, &world).await.stopped.is_empty());
    assert!(keys(&world.editor, &world).await.holder);
}

fn stored_passwords(device: &Device, world: &World) -> Vec<Value> {
    let store = device.store.as_ref().unwrap();
    let held = store
        .team_blocking(&ScopeName::Team(world.team).wire())
        .unwrap()
        .unwrap();
    held.envelopes.into_iter().map(|envelope| envelope.fields).collect()
}

async fn orders(device: &Device, world: &World, opened: &str, edited: &str) -> TeamPublish {
    let edit = TeamEdit {
        opened: Some(query(FIRST, "Orders", opened)),
        edited: query(FIRST, "Orders", edited),
    };
    save(device, world, edit).await
}

async fn save(device: &Device, world: &World, edit: TeamEdit<TeamQuery>) -> TeamPublish {
    device
        .sync
        .save_team_queries(world.team, Vec::new(), vec![edit])
        .await
        .unwrap()
}

// The editor's computer has no way to the version it refused, also once it holds a later one. It keeps the copies and
// passwords it has, and says why an edit of such an item doesn't go up.
#[tokio::test]
async fn what_a_device_cannot_open_costs_it_no_password_and_says_why_its_edit_waits() {
    let (world, new, key) = stopped().await;
    let everyone = [&new, &world.editor, &world.viewer];
    let saved = orders(&new, &world, "select 1", "select 'new'").await;
    assert_eq!((saved.unsent, saved.problem), (0, None));
    share(&new, &world, BEFORE, "changed").await;
    settle(&everyone).await;
    assert_eq!(password(&world.editor, &world, BEFORE).await.as_deref(), Some("before"));

    let passwords = stored_passwords(&world.editor, &world);
    assert_eq!(passwords.len(), 1);

    new.replace(key).await;
    settle(&everyone).await;
    assert!(keys(&world.editor, &world).await.holder);
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(problem(&world.editor, world.team).await, None);
    let saved = orders(&world.editor, &world, "select 1", "select 'mine'").await;
    let code = "sync.team_library.item_unreadable";
    assert_eq!((saved.unsent, saved.problem.as_deref()), (1, Some(code)));
    assert_eq!(problem(&world.editor, world.team).await.as_deref(), Some(code));
    let listed = world.editor.sync.unsent_team_edits().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, UnsentState::Refused { code: code.to_owned() });
    let other = TeamEdit {
        opened: None,
        edited: query(SECOND, "Users", "select 2"),
    };
    let other = save(&world.editor, &world, other).await;
    assert_eq!((other.unsent, other.problem), (0, None));

    // Out of reach, and still stored.
    assert_eq!(password(&world.editor, &world, BEFORE).await, None);
    assert_eq!(stored_passwords(&world.editor, &world), passwords);

    // Saved again, the item asks the person about their edit and the password opens.
    let saved = orders(&new, &world, "select 'new'", "select 'newer'").await;
    assert_eq!((saved.unsent, saved.problem), (0, None));
    share(&new, &world, BEFORE, "again").await;
    settle(&everyone).await;
    asked_about_orders(&world, &new, "select 'newer'").await;
    assert_eq!(password(&world.editor, &world, BEFORE).await.as_deref(), Some("again"));
}

async fn asked_about_orders(world: &World, new: &Device, theirs: &str) {
    let listed = world.editor.sync.unsent_team_edits().await.unwrap();
    assert!(
        matches!(&listed[..], [edit] if edit.state == UnsentState::Conflict),
        "{listed:?}"
    );
    assert_eq!(problem(&world.editor, world.team).await, None);
    for device in [new, &world.viewer] {
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some(theirs));
    }
}

// A deletion of an item whose copy this device can't open waits as an edit does, and the person can take it back. An item
// it never had is no deletion.
#[tokio::test]
async fn a_deletion_that_waits_is_listed_and_can_be_taken_back() {
    let (world, new, key) = stopped().await;
    let everyone = [&new, &world.editor, &world.viewer];
    orders(&new, &world, "select 1", "select 'new'").await;
    let added = TeamEdit {
        opened: None,
        edited: query(SECOND, "Users", "select 2"),
    };
    save(&new, &world, added).await;
    settle(&everyone).await;
    new.replace(key).await;
    settle(&everyone).await;
    assert!(world.editor.sync.unsent_team_edits().await.unwrap().is_empty());

    let deleted = world
        .editor
        .sync
        .remove_team_items(
            world.team,
            vec![TeamItemRef {
                kind: TeamLibraryKind::Query,
                id: id(FIRST),
            }],
        )
        .await
        .unwrap();
    let code = "sync.team_library.item_unreadable";
    assert_eq!((deleted.unsent, deleted.problem.as_deref()), (1, Some(code)));
    let listed = world.editor.sync.unsent_team_edits().await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].deletion && listed[0].item.id == id(FIRST), "{listed:?}");
    assert_eq!(listed[0].state, UnsentState::Refused { code: code.to_owned() });
    settle(&everyone).await;
    assert_eq!(sql(&new, world.team, FIRST).as_deref(), Some("select 'new'"));

    world.editor.sync.discard_team_edits(Some(world.team)).await.unwrap();
    settle(&everyone).await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    assert!(world.editor.sync.unsent_team_edits().await.unwrap().is_empty());
    assert_eq!(problem(&world.editor, world.team).await, None);
}

// The way out the owner has: a new recovery key, then the items and passwords saved again.
#[tokio::test]
async fn what_the_owner_saves_again_reaches_a_device_past_the_version_it_refused() {
    let (world, new, key) = stopped().await;
    let everyone = [&new, &world.editor, &world.viewer];
    assert_eq!(password(&world.editor, &world, BEFORE).await.as_deref(), Some("before"));
    orders(&new, &world, "select 1", "select 'new'").await;
    share(&new, &world, BEFORE, "changed").await;
    settle(&everyone).await;
    new.replace(key).await;
    settle(&everyone).await;

    orders(&new, &world, "select 'new'", "select 'newer'").await;
    let added = TeamEdit {
        opened: None,
        edited: query(SECOND, "Users", "select 2"),
    };
    save(&new, &world, added).await;
    share(&new, &world, BEFORE, "again").await;
    settle(&everyone).await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 'newer'"));
    assert_eq!(sql(&world.editor, world.team, SECOND).as_deref(), Some("select 2"));
    assert_eq!(password(&world.editor, &world, BEFORE).await.as_deref(), Some("again"));

    let saved = orders(&world.editor, &world, "select 'newer'", "select 'mine'").await;
    assert_eq!((saved.unsent, saved.problem), (0, None));
    settle(&everyone).await;
    assert_eq!(sql(&new, world.team, FIRST).as_deref(), Some("select 'mine'"));
}

// The pass that takes the new version meets the item saved under it before it can place it. The edit made meanwhile
// waits for that place, and then asks, instead of replacing text the person never saw.
#[tokio::test]
async fn an_edit_never_replaces_a_newer_copy_the_device_has_yet_to_place() {
    let (world, new, key) = stopped().await;
    world.editor.wire.set_offline(true);
    let edit = TeamEdit {
        opened: Some(query(FIRST, "Orders", "select 1")),
        edited: query(FIRST, "Orders", "select 'mine'"),
    };
    let _ = world
        .editor
        .sync
        .save_team_queries(world.team, Vec::new(), vec![edit])
        .await;
    new.replace(key).await;
    settle(&[&new, &world.viewer]).await;
    orders(&new, &world, "select 1", "select 'new'").await;

    world.editor.wire.set_offline(false);
    world.editor.pass().await;
    let waits = Some(HeldReason::AwaitingDeviceApproval);
    assert_eq!(holds(&world.editor, world.team, FIRST).await, waits);
    let listed = world.editor.sync.unsent_team_edits().await.unwrap();
    assert!(
        matches!(&listed[..], [edit] if edit.state == UnsentState::Waiting),
        "{listed:?}"
    );
    assert_eq!(problem(&world.editor, world.team).await, None);
    settle(&[&new, &world.viewer]).await;
    assert_eq!(sql(&new, world.team, FIRST).as_deref(), Some("select 'new'"));
    settle(&[&new, &world.editor, &world.viewer]).await;
    asked_about_orders(&world, &new, "select 'new'").await;
}

// What the two changes don't cover: the server lost a new recovery key. A teammate who followed it never takes the old
// identity back, so they start over with a recovery key of their own.
#[tokio::test]
async fn a_teammate_who_followed_a_lost_recovery_key_reads_on_and_starts_over() {
    let (world, key) = owned(true).await;
    let late = new_account();
    world.server.set_role(world.team, late, Some(Role::Editor));
    let followed = Device::with_team_library(&world.server, late, "dev_late", world.dir.path()).await;
    let late_key = followed.genesis().await;
    settle(&[&followed, &world.owner]).await;
    confirm(&world.owner, &world, &[&followed]).await;
    settle(&[&world.owner, &world.editor, &world.viewer, &followed]).await;
    let backup = world.server.backup();
    world.owner.replace(key.clone()).await;
    settle(&[&world.owner, &followed]).await;
    world.server.restore(&backup);

    let new = recovered_on(&world, world.owner.account, key, "dev_again").await;
    settle(&[&new, &world.editor, &world.viewer, &followed]).await;
    confirm(&new, &world, &[&world.editor, &world.viewer, &followed]).await;
    settle(&[&new, &world.editor, &world.viewer, &followed]).await;
    assert!(!keys(&followed, &world).await.holder);
    assert_eq!(password(&followed, &world, BEFORE).await.as_deref(), Some("before"));

    drop(followed);
    let over = recovered_on(&world, late, late_key, "dev_over").await;
    let everyone = [&new, &world.editor, &world.viewer, &over];
    settle(&everyone).await;
    all_read(&world, &everyone, "started over").await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Older {
    On,
    OnAfterwards,
    Off,
}

// The computer the owner no longer has. Whenever it hears of the two changes, it ends left out and opens nothing sealed
// since.
#[tokio::test]
async fn the_older_computer_is_left_out_of_both_changes() {
    for sealed in [false, true] {
        for older in [Older::On, Older::OnAfterwards, Older::Off] {
            let case = format!("sealed {sealed}, {older:?}");
            let (world, key) = owned(sealed).await;
            settle(&[&world.owner, &world.editor, &world.viewer]).await;
            let backup = world.server.backup();
            world.server.restore(&backup);
            settle(&[&world.owner, &world.editor, &world.viewer]).await;

            let new = Device::with_team_library(&world.server, world.owner.account, "dev_new", world.dir.path()).await;
            new.pass().await;
            if older == Older::On {
                let (reached, release) = new.wire.hold_next_push();
                let meanwhile = async {
                    reached.notified().await;
                    let (second, go) = new.wire.hold_next_push();
                    release.notify_one();
                    second.notified().await;
                    settle(&[&world.owner]).await;
                    go.notify_one();
                };
                tokio::join!(new.keys.recover(key), meanwhile).0.unwrap();
            } else {
                new.keys.recover(key).await.unwrap();
            }
            new.approve().await;
            if older != Older::Off {
                settle(&[&world.owner]).await;
            }
            let everyone = [&new, &world.editor, &world.viewer];
            settle(&everyone).await;
            confirm(&new, &world, &[&world.editor, &world.viewer]).await;
            settle(&everyone).await;
            share(&new, &world, AFTER, "after").await;
            publish(&new, world.team, vec![query(SECOND, "Since", "select 2")]).await;
            settle(&[&world.owner]).await;

            assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
            let state = world.owner.key_state().await;
            let left_out = LockCause::LeftOutOfRotation;
            assert_eq!(state, KeyState::Locked { cause: left_out }, "{case}");
            assert_eq!(opened_password(&world.owner, &world, AFTER).await, None, "{case}");
            if sealed {
                assert_eq!(sql(&world.owner, world.team, SECOND), None, "{case}");
            }
        }
    }
}

async fn opened_password(device: &Device, world: &World, id: u128) -> Option<String> {
    let connection = Uuid::from_u128(id).hyphenated().to_string();
    let secrets = device.sync.team_connection_secrets(world.team, connection).await;
    secrets
        .unwrap_or_default()
        .first()
        .map(|secret| secret.value.expose_secret().to_owned())
}

// A second computer of the owner's, approved, with the owner's teammates settled.
async fn with_second(restored: bool) -> (World, SecretString, Device) {
    let (world, key) = owned(true).await;
    settle(&[&world.owner, &world.editor, &world.viewer]).await;
    let second = Device::with_team_library(&world.server, world.owner.account, "dev_kept", world.dir.path()).await;
    second.pass().await;
    let request = second.keys.request_approval().await.unwrap();
    approve(&second, &world.owner, request).await;
    if restored {
        let backup = world.server.backup();
        world.server.restore(&backup);
        settle(&[&world.owner, &second]).await;
    }
    (world, key, second)
}

async fn key_device(device: &Device) -> KeyDeviceId {
    device.keys.device_keys().await.unwrap().current.unwrap().key_device
}

// Changes the account's keys on the owner's computer, keeping the key devices named.
async fn change_keys(world: &World, key: &SecretString, keep: Vec<KeyDeviceId>) {
    let owner = &world.owner.keys;
    let review = owner.begin_removal(key.clone(), Vec::new()).await.unwrap();
    owner.finish_removal(review.review, keep, Vec::new()).await.unwrap();
    settle(&[&world.owner]).await;
}

async fn approved_at(device: &Device, av: u32, case: &str) {
    let state = device.key_state().await;
    assert!(
        matches!(state, KeyState::Approved { av: at, .. } if at == v(av)),
        "{case}: {state:?}"
    );
}

// A computer the person keeps follows two changes it was off for, whether a restore or two removals made them.
#[tokio::test]
async fn a_kept_computer_that_was_off_follows_two_changes() {
    for restored in [false, true] {
        let case = format!("restored {restored}");
        let (world, key, kept) = with_second(restored).await;
        let keep = key_device(&kept).await;
        for _ in 0..if restored { 1 } else { 2 } {
            change_keys(&world, &key, vec![keep]).await;
        }
        assert_eq!(certificates(&world, world.owner.account), [1, 2, 3], "{case}");
        let everyone = [&world.owner, &kept, &world.editor, &world.viewer];
        settle(&everyone).await;
        approved_at(&kept, 3, &case).await;
        all_read(&world, &everyone, &case).await;
    }
}

#[tokio::test]
async fn a_computer_kept_once_and_then_left_out_is_locked_and_opens_nothing_since() {
    let (world, key, second) = with_second(false).await;
    change_keys(&world, &key, vec![key_device(&second).await]).await;
    change_keys(&world, &key, Vec::new()).await;
    assert_eq!(certificates(&world, world.owner.account), [1, 2, 3]);
    let everyone = [&world.owner, &world.editor, &world.viewer];
    settle(&everyone).await;
    share(&world.owner, &world, AFTER, "after").await;
    publish(&world.owner, world.team, vec![query(SECOND, "Since", "select 2")]).await;
    settle(&[&second]).await;

    let cause = LockCause::LeftOutOfRotation;
    assert_eq!(second.key_state().await, KeyState::Locked { cause });
    assert_eq!(opened_password(&second, &world, AFTER).await, None);
    assert_eq!(sql(&second, world.team, SECOND), None);
}

// What an earlier build saved: every personal key object the server serves is held and its page is read, and the
// account was never followed past where it stood.
async fn saved_by_an_earlier_build(device: &Device, world: &World) {
    let served: HashSet<String> = world
        .server
        .records(ScopeOwner::Personal(world.owner.account))
        .into_iter()
        .filter(|record| record.kind.is_key() && record.deleted.is_none())
        .map(|record| record.record_id)
        .collect();
    let mut from = world.owner.state.begin().await.unwrap();
    let mut into = device.state.begin().await.unwrap();
    for row in from.scan(&RowRange::Table(Table::KeyObjects)).await.unwrap() {
        if let Row::KeyObject(object) = &row
            && object.scope == ScopeName::Personal
            && object.applied
            && served.contains(&object.record_id)
        {
            into.put(row).await.unwrap();
        }
    }
    let read = from.get(&RowKey::Scope(ScopeName::Personal)).await.unwrap().unwrap();
    drop(from);
    into.put(read).await.unwrap();
    into.commit().await.unwrap();
}

#[tokio::test]
async fn a_computer_an_earlier_build_left_behind_catches_up_after_the_update() {
    for restored in [false, true] {
        for kept in [false, true] {
            let case = format!("restored {restored}, kept {kept}");
            let (world, key, second) = with_second(restored).await;
            second.pass().await;
            let before = second.key_state().await;
            let keep = if kept {
                vec![key_device(&second).await]
            } else {
                Vec::new()
            };
            for _ in 0..if restored { 1 } else { 2 } {
                change_keys(&world, &key, keep.clone()).await;
            }
            settle(&[&world.owner, &world.editor, &world.viewer]).await;
            saved_by_an_earlier_build(&second, &world).await;
            settle(&[&second]).await;
            assert_eq!(second.key_state().await, before, "{case}");

            let second = second.restarted().await;
            settle(&[&second]).await;
            if kept {
                approved_at(&second, 3, &case).await;
                let everyone = [&world.owner, &second, &world.editor, &world.viewer];
                settle(&everyone).await;
                all_read(&world, &everyone, &case).await;
            } else {
                let cause = LockCause::LeftOutOfRotation;
                assert_eq!(second.key_state().await, KeyState::Locked { cause }, "{case}");
            }
        }
    }
}

async fn proposes_reset(device: &Device, world: &World, kind: ResetKind) -> (ResetId, SecretString) {
    let draft = device.keys.begin_reset(kind).await.unwrap();
    let key = SecretString::from(draft.text.expose_secret().to_owned());
    let proposed = device
        .keys
        .finish_reset_proposal(draft.draft, typed_back(&draft))
        .await
        .unwrap();
    world
        .server
        .advance_clock(proposed.held_until_us - proposed.taken_at_us);
    (proposed.reset, key)
}

async fn resets(device: &Device, world: &World, kind: ResetKind) -> SecretString {
    let (reset, key) = proposes_reset(device, world, kind).await;
    device.keys.activate_reset(reset).await.unwrap();
    device.approve().await;
    key
}

// The hint of each notice that this device's reset is done.
async fn asked_for_a_new_recovery_key(device: &Device) -> Vec<bool> {
    let notices = device.keys.notices().await.unwrap();
    notices
        .into_iter()
        .filter_map(|notice| match notice.kind {
            KeyNoticeKind::ResetEnded {
                state: ResetState::Active,
                replace_recovery_key,
                ..
            } => Some(replace_recovery_key),
            _ => None,
        })
        .collect()
}

// The device tells it from what it holds, whether the network goes right after the reset or its answer never comes and
// a later pass finishes it.
#[tokio::test]
async fn a_reset_says_whether_a_restore_came_before_it_with_no_network_and_from_a_later_pass() {
    for restored in [false, true] {
        for answered in [false, true] {
            let case = format!("restored {restored}, answered {answered}");
            let (world, _) = owned(true).await;
            let owner = &world.owner;
            settle(&[owner]).await;
            if restored {
                let backup = world.server.backup();
                world.server.restore(&backup);
                settle(&[owner]).await;
            }
            let (reset, _) = proposes_reset(owner, &world, ResetKind::KeepScopeKeys).await;
            if answered {
                let (reached, release) = owner.wire.hold_next_push();
                let meanwhile = async {
                    reached.notified().await;
                    owner.wire.set_offline(true);
                    release.notify_one();
                };
                let (done, ()) = tokio::join!(owner.keys.activate_reset(reset), meanwhile);
                assert_eq!(done.unwrap().teams_waiting.len(), 1, "{case}");
            } else {
                owner.wire.lose_next_answer();
                owner.keys.activate_reset(reset).await.unwrap_err();
                assert!(asked_for_a_new_recovery_key(owner).await.is_empty(), "{case}");
                settle(&[owner]).await;
            }

            assert_eq!(certificates(&world, owner.account), [1, 2], "{case}");
            assert_eq!(asked_for_a_new_recovery_key(owner).await, [restored], "{case}");
        }
    }
}

// A reset has one `av`, which the owner may follow under the keys the server lost. The reset says so, and a new recovery
// key makes the person one the owner can confirm.
#[tokio::test]
async fn a_reset_after_a_restore_asks_for_a_new_recovery_key() {
    for restored in [false, true] {
        let case = format!("restored {restored}");
        let (world, _) = owned(true).await;
        let member = new_account();
        world.server.set_role(world.team, member, Some(Role::Editor));
        let old = Device::with_team_library(&world.server, member, "dev_old", world.dir.path()).await;
        let member_key = old.genesis().await;
        settle(&[&old, &world.owner]).await;
        confirm(&world.owner, &world, &[&old]).await;
        settle(&[&old, &world.owner, &world.editor, &world.viewer]).await;
        if restored {
            let backup = world.server.backup();
            let lost = recovered_on(&world, member, member_key, "dev_lost").await;
            // The backup goes in before that computer's rotation of the team got through.
            world.server.set_rotation_due(world.team, false);
            settle(&[&lost, &world.owner]).await;
            world.server.restore(&backup);
            settle(&[&world.owner]).await;
        }
        settle(&[&old]).await;

        let key = resets(&old, &world, ResetKind::KeepScopeKeys).await;
        assert_eq!(asked_for_a_new_recovery_key(&old).await, [restored], "{case}");
        let everyone = [&world.owner, &old, &world.editor, &world.viewer];
        settle(&everyone).await;
        if restored {
            old.replace(key).await;
            settle(&everyone).await;
        }
        for device in [&world.owner, &world.editor, &world.viewer] {
            let change = device.keys.key_change(member).await.unwrap().unwrap();
            let compared =
                device
                    .keys
                    .accept_key_change(member, change.offered_ik, Acceptance::Compared, ShownAs::default());
            compared.await.unwrap();
        }
        confirm(&world.owner, &world, &[&old]).await;
        settle(&everyone).await;
        all_read(&world, &everyone, &case).await;
    }
}

// Someone who joins after a teammate's reset meets them at the keys they have now, and still trusts the team versions
// they signed before it. Whoever knew them is asked to compare, as after any reset.
#[tokio::test]
async fn a_reset_from_before_two_people_met_asks_for_no_comparison() {
    for kind in [ResetKind::KeepScopeKeys, ResetKind::StartEmpty] {
        let case = format!("{kind:?}");
        let (world, _) = owned(true).await;
        let owner = &world.owner;
        settle(&[owner, &world.editor, &world.viewer]).await;
        // Starting empty is for a computer that waits for approval.
        let waiting =
            Device::with_team_library(&world.server, world.editor.account, "dev_waiting", world.dir.path()).await;
        waiting.pass().await;
        let editor = match kind {
            ResetKind::KeepScopeKeys => &world.editor,
            ResetKind::StartEmpty => &waiting,
        };
        resets(editor, &world, kind).await;
        settle(&[owner, editor, &world.viewer]).await;
        let change = owner.keys.key_change(editor.account).await.unwrap().unwrap();
        let compared = owner.keys.accept_key_change(
            editor.account,
            change.offered_ik,
            Acceptance::Compared,
            ShownAs::default(),
        );
        compared.await.unwrap();
        confirm(owner, &world, &[editor]).await;
        settle(&[owner, editor]).await;

        let member = new_account();
        world.server.set_role(world.team, member, Some(Role::Editor));
        let new = Device::with_team_library(&world.server, member, "dev_later", world.dir.path()).await;
        new.genesis().await;
        settle(&[&new, owner]).await;
        confirm(owner, &world, &[&new]).await;
        settle(&[&new, owner, editor]).await;

        assert!(new.keys.key_change(editor.account).await.unwrap().is_none(), "{case}");
        assert_eq!(
            status(&new, &world, editor.account).await,
            MemberKeyStatus::Holder,
            "{case}"
        );
        assert!(
            world.viewer.keys.key_change(editor.account).await.unwrap().is_some(),
            "{case}"
        );
        assert!(keys(&new, &world).await.holder, "{case}");
    }
}

// The activation removes every other row of the account, so a computer that was off for a key change before it is told so
// whatever it can still read of that change.
#[tokio::test]
async fn a_computer_off_through_a_key_change_and_a_reset_is_told_it_was_removed() {
    let (world, key, second) = with_second(false).await;
    change_keys(&world, &key, vec![key_device(&second).await]).await;
    let new = Device::with_team_library(&world.server, world.owner.account, "dev_new", world.dir.path()).await;
    new.pass().await;
    resets(&new, &world, ResetKind::StartEmpty).await;

    let refused = second.try_pass().await.err();
    assert_eq!(refused, Some(SyncError::Transport(TransportError::DeviceRemoved)));
}
