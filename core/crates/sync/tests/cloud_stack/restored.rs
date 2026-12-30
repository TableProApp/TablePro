// A server that forgets the encryption: one that says it was never on, then one restored from a backup of before it.
// A computer that saw the team encrypted sends nothing in the clear, one that did not goes on as before encryption, and
// the owner turns it on again.

use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::team_encryption::{TeamEncryption, TeamUndecidedReason};
use tablepro_sync::api::team_library::TeamLibraryControl;
use uuid::Uuid;

use crate::computer::Computer;
use crate::library::{Library, Query, new};
use crate::rehearsal::Rehearsal;
use crate::stack::{Backup, SettingsPutBack, in_the_database, kill_server, library_off, stored, team_of};
use crate::team::{
    Step, check, check_unencrypted, convert_to_the_end, convert_until_asked, decide, encryption, settle, shows, went_up,
};

pub fn small_library() -> Library {
    let mut library = Library::new();
    let folder = library.add_folder("Reports", None);
    for name in ["Orders", "Signups", "Refunds"] {
        library.add_query(name, Some(folder));
    }
    library.add_connection("Production");
    library
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_server_that_forgets_the_encryption_gets_nothing_in_the_clear() {
    let mut team = Box::pin(Rehearsal::started(small_library())).await;
    Box::pin(team.confirm(&team.chi)).await;
    let _settings = SettingsPutBack;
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
    // Nothing of the library is in the clear yet, so an old item sent again shows too.
    let all_of_it = team.library.marks();
    Box::pin(ben_edits(&mut team, 1, Some(("a server that says off", &all_of_it)))).await;

    let down = kill_server().await;
    down.restore(&backup).await;
    down.start_open_to(team.team).await;
    // The backup is older than Ana's last sign-in here, and than their second computer.
    team.ana.sign_in_again().await;
    let waiting = Box::pin(a_computer_the_backup_never_saw(&team, &mut second)).await;
    let since = [team.library.mark.clone(), team.library.secret_mark.clone()];
    Box::pin(ben_edits(&mut team, 2, Some(("a restored server", &since)))).await;
    // The backup did bring the old text back, so the search above looked at a database in the clear.
    let old = team.library.marks().swap_remove(0);
    let found = in_the_database(std::slice::from_ref(&old)).await;
    assert!(found.contains(&format!("public.sync_records {old}")), "{found:?}");
    team.old_app.is_let_in(team.team, &old).await;

    let late = Box::pin(some_never_saw_it_encrypted(&mut team)).await;

    team.turn_on().await;
    Box::pin(ana_decides(&mut team, late)).await;
    Box::pin(is_encrypted(&team, "encrypted again")).await;

    second.approved_by(&team.ana).await;
    settle(&[&second]).await;
    team.library.queries.push(waiting);
    let step = Step {
        name: "the query that waited",
        reads: &[&second, &team.ana, &team.ben, &team.chi],
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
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

// It comes back under a new device row and with no keys, and still knows the team was encrypted. Answers the query that
// waits on it.
async fn a_computer_the_backup_never_saw(team: &Rehearsal, second: &mut Computer) -> Query {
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
    library.query(query).clone()
}

// As it is, and no promise (0152, Servers without it, and restores): nothing tells a computer signed in after the
// restore, or an old app, that the team was encrypted, so both write in the clear. Answers what each wrote.
async fn some_never_saw_it_encrypted(team: &mut Rehearsal) -> [Uuid; 2] {
    team.library.new_mark();
    let bens = team.library.add_query("Written on a new computer", None);
    let chis = team.library.add_query("Written by an old app", None);
    let mut new_computer = Computer::signed_in(&team.stack, &team.ben.user, "New").await;
    new_computer.open().await;
    settle(&[&new_computer]).await;
    assert!(is_off(&new_computer, team.team).await);
    let saved = new_computer
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![new(team.library.query(bens).saved())])
        .await
        .expect("a query saved");
    went_up(&saved);
    let (status, answer) = team.old_app.push(team.team, &[team.library.query(chis).pushed()]).await;
    assert_eq!(status, 200, "{answer}");
    let served = stored(team.team).await;
    for id in [bens, chis] {
        let id = id.hyphenated().to_string();
        let row = served.iter().find(|record| record.record_id.eq_ignore_ascii_case(&id));
        let row = row.expect("the query on the server").fields.to_string();
        assert!(row.contains(&team.library.mark), "{row}");
    }
    [bens, chis]
}

// No computer can tell those from something the server made up, so Ana is asked: one stays and one goes.
async fn ana_decides(team: &mut Rehearsal, [kept, removed]: [Uuid; 2]) {
    let undecided = convert_until_asked(&team.ana, team.team).await;
    assert_eq!(undecided.len(), 2, "{undecided:?}");
    for (id, keep) in [(kept, true), (removed, false)] {
        let id = id.hyphenated().to_string();
        let item = undecided
            .iter()
            .find(|item| item.id == id)
            .expect("an item asked about");
        assert_eq!(item.reason, TeamUndecidedReason::NotOnThisDevice);
        decide(&team.ana, team.team, item, keep).await;
    }
    team.library.remove_query(removed);
    convert_to_the_end(&team.ana, team.team).await;
}

async fn is_off(computer: &Computer, team: TeamId) -> bool {
    matches!(encryption(computer, team).await, Some(TeamEncryption::Off { .. }))
}

// `forgotten` names a server that says the team is not encrypted, and the words its database must not hold: the edit
// then waits on Ben's computer.
async fn ben_edits(team: &mut Rehearsal, query: usize, forgotten: Option<(&str, &[String])>) {
    let everyone = [&team.ana, &team.ben, &team.chi];
    settle(&everyone).await;
    let edit = team.library.change_query(team.library.queries[query].id);
    let saved = team
        .ben
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("Ben's edit");
    let Some((name, words)) = forgotten else {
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
    let found = in_the_database(words).await;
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
