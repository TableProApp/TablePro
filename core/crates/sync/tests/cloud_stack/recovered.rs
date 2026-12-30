// The owner who made the team's key and confirmed everyone uses the recovery key, with no restore in it. Teammates see no
// change (0056, D7).

use crate::restored_approvals::{another, encrypted};
use crate::team::{Step, check, keys, settle};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn teammates_read_on_after_the_owner_recovers() {
    let team = Box::pin(encrypted()).await;
    let new = another(&team, "New").await;
    new.recover(&team.ana).await;
    let reads = [&new, &team.ben, &team.chi];
    settle(&reads).await;
    for teammate in [&team.ben, &team.chi] {
        let held = keys(teammate, team.team).await;
        assert!(held.holder, "{}: {held:?}", teammate.user.email);
    }
    let step = Step {
        name: "the owner recovered",
        reads: &reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
}
