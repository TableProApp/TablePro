// The owner who made the team's key and confirmed everyone uses the recovery key, with no restore in it. Teammates read on
// all the while. The owner's new computer changes the team's key, and sends anything sealed with it, only once the owner
// confirmed each of them there again.

use std::collections::BTreeSet;

use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::key_flows::{ShownAs, TeamFlows};
use tablepro_sync::api::state::KeyVersionState;
use tablepro_sync::api::team_library::{TeamConnection, TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery};
use uuid::Uuid;

use crate::computer::Computer;
use crate::rehearsal::Rehearsal;
use crate::restored::small_library;
use crate::restored_approvals::{another, encrypted};
use crate::stack::{Backup, StoredRecord, kill_server, stored, stored_of};
use crate::team::{Step, check, check_unencrypted, keys, settle, shows, version, went_up};
use crate::wire::{Call, Fault};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn teammates_read_an_encrypted_library_on() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    let step = Step {
        name: "nobody confirmed again",
        reads: &[&team.ben, &team.chi],
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;

    let before = team.library.clone();
    let on_the_server = library_rows(&team).await;
    let edit = team.library.change_query(team.library.queries[0].id);
    let saved = new
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit kept");
    assert!(saved.unsent > 0, "{saved:?}");
    settle(&[&new, &team.ben, &team.chi]).await;
    assert_eq!(library_rows(&team).await, on_the_server, "nobody confirmed again");

    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        assert_eq!(library_rows(&team).await, on_the_server, "one confirmed again");
        shows("one confirmed again", team.team, &before, &[&team.ben, &team.chi]).await;
    }))
    .await;
    Box::pin(all_of_it_is_there(&team, &[&new, &team.ben, &team.chi])).await;
}

// What the computer Ana had before accepted there can include someone the lost one confirmed, so it rotates for nobody's
// word but Ana's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn the_old_computer_approved_meanwhile_rotates_by_hand() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    Box::pin(the_old_computer_confirms_nobody(&team, &new, before)).await;
    let everyone = [&team.ana, &new, &team.ben, &team.chi];
    team.ana
        .keys()
        .rotate_team(team.team, Vec::new())
        .await
        .expect("the rotation by hand");
    settle(&everyone).await;
    holds(&team, &everyone, before + 1).await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn the_old_computer_approved_meanwhile_follows_the_new_one() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    Box::pin(the_old_computer_confirms_nobody(&team, &new, before)).await;
    let everyone = [&team.ana, &new, &team.ben, &team.chi];
    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        Box::pin(nothing_is_lost(&team, "one confirmed again", &everyone, before)).await;
    }))
    .await;
    settle(&everyone).await;
    holds(&team, &everyone, before + 1).await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

