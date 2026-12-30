// The owner who made the team's key and confirmed everyone uses the recovery key, with no restore in it. Teammates see no
// change (0056, D7).

use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::rehearsal::Rehearsal;
use crate::restored::small_library;
use crate::restored_approvals::{another, encrypted};
use crate::team::{Step, check, check_unencrypted, keys, settle, went_up};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn teammates_read_an_encrypted_library_on() {
    let mut team = Box::pin(encrypted()).await;
    Box::pin(shares_passwords(&mut team)).await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    let step = Step {
        name: "the owner recovered",
        reads: &[&new, &team.ben, &team.chi],
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
}

// Where only the passwords are sealed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn teammates_read_shared_passwords_on() {
    let team = Box::pin(only_passwords()).await;
    let new = Box::pin(the_owner_recovers(&team)).await;
    let reads = [&new, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "the owner recovered", &reads).await;
}

pub async fn only_passwords() -> Rehearsal {
    let mut team = Box::pin(Rehearsal::started(small_library())).await;
    team.confirm(&team.chi).await;
    Box::pin(shares_passwords(&mut team)).await;
    let reads = [&team.ana, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "passwords shared", &reads).await;
    team
}

pub async fn shares_passwords(team: &mut Rehearsal) {
    let id = team.library.add_connection_with_secrets("Billing");
    let connection = team.library.connection(id).saved();
    let published = team
        .ana
        .sync()
        .publish_team_connections(team.team, vec![connection])
        .await
        .expect("a publish");
    went_up(&published);
    settle(&[&team.ana, &team.ben, &team.chi]).await;
}

async fn the_owner_recovers(team: &Rehearsal) -> Computer {
    let new = another(team, "New").await;
    new.recover(&team.ana).await;
    settle(&[&new, &team.ben, &team.chi]).await;
    for teammate in [&team.ben, &team.chi] {
        let held = keys(teammate, team.team).await;
        assert!(held.holder, "{}: {held:?}", teammate.user.email);
    }
    new
}
