// Computers of Ana's whose approval a restore undid, or that were still waiting for one. Each gets in again, by asking or
// with the recovery key, and nothing written on it is lost.

use tablepro_sync::api::key_flows::ApprovalFlows;
use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::rehearsal::Rehearsal;
use crate::restored::small_library;
use crate::stack::{Backup, StoredRecord, in_the_database, kill_server, stored, stored_of};
use crate::team::{Step, check, convert_to_the_end, settle};

enum Way {
    Asks,
    Recovers,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_computer_approved_after_the_backup_asks_again() {
    Box::pin(approved_after_the_backup(Way::Asks)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_computer_approved_after_the_backup_recovers() {
    Box::pin(approved_after_the_backup(Way::Recovers)).await;
}

async fn approved_after_the_backup(way: Way) {
    let (team, second) = Box::pin(lost_its_approval()).await;
    match way {
        Way::Asks => {
            second.approved_by(&team.ana).await;
            reads(&team, "approved again", &[&second, &team.ana, &team.ben, &team.chi]).await;
        }
        Way::Recovers => recovers(&team, &second, "recovered").await,
    }
}

// The app starts again and the person works before its first pass, which alone can tell it that the approval is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_restart_after_the_approval_was_lost_sends_nothing() {
    let (mut team, mut second) = Box::pin(lost_its_approval()).await;
    let before = on_the_server(&team).await;
    second.crash_and_start(&team.stack).await;
    let edit = team.library.change_query(team.library.queries[1].id);
    let saved = second
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit kept");
    assert!(saved.unsent > 0, "{saved:?}");
    assert_eq!(on_the_server(&team).await, before, "an edit");

    second.crash_and_start(&team.stack).await;
    let id = team.library.add_connection_with_secrets("Before the first pass");
    let connection = team.library.connection(id).saved();
    let published = second
        .sync()
        .publish_team_connections(team.team, vec![connection])
        .await
        .expect("a connection kept");
    assert!(published.unsent > 0, "{published:?}");
    assert_eq!(on_the_server(&team).await, before, "a connection");

    second.crash_and_start(&team.stack).await;
    second.pass().await;
    assert!(!second.is_approved().await, "the first pass left it approved");
    assert_eq!(on_the_server(&team).await, before, "the first pass");

    second.approved_by(&team.ana).await;
    reads(
        &team,
        "approved after a restart",
        &[&second, &team.ana, &team.ben, &team.chi],
    )
    .await;
}

async fn on_the_server(team: &Rehearsal) -> [Vec<StoredRecord>; 2] {
    [stored(team.team).await, stored_of(&team.ana.user).await]
}

// Approved after the backup, with an edit made while the server was away.
async fn lost_its_approval() -> (Rehearsal, Computer) {
    let mut team = Box::pin(encrypted()).await;
    let second = another(&team, "Second").await;
    let backup = Backup::taken().await;
    second.approved_by(&team.ana).await;
    settle(&[&second]).await;
    let everyone = [&second, &team.ana, &team.ben, &team.chi];
    reads(&team, "approved after the backup", &everyone).await;

    let down = kill_server().await;
    let edit = team.library.change_query(team.library.queries[0].id);
    let saved = second
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit kept while the server is away");
    assert!(saved.unsent > 0, "{saved:?}");
    down.restore(&backup).await;
    down.start().await;
    settle(&[&team.ana, &team.ben, &team.chi, &second]).await;
    assert!(!second.is_approved().await, "the server knows of no approval");
    (team, second)
}

// One asked just before the restore and hears of both new epochs. The other was off all along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn computers_waiting_through_two_restores_get_in() {
    let team = Box::pin(encrypted()).await;
    let asks = another(&team, "Asks").await;
    let off = another(&team, "Off").await;
    let backup = Backup::taken().await;
    asks.keys().request_approval().await.expect("a request");
    settle(&[&team.ana, &asks]).await;
    for _ in 0..2 {
        let down = kill_server().await;
        down.restore(&backup).await;
        down.start().await;
        settle(&[&team.ana, &team.ben, &team.chi, &asks]).await;
    }
    asks.approved_by(&team.ana).await;
    let everyone = [&asks, &team.ana, &team.ben, &team.chi];
    reads(&team, "asked after two restores", &everyone).await;
    recovers(&team, &off, "recovered after two restores").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_backup_older_than_the_keys_read_takes_a_new_sign_in() {
    let (team, mut waiting, gone) = Box::pin(older_than_the_keys()).await;
    waiting.sign_out_and_in().await;
    waiting.pass().await;
    let refused = waiting.try_recover(&gone).await;
    assert_eq!(
        refused.expect_err("a recovery key made after the backup").code(),
        "sync.wrong_recovery_key"
    );
    // Ana's is the one from the time of the backup.
    recovers(&team, &waiting, "signed in again").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_backup_older_than_the_keys_read_takes_the_computer_that_has_them() {
    let (team, waiting, has_them) = Box::pin(older_than_the_keys()).await;
    settle(&[&has_them, &waiting]).await;
    for teammate in [&team.ben, &team.chi] {
        team.confirm_on(&has_them, teammate).await;
    }
    waiting.approved_by(&has_them).await;
    reads(&team, "the keys put back", &[&waiting, &has_them, &team.ben, &team.chi]).await;
}

// The first computer waits and read the account's new keys, which the second made after the backup with a new recovery
// key. Ana's own never heard of them.
async fn older_than_the_keys() -> (Rehearsal, Computer, Computer) {
    let team = Box::pin(encrypted()).await;
    let waiting = another(&team, "Waiting").await;
    let newer = another(&team, "Newer").await;
    let backup = Backup::taken().await;
    newer.recover(&team.ana).await;
    newer.replaces_recovery_key(&[]).await;
    settle(&[&newer, &waiting]).await;
    let down = kill_server().await;
    down.restore(&backup).await;
    down.start().await;
    settle(&[&team.ana, &waiting]).await;
    let refused = waiting.try_recover(&newer).await;
    assert_eq!(
        refused.expect_err("keys the server lost").code(),
        "sync.keys_not_restored"
    );
    (team, waiting, newer)
}

pub async fn encrypted() -> Rehearsal {
    let mut team = Box::pin(Rehearsal::started(small_library())).await;
    Box::pin(team.confirm(&team.chi)).await;
    team.turn_on().await;
    convert_to_the_end(&team.ana, team.team).await;
    // What is written from here on was never in the clear.
    team.library.new_mark();
    team
}

// Signed in and not approved.
pub async fn another(team: &Rehearsal, label: &str) -> Computer {
    let mut computer = Computer::signed_in(&team.stack, &team.ana.user, label).await;
    computer.open().await;
    settle(&[&computer]).await;
    assert!(!computer.is_approved().await);
    computer
}

// The recovery key makes new account keys, which leaves Ana's other computers out until each is approved again, and
// nothing of the library goes up from the new one before Ana confirmed everyone there again (`recovered.rs`).
async fn recovers(team: &Rehearsal, computer: &Computer, name: &str) {
    computer.recover(&team.ana).await;
    settle(&[computer, &team.ana]).await;
    assert!(!team.ana.is_approved().await, "{name}");
    for teammate in [&team.ben, &team.chi] {
        team.confirm_on(computer, teammate).await;
    }
    team.ana.approved_by(computer).await;
    reads(team, name, &[computer, &team.ana, &team.ben, &team.chi]).await;
}

async fn reads(team: &Rehearsal, name: &str, computers: &[&Computer]) {
    let step = Step {
        name,
        reads: computers,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
    let found = in_the_database(std::slice::from_ref(&team.library.mark)).await;
    assert!(found.is_empty(), "{name}: the database holds {found:?}");
}