async fn the_old_computer_confirms_nobody(team: &Rehearsal, new: &Computer, before: u32) {
    let everyone = [&team.ana, new, &team.ben, &team.chi];
    team.ana.approved_by(new).await;
    Box::pin(nothing_is_lost(team, "approved meanwhile", &everyone, before)).await;
    let on_the_server = stored(team.team).await;
    for teammate in [&team.ben, &team.chi] {
        let refused = team
            .ana
            .keys()
            .confirm_member(team.team, teammate.account_id(), ShownAs::default())
            .await
            .expect_err("a confirmation that would change nothing");
        assert_eq!(refused.code(), "sync.team_key_change_first", "{refused:?}");
    }
    assert_eq!(stored(team.team).await, on_the_server, "both refused");
    Box::pin(nothing_is_lost(team, "both refused", &everyone, before)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn another_computer_approved_meanwhile_takes_the_confirmations() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    let other = another(&team, "Other").await;
    Box::pin(approved_meanwhile(&team, &new, &other)).await;
}

async fn approved_meanwhile(team: &Rehearsal, new: &Computer, approved: &Computer) {
    let before = version(new, team.team).await;
    approved.approved_by(new).await;
    let everyone = [approved, new, &team.ben, &team.chi];
    Box::pin(nothing_is_lost(team, "approved meanwhile", &everyone, before)).await;
    // No other computer can send the rotation the last confirmation starts, so a later pass of this one does.
    Box::pin(everyone_is_confirmed_again(team, approved, async || {
        Box::pin(nothing_is_lost(team, "one confirmed again", &everyone, before)).await;
        approved.wire().arm(Call::Rotation, Fault::Cut);
    }))
    .await;
    assert!(!approved.wire().is_armed(), "the rotation was never cut");
    Box::pin(all_of_it_is_there(team, &everyone)).await;
}

// The computer Ana recovered on is gone too, before anyone was confirmed there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_second_recovery_meanwhile_takes_the_confirmations() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let first = Box::pin(the_owner_recovers(&team)).await;
    let second = another(&team, "Second").await;
    second.recover(&first).await;
    drop(first);
    let everyone = [&second, &team.ben, &team.chi];
    Box::pin(nothing_is_lost(&team, "recovered twice", &everyone, before)).await;
    Box::pin(everyone_is_confirmed_again(&team, &second, async || {
        Box::pin(nothing_is_lost(&team, "one confirmed again", &everyone, before)).await;
    }))
    .await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

// The server goes back to before the recovery, and to before an edit of Ben's, while the team waits for Ana.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_restore_during_the_wait_loses_nothing() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let new = another(&team, "New").await;
    let backup = Backup::taken().await;
    let edit = team.library.change_query(team.library.queries[0].id);
    let saved = team
        .ben
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("Ben's edit");
    went_up(&saved);
    new.recover(&team.ana).await;
    let everyone = [&new, &team.ben, &team.chi];
    Box::pin(nothing_is_lost(&team, "the owner recovered", &everyone, before)).await;
    let made = key_rows(&team).await;

    let down = kill_server().await;
    down.restore(&backup).await;
    down.start().await;
    let left = key_rows(&team).await;
    for scope in ["team", "account"] {
        let gone = made.difference(&left).filter(|row| row.0 == scope).count();
        assert!(gone > 0, "the backup already had the recovery's {scope} keys");
    }
    for _ in 0..3 {
        for computer in everyone {
            computer.pass().await;
            computer.approve_all().await;
            shows("right after the restore", team.team, &team.library, &everyone).await;
        }
    }
    Box::pin(nothing_is_lost(&team, "restored", &everyone, before)).await;
    let back = key_rows(&team).await;
    let missing: Vec<_> = made.difference(&back).collect();
    assert!(missing.is_empty(), "not put back: {missing:?}");

    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        Box::pin(nothing_is_lost(&team, "one confirmed again", &everyone, before)).await;
    }))
    .await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_recovery_right_after_a_restore_loses_nothing() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let backup = Backup::taken().await;
    let down = kill_server().await;
    down.restore(&backup).await;
    down.start().await;
    // No other computer heard of the restore yet.
    let new = Box::pin(the_owner_recovers(&team)).await;
    let everyone = [&new, &team.ben, &team.chi];
    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        Box::pin(nothing_is_lost(&team, "one confirmed again", &everyone, before)).await;
    }))
    .await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

// The backup is older than Ana's sign-in on the new computer too, so they sign in there again and use the recovery key a
// second time. Ben and Chi saw the account keys the first time made, which the server lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_restore_that_undoes_the_sign_in_loses_nothing() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let backup = Backup::taken().await;
    let mut new = Box::pin(the_owner_recovers(&team)).await;
    let without = team.library.clone();
    let edit = team.library.change_query(team.library.queries[0].id);
    let saved = saves(&new, &team, edit).await;
    assert_eq!(saved.unsent, 1, "{saved:?}");

    let down = kill_server().await;
    down.restore(&backup).await;
    down.start().await;
    settle(&[&team.ben, &team.chi]).await;
    let teammates = [&team.ben, &team.chi];
    shows("restored", team.team, &without, &teammates).await;
    shows("restored", team.team, &team.library, &[&new]).await;
    new.sign_in_again().await;
    new.recover(&team.ana).await;
    let everyone = [&new, &team.ben, &team.chi];
    let nothing_changed = async |name: &str| {
        settle(&everyone).await;
        holds(&team, &everyone, before).await;
        shows(name, team.team, &team.library, &[&new]).await;
        shows(name, team.team, &without, &teammates).await;
    };
    Box::pin(nothing_changed("recovered again")).await;

    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        Box::pin(nothing_changed("one confirmed again")).await;
    }))
    .await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;

    // Items nobody wrote since the backup.
    let edit = team.library.change_query(team.library.queries[1].id);
    went_up(&saves(&team.ben, &team, edit).await);
    let edit = team.library.change_query(team.library.queries[2].id);
    went_up(&saves(&team.chi, &team, edit).await);
    Box::pin(all_of_it_is_there(&team, &[&new, &team.ben, &team.chi])).await;
}

