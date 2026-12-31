// A computer of the owner's that was off while the account's keys changed twice. The server deletes the recovery blob of the
// first change once the second applies, so this one never reads it.

use tablepro_sync::api::key_flows::{AccountFlows, KeyState, LockCause};

use crate::recovered::{all_of_it_is_there, everyone_is_confirmed_again, holds, saves, shares_passwords};
use crate::restored_approvals::{another, encrypted};
use crate::team::{settle, version, went_up};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn one_left_out_twice_asks_to_be_approved_again() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let first = another(&team, "First").await;
    first.recover(&team.ana).await;
    // Its pass gives the team's key to Ana's new account keys, which the second recovery reads it with.
    settle(&[&first]).await;
    let second = another(&team, "Second").await;
    second.recover(&first).await;
    drop(first);

    settle(&[&team.ana, &second]).await;
    let state = team.ana.keys().key_state().await.expect("a key state");
    let left_out = KeyState::Locked {
        cause: LockCause::LeftOutOfRotation,
    };
    assert_eq!(state, left_out);

    Box::pin(everyone_is_confirmed_again(&team, &second, async || {})).await;
    team.ana.approved_by(&second).await;
    let everyone = [&team.ana, &second, &team.ben, &team.chi];
    Box::pin(all_of_it_is_there(&team, &everyone)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn one_kept_twice_takes_the_new_keys() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let kept = another(&team, "Kept").await;
    kept.approved_by(&team.ana).await;
    let everyone = [&kept, &team.ana, &team.ben, &team.chi];
    settle(&everyone).await;
    let before = team.version().await;

    let on = [&team.ana, &team.ben, &team.chi];
    for _ in 0..2 {
        team.ana.replaces_recovery_key(&[&kept]).await;
        settle(&on).await;
    }
    let edit = team.library.change_query(team.library.queries[0].id);
    went_up(&saves(&team.ana, &team, edit).await);
    let after = team.version().await;
    assert!(after > before, "the team's key never changed");
    assert_eq!(version(&kept, team.team).await, before, "the computer was not off");

    settle(&[&kept]).await;
    let state = |state: KeyState| match state {
        KeyState::Approved { av, .. } => av.get(),
        state => panic!("not approved: {state:?}"),
    };
    let own = state(team.ana.keys().key_state().await.expect("a key state"));
    assert_eq!(own, 3, "two changes");
    assert_eq!(state(kept.keys().key_state().await.expect("a key state")), own);
    holds(&team, &everyone, after).await;
    Box::pin(all_of_it_is_there(&team, &everyone)).await;

    let edit = team.library.change_query(team.library.queries[1].id);
    went_up(&saves(&kept, &team, edit).await);
    Box::pin(all_of_it_is_there(&team, &[&kept, &team.ana, &team.ben, &team.chi])).await;
}
