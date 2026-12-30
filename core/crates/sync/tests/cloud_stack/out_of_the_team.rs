// The owner recovers, and that computer is gone before a pass of it gave the team's key to the owner's new account keys. A
// second recovery then opens nothing of the team (ADR 0108), and there are two ways back in. A computer that is kept
// catches up by itself.

use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_library::TeamLibraryControl;
use tablepro_sync::api::transport::TransportError;

use crate::computer::Computer;
use crate::in_hand::named_in;
use crate::recovered::{all_of_it_is_there, everyone_is_confirmed_again, holds, saves, shares_passwords};
use crate::rehearsal::Rehearsal;
use crate::restored_approvals::{another, encrypted};
use crate::stack::{MemberChange, change_member, stored};
use crate::team::{contents, keys, settle, went_up};
use crate::wire::{Call, Fault};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_member_made_admin_lets_the_owner_back_in() {
    let (mut team, new, before) = Box::pin(the_owner_is_out()).await;
    change_member(&new.browser, team.team, &team.ben.user, MemberChange::Role("admin")).await;
    Box::pin(the_owner_is_back(&mut team, &new, before)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_new_recovery_key_lets_the_owner_back_in() {
    let (mut team, new, before) = Box::pin(the_owner_is_out()).await;
    new.replaces_recovery_key(&[]).await;
    Box::pin(the_owner_is_back(&mut team, &new, before)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_first_pass_that_fails_is_made_good_by_a_later_one() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let mut new = another(&team, "New").await;
    new.recover(&team.ana).await;
    for _ in 0..2 {
        new.wire().set_offline(true);
        let failed = new.try_pass().await.expect_err("a pass with no network");
        assert!(
            matches!(failed, SyncError::Transport(TransportError::Network { .. })),
            "{failed:?}"
        );
        new.crash_and_start(&team.stack).await;
    }
    new.wire().arm(Call::Other, Fault::Cut);
    let failed = new.try_pass().await.expect_err("a pass cut off");
    assert!(Fault::Cut.caused(&failed), "{failed:?}");
    settle(&[&team.ben, &team.chi]).await;
    assert!(!keys(&new, team.team).await.holder, "nothing got through yet");
    let version = team.version().await;
    let named = async || named_in(&stored(team.team).await, new.account_id(), None);
    assert_eq!(named().await, [version], "nothing got through yet");

    new.pass().await;
    assert!(keys(&new, team.team).await.holder, "the first pass that got through");
    // One for the account keys from before, one for the new ones, which a computer that comes next opens it with.
    assert_eq!(named().await, [version, version], "the first pass that got through");
    let everyone = [&new, &team.ben, &team.chi];
    settle(&everyone).await;
    Box::pin(everyone_is_confirmed_again(&team, &new, async || {})).await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

// With an edit of Ben's and one of Chi's waiting, and the version of the team's key.
async fn the_owner_is_out() -> (Rehearsal, Computer, u32) {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let before = team.version().await;
    let first = another(&team, "First").await;
    first.recover(&team.ana).await;
    let new = another(&team, "Second").await;
    new.recover(&first).await;
    drop(first);
    let everyone = [&new, &team.ben, &team.chi];
    settle(&everyone).await;
    assert!(!keys(&new, team.team).await.holder);
    assert!(contents(&new, team.team).await.is_empty(), "Ana reads the library");

    let teammates = [&team.ben, &team.chi];
    let refused = new
        .keys()
        .restart_team(team.team, teammates.map(Computer::account_id).to_vec())
        .await
        .expect_err("a restart while others hold the key");
    assert_eq!(refused.code(), "sync.not_allowed", "{refused:?}");
    for (teammate, n) in [(&team.ben, 1), (&team.chi, 2)] {
        let edit = team.library.change_query(team.library.queries[n].id);
        let saved = saves(teammate, &team, edit).await;
        assert_eq!(
            (saved.unsent, saved.problem.as_deref()),
            (1, Some("sync.team_library.rotation_due")),
            "{saved:?}"
        );
    }
    settle(&everyone).await;
    holds(&team, &teammates, before).await;
    assert!(!keys(&new, team.team).await.holder, "nobody let Ana in yet");
    (team, new, before)
}

// Nobody confirms anyone.
async fn the_owner_is_back(team: &mut Rehearsal, new: &Computer, before: u32) {
    settle(&[&team.ben, new, &team.chi]).await;
    settle(&[&team.ben, new, &team.chi]).await;
    holds(team, &[new, &team.ben, &team.chi], before + 1).await;
    for teammate in [&team.ben, &team.chi] {
        let unsent = teammate.sync().unsent_team_edits().await.expect("the unsent edits");
        assert!(unsent.is_empty(), "{unsent:?}");
    }
    Box::pin(all_of_it_is_there(team, &[new, &team.ben, &team.chi])).await;
    let edit = team.library.change_query(team.library.queries[0].id);
    went_up(&saves(new, team, edit).await);
    Box::pin(all_of_it_is_there(team, &[new, &team.ben, &team.chi])).await;
}