// A backup that loses two key changes goes back further than the second change after it can cover (ADR 0051, Restore):
// Ben and Chi stop. A new recovery key brings them back, and what was sealed before comes back as Ana saves it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_restore_that_undoes_two_key_changes_needs_a_new_recovery_key() {
    let mut team = Box::pin(encrypted()).await;
    let billing = Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let backup = Backup::taken().await;
    let first = Box::pin(the_owner_recovers(&team)).await;
    let mut new = another(&team, "Second").await;
    new.recover(&first).await;
    drop(first);
    Box::pin(nothing_is_lost(
        &team,
        "recovered twice",
        &[&new, &team.ben, &team.chi],
        before,
    ))
    .await;

    let down = kill_server().await;
    down.restore(&backup).await;
    down.start().await;
    let teammates = [&team.ben, &team.chi];
    settle(&teammates).await;
    new.sign_in_again().await;
    new.recover(&team.ana).await;
    let everyone = [&new, &team.ben, &team.chi];
    settle(&everyone).await;
    for teammate in teammates {
        let confirmed = new
            .keys()
            .confirm_member(team.team, teammate.account_id(), ShownAs::default())
            .await;
        confirmed.expect("the member confirmed");
    }
    settle(&everyone).await;
    for teammate in teammates {
        let held = keys(teammate, team.team).await;
        assert!(!held.holder && held.state == KeyVersionState::Stopped, "{held:?}");
    }
    shows("stopped", team.team, &team.library, &everyone).await;
    let [orders, signups, refunds] = [0, 1, 2].map(|n| team.library.queries[n].id);
    let edit = team.library.change_query(refunds);
    let saved = saves(&team.chi, &team, edit).await;
    assert_eq!(
        (saved.unsent, saved.problem.as_deref()),
        (1, Some("sync.team_library.key_stopped"))
    );

    new.replaces_recovery_key(&[]).await;
    settle(&everyone).await;
    let after = version(&new, team.team).await;
    holds(&team, &everyone, after).await;
    shows("a new recovery key", team.team, &team.library, &[&new]).await;

    let bens = team.library.variant(signups);
    let saved = saves(&team.ben, &team, bens).await;
    assert_eq!(
        (saved.unsent, saved.problem.as_deref()),
        (1, Some("sync.team_library.item_unreadable")),
        "{saved:?}"
    );
    for query in [orders, signups] {
        let edit = team.library.change_query(query);
        went_up(&saves(&new, &team, edit).await);
    }
    let changed = team.library.change_secrets(billing);
    went_up(&publishes(&new, &team, vec![changed]).await);
    settle(&everyone).await;
    shows("saved again", team.team, &team.library, &[&new, &team.chi]).await;

    let mut asked = team.ben.sync().conflicts().await.expect("the conflicts");
    assert_eq!(asked.len(), 1, "{asked:?}");
    let asked = asked.remove(0);
    assert_eq!(asked.key.record_id, signups.hyphenated().to_string());
    team.ben
        .sync()
        .resolve_conflict(asked.key, asked.digest, ConflictChoice::KeepTheirs)
        .await
        .expect("Ana's kept");
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

pub async fn saves(computer: &Computer, team: &Rehearsal, edit: TeamEdit<TeamQuery>) -> TeamPublish {
    computer
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit")
}

// The key objects the server holds for the team and for Ana's account.
async fn key_rows(team: &Rehearsal) -> BTreeSet<(&'static str, String, String)> {
    let mut rows = BTreeSet::new();
    let account = stored_of(&team.ana.user).await;
    for (scope, records) in [("team", stored(team.team).await), ("account", account)] {
        let keys = records
            .into_iter()
            .filter(|row| row.kind.starts_with("key.") && !row.deleted);
        rows.extend(keys.map(|row| (scope, row.kind, row.record_id)));
    }
    rows
}

