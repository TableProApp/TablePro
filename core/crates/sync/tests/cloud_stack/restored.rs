// A server that forgets the encryption: one that says it was never on, then one restored from a backup of before it.
// Nothing goes up in the clear, everyone keeps what they read, and the owner turns it on again.

use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::team_encryption::TeamEncryption;
use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::library::{Library, new};
use crate::rehearsal::Rehearsal;
use crate::stack::{Backup, in_the_database, kill_server, library_off, team_of};
use crate::team::{Step, check, check_unencrypted, convert_to_the_end, encryption, settle, shows, went_up};

fn small_library() -> Library {
    let mut library = Library::new();
    let folder = library.add_folder("Reports", None);
    for name in ["Orders", "Signups", "Refunds"] {
        library.add_query(name, Some(folder));
    }
    library.add_connection("Production", false);
    library
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_server_that_forgets_the_encryption_gets_nothing_in_the_clear() {
    let mut team = Box::pin(Rehearsal::started(small_library())).await;
    Box::pin(team.confirm(&team.chi)).await;
    Box::pin(only_the_named_team_may(&team)).await;
    let all = [&team.ana, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "before the backup", &all).await;
    let backup = Backup::taken().await;

    // What is written from here on was never in the clear, so a word of it on the server is a leak.
    team.library.new_mark();
    team.turn_on().await;
    convert_to_the_end(&team.ana, team.team).await;
    Box::pin(ben_edits(&mut team, 0, None)).await;
    Box::pin(is_encrypted(&team, "encrypted")).await;

    let mut second = Computer::signed_in(&team.stack, &team.ana.user, "Second").await;
    second.open().await;
    second.approved_by(&team.ana).await;
    settle(&[&second]).await;
    assert_eq!(encryption(&second, team.team).await, Some(TeamEncryption::Sealed));

    library_off(team.team).await;
    Box::pin(ben_edits(&mut team, 1, Some("a server that says off"))).await;

    let down = kill_server().await;
    down.restore(&backup).await;
    down.start_open_to(team.team).await;
    // The backup is older than Ana's last sign-in here, and than their second computer.
    team.ana.sign_in_again().await;
    Box::pin(a_computer_the_backup_never_saw(&team, &mut second)).await;
    drop(second);
    Box::pin(ben_edits(&mut team, 2, Some("a restored server"))).await;
    // The backup did bring the old text back, so the search above looked at a database in the clear.
    let old = team.library.marks().swap_remove(0);
    let found = in_the_database(std::slice::from_ref(&old)).await;
    assert!(found.contains(&format!("public.sync_records {old}")), "{found:?}");
    team.old_app.is_let_in(team.team, &old).await;

    team.turn_on().await;
    convert_to_the_end(&team.ana, team.team).await;
    Box::pin(is_encrypted(&team, "encrypted again")).await;
    Box::pin(ben_edits(&mut team, 0, None)).await;
    Box::pin(is_encrypted(&team, "an edit after it")).await;
}

// The server's list of teams that may turn it on holds this one, and not Ben's own.
async fn only_the_named_team_may(team: &Rehearsal) {
    let bens = team_of(&team.ben.user, &[&team.ana.user]).await;
    kill_server().await.start_open_to(team.team).await;
    settle(&[&team.ana, &team.ben, &team.chi]).await;
    assert!(is_off(&team.ana, team.team).await);
    assert_eq!(encryption(&team.ben, bens).await, Some(TeamEncryption::Unavailable));
    let refused = team
        .ben
        .stepping_up(async || team.ben.sync().turn_on_team_encryption(bens, Vec::new()).await)
        .await;
    assert_eq!(
        refused.expect_err("a team the server does not name").code(),
        "sync.team_library.encryption_unavailable"
    );
}

// It comes back under a new device row and with no keys, and still knows the team was encrypted.
async fn a_computer_the_backup_never_saw(team: &Rehearsal, second: &mut Computer) {
    let row = second.row().clone();
    second.sign_in_again().await;
    assert_ne!(*second.row(), row);
    let mut library = team.library.clone();
    let query = library.add_query("Written on the second computer", None);
    let saved = second
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![new(library.query(query).saved())])
        .await
        .expect("a query saved");
    assert_eq!(saved.problem.as_deref(), Some("sync.team_library.sealing_undone"));
    settle(&[second]).await;
    assert_eq!(encryption(second, team.team).await, Some(TeamEncryption::Undone));
    let found = in_the_database(&[library.mark.clone()]).await;
    assert!(found.is_empty(), "the database holds {found:?}");
}

async fn is_off(computer: &Computer, team: TeamId) -> bool {
    matches!(encryption(computer, team).await, Some(TeamEncryption::Off { .. }))
}

// `forgotten` names a server that says the team is not encrypted: the edit then waits on Ben's computer.
async fn ben_edits(team: &mut Rehearsal, query: usize, forgotten: Option<&str>) {
    let everyone = [&team.ana, &team.ben, &team.chi];
    settle(&everyone).await;
    let edit = team.library.change_query(team.library.queries[query].id);
    let saved = team
        .ben
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("Ben's edit");
    let Some(name) = forgotten else {
        went_up(&saved);
        return;
    };
    assert_eq!(
        saved.problem.as_deref(),
        Some("sync.team_library.sealing_undone"),
        "{name}"
    );
    assert!(saved.unsent > 0, "{name}: {saved:?}");
    settle(&everyone).await;
    for computer in everyone {
        assert_eq!(
            encryption(computer, team.team).await,
            Some(TeamEncryption::Undone),
            "{name}: {}",
            computer.user.email
        );
    }
    shows(name, team.team, &team.library, &[&team.ben]).await;
    let found = in_the_database(&[team.library.mark.clone(), team.library.password_mark.clone()]).await;
    assert!(found.is_empty(), "{name}: the database holds {found:?}");
}

async fn is_encrypted(team: &Rehearsal, name: &str) {
    let reads = [&team.ana, &team.ben, &team.chi];
    let step = Step {
        name,
        reads: &reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
    team.old_app.is_shut_out(name, team.team, &team.library).await;
}
