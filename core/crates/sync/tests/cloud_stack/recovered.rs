// The owner who made the team's key and confirmed everyone uses the recovery key, with no restore in it. Teammates read on
// all the while. The owner's new computer changes the team's key, and sends anything sealed with it, only once the owner
// confirmed each of them there again.

use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamPublish};
use uuid::Uuid;

use crate::computer::Computer;
use crate::rehearsal::Rehearsal;
use crate::restored::small_library;
use crate::restored_approvals::{another, encrypted};
use crate::stack::{StoredRecord, stored};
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
            .confirm_member(team.team, teammate.account_id())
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

async fn all_of_it_is_there(team: &Rehearsal, reads: &[&Computer]) {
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

async fn shares_passwords(team: &mut Rehearsal) -> Uuid {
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
async fn everyone_is_confirmed_again(team: &Rehearsal, new: &Computer, with_one: impl AsyncFn()) {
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

async fn holds(team: &Rehearsal, computers: &[&Computer], version: u32) {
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