pub async fn all_of_it_is_there(team: &Rehearsal, reads: &[&Computer]) {
    let step = Step {
        name: "everyone confirmed again",
        reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
}

// Where only the passwords are sealed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn teammates_read_shared_passwords_on() {
    let mut team = Box::pin(Rehearsal::started(small_library())).await;
    team.confirm(&team.chi).await;
    let billing = Box::pin(shares_passwords(&mut team)).await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    let reads = [&new, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "nobody confirmed again", &reads).await;

    // Nothing of it is sealed.
    let id = team.library.add_connection("Without a password");
    let published = publishes(&new, &team, vec![team.library.connection(id).saved()]).await;
    went_up(&published);
    check_unencrypted(team.team, &team.library, "a connection without a password", &reads).await;

    let before = team.library.clone();
    let on_the_server = library_rows(&team).await;
    let changed = team.library.change_secrets(billing);
    let id = team.library.add_connection_with_secrets("With a password");
    let added = team.library.connection(id).saved();
    // Each waits whole: no copy of it goes up without its password.
    let published = publishes(&new, &team, vec![changed, added]).await;
    // Three new passwords of the first, and the second with its three.
    assert_eq!(
        (published.edits, published.unsent, published.problem.as_deref()),
        (7, 7, Some("sync.team_library.rotation_due")),
        "{published:?}"
    );
    settle(&reads).await;
    assert_eq!(library_rows(&team).await, on_the_server, "nobody confirmed again");

    Box::pin(everyone_is_confirmed_again(&team, &new, async || {
        assert_eq!(library_rows(&team).await, on_the_server, "one confirmed again");
        shows("one confirmed again", team.team, &before, &[&team.ben, &team.chi]).await;
    }))
    .await;
    check_unencrypted(team.team, &team.library, "everyone confirmed again", &reads).await;
}

pub async fn shares_passwords(team: &mut Rehearsal) -> Uuid {
    let id = team.library.add_connection_with_secrets("Billing");
    let published = publishes(&team.ana, team, vec![team.library.connection(id).saved()]).await;
    went_up(&published);
    settle(&[&team.ana, &team.ben, &team.chi]).await;
    id
}

async fn publishes(computer: &Computer, team: &Rehearsal, connections: Vec<TeamConnection>) -> TeamPublish {
    computer
        .sync()
        .publish_team_connections(team.team, connections)
        .await
        .expect("a publish")
}

async fn the_owner_recovers(team: &Rehearsal) -> Computer {
    let before = team.version().await;
    let new = another(team, "New").await;
    new.recover(&team.ana).await;
    let everyone = [&new, &team.ben, &team.chi];
    Box::pin(nothing_is_lost(team, "the owner recovered", &everyone, before)).await;
    new
}

async fn nothing_is_lost(team: &Rehearsal, name: &str, computers: &[&Computer], version: u32) {
    settle(computers).await;
    holds(team, computers, version).await;
    shows(name, team.team, &team.library, computers).await;
}

// `with_one` runs after Ben and before Chi, when nothing may have changed yet.
pub async fn everyone_is_confirmed_again(team: &Rehearsal, new: &Computer, with_one: impl AsyncFn()) {
    let everyone = [new, &team.ben, &team.chi];
    let before = version(new, team.team).await;
    team.confirm_on(new, &team.ben).await;
    settle(&everyone).await;
    holds(team, &everyone, before).await;
    with_one().await;
    team.confirm_on(new, &team.chi).await;
    settle(&everyone).await;
    holds(team, &everyone, before + 1).await;
}

pub async fn holds(team: &Rehearsal, computers: &[&Computer], version: u32) {
    for computer in computers {
        let held = keys(computer, team.team).await;
        let at = held.version.map(|held| held.get());
        assert!(
            held.holder && at == Some(version),
            "{} at {version}: {held:?}",
            computer.user.email
        );
    }
}

async fn library_rows(team: &Rehearsal) -> Vec<StoredRecord> {
    let mut rows = stored(team.team).await;
    rows.retain(|row| !row.kind.starts_with("key."));
    rows
}
