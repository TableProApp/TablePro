// The same team on a bad day: the start, the conversion and two key changes each cut off, answered to nobody, or taken
// by the server as the app died, and the server killed under both.

use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_encryption::{TeamConversionPhase, TeamEncryption};
use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::library::Library;
use crate::rehearsal::Rehearsal;
use crate::stack::{kill_server, start_server, stored};
use crate::team::{
    KeptOut, Step, check, check_unencrypted, contents, conversion, convert_to_the_end, encryption, keys, settle,
    version, went_up,
};
use crate::wire::{Call, Fault};

// A push takes 500 items, so the conversion is four of them and every fault has one of its own.
const QUERIES: usize = 1_600;

fn long_library() -> Library {
    let mut library = Library::new();
    for index in 0..QUERIES {
        library.add_query(&format!("Report {index}"), None);
    }
    library.add_connection("Production", false);
    library
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_start_and_a_key_change_cut_off_anywhere_lose_nothing_and_end_encrypted() {
    // Boxed, since a step's future is larger than a test thread's stack likes.
    let mut team = Box::pin(Rehearsal::started(long_library())).await;
    Box::pin(team.confirm(&team.chi)).await;
    let all = [&team.ana, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "the old app's library", &all).await;

    Box::pin(the_start_is_cut_off(&team)).await;
    Box::pin(the_conversion_is_cut_off(&mut team)).await;
    Box::pin(the_server_dies_under_the_conversion(&team)).await;
    Box::pin(a_key_change_is_cut_off(&mut team)).await;
    Box::pin(the_app_dies_in_a_key_change(&mut team)).await;
}

// The call the fault waits for fails, and the fault is spent.
async fn pass_fails(computer: &Computer, name: &str) {
    let went = computer.try_pass().await;
    assert!(
        !computer.wire().is_armed(),
        "{name}: the pass never made that call: {went:?}"
    );
    assert!(went.is_err(), "{name}: {went:?}");
}

// The pass that hears of the removal may not be the one that changes the key.
async fn passes_until_spent(computer: &Computer, name: &str) {
    let mut last = None;
    for _ in 0..3 {
        last = Some(computer.try_pass().await);
        if !computer.wire().is_armed() {
            return;
        }
    }
    panic!("{name}: no pass tried the key change: {last:?}");
}

// Whatever the server holds sealed and in the clear, everyone reads the whole library.
async fn all_still_read(team: &Rehearsal, name: &str) {
    let everyone = [&team.ana, &team.ben, &team.chi];
    let expected = team.library.contents();
    for computer in everyone {
        computer.pass().await;
        computer.approve_all().await;
        assert_eq!(
            contents(computer, team.team).await,
            expected,
            "{name}: {}",
            computer.user.email
        );
    }
}

async fn sealed_items(team: &Rehearsal) -> usize {
    stored(team.team)
        .await
        .iter()
        .filter(|record| record.kind == "library_query" && record.fields["ct"].is_string())
        .count()
}

async fn the_start_is_cut_off(team: &Rehearsal) {
    let (ana, id) = (&team.ana, team.team);
    let people = crate::team::at_risk(ana, id).await;
    ana.wire().arm(Call::Start, Fault::Cut);
    let cut = ana.sync().turn_on_team_encryption(id, people.clone()).await;
    assert!(cut.is_err(), "{cut:?}");
    ana.pass().await;
    assert!(matches!(encryption(ana, id).await, Some(TeamEncryption::Off { .. })));

    // Spent only once the server took it, so the page that confirms it is Ana comes first.
    ana.wire().arm(Call::Start, Fault::AnswerLost);
    let lost = ana
        .stepping_up(async || ana.sync().turn_on_team_encryption(id, people.clone()).await)
        .await;
    assert!(lost.is_err(), "{lost:?}");
    assert!(!ana.wire().is_armed());
    ana.pass().await;
    assert_eq!(encryption(ana, id).await, Some(TeamEncryption::Sealing));
    assert_eq!(conversion(ana, id).await.phase, TeamConversionPhase::Paused);
    assert_eq!(
        sealed_items(team).await,
        0,
        "a start nobody saw answered went on by itself"
    );
    team.old_app
        .is_shut_out("a start whose answer was lost", id, &team.library)
        .await;
    all_still_read(team, "a start whose answer was lost").await;
}

async fn the_conversion_is_cut_off(team: &mut Rehearsal) {
    let id = team.team;
    // No new start, so nothing asks Ana to confirm it is them.
    let resumed = team
        .ana
        .sync()
        .turn_on_team_encryption(id, Vec::new())
        .await
        .expect("the conversion resumed");
    assert_eq!(resumed.phase, TeamConversionPhase::Converting);

    team.ana.wire().arm(Call::Conversion, Fault::Cut);
    pass_fails(&team.ana, "a conversion cut off").await;
    assert_eq!(sealed_items(team).await, 0);
    assert_eq!(
        conversion(&team.ana, id).await.phase,
        TeamConversionPhase::WaitingForNetwork
    );

    team.ana.wire().arm(Call::Conversion, Fault::AnswerLost);
    pass_fails(&team.ana, "a conversion whose answer was lost").await;
    let first = sealed_items(team).await;
    assert!(first > 0 && first < QUERIES, "{first} items are sealed");

    team.ana.wire().arm(Call::Conversion, Fault::Dies);
    tokio::select! {
        went = team.ana.try_pass() => panic!("the app outlived the push that kills it: {went:?}"),
        () = team.ana.wire().died() => {}
    }
    let second = sealed_items(team).await;
    assert!(
        second > first && second < QUERIES,
        "{second} items are sealed, {first} before"
    );
    team.ana.crash_and_start(&team.stack).await;
    team.ana.pass().await;
    assert_eq!(conversion(&team.ana, id).await.phase, TeamConversionPhase::Paused);
    assert_eq!(
        sealed_items(team).await,
        second,
        "a conversion went on by itself after a crash"
    );
    all_still_read(team, "half encrypted").await;
}

async fn the_server_dies_under_the_conversion(team: &Rehearsal) {
    let (ana, id) = (&team.ana, team.team);
    ana.sync()
        .resume_team_conversion(id)
        .await
        .expect("the conversion resumed");
    // The next push lands and the server goes before Ana's app hears of it.
    ana.wire().arm(Call::Conversion, Fault::AnswerLost);
    pass_fails(ana, "the push before the server died").await;
    kill_server().await;
    let down = ana.try_pass().await;
    assert!(down.is_err(), "{down:?}");
    assert_eq!(
        contents(ana, id).await,
        team.library.contents(),
        "the library goes with the server"
    );
    start_server().await;

    convert_to_the_end(ana, id).await;
    team.old_app
        .is_shut_out("encrypted after all that", id, &team.library)
        .await;
    let all = [&team.ana, &team.ben, &team.chi];
    check(
        id,
        &team.library,
        Step {
            name: "encrypted after all that",
            reads: &all,
            kept_out: &[],
        },
    )
    .await;
}

async fn a_key_change_is_cut_off(team: &mut Rehearsal) {
    let id = team.team;
    let held = team.version().await;
    // Written under the version that goes, and sent once it is gone.
    let query = team.library.queries[0].id;
    let edit = team.library.change_query(query);
    team.ben.wire().set_offline(true);
    let waits = team
        .ben
        .sync()
        .save_team_queries(id, Vec::new(), vec![edit])
        .await
        .expect("an edit kept on Ben's computer");
    assert_eq!(waits.unsent, 1, "{waits:?}");

    team.remove_chi().await;
    team.ana.wire().arm(Call::Rotation, Fault::Cut);
    passes_until_spent(&team.ana, "a key change cut off").await;
    let now = keys(&team.ana, id).await;
    assert_eq!(
        (version(&team.ana, id).await, now.rotation_due),
        (held, true),
        "{now:?}"
    );

    kill_server().await;
    let down = team.ana.try_pass().await;
    assert!(down.is_err(), "{down:?}");
    start_server().await;

    team.ana.wire().arm(Call::Rotation, Fault::AnswerLost);
    passes_until_spent(&team.ana, "a key change whose answer was lost").await;
    team.ben.wire().set_offline(false);
    settle(&[&team.ana, &team.ben]).await;
    assert_eq!(version(&team.ana, id).await, held + 1, "one removal is one key change");
    assert!(team.ben.sync().unsent_team_edits().await.expect("the edits").is_empty());
    check(
        id,
        &team.library,
        Step {
            name: "a key change cut off",
            reads: &[&team.ana, &team.ben],
            kept_out: &[KeptOut {
                computer: &team.chi,
                held,
                lost: false,
            }],
        },
    )
    .await;
}

// Rotate Team Key, by hand, with Ben away for the whole of it.
async fn the_app_dies_in_a_key_change(team: &mut Rehearsal) {
    let id = team.team;
    let held = team.version().await;
    team.ana.wire().arm(Call::Rotation, Fault::Dies);
    tokio::select! {
        went = team.ana.keys().rotate_team(id, Vec::new()) => {
            panic!("the app outlived the push that kills it: {went:?}")
        }
        () = team.ana.wire().died() => {}
    }
    team.ana.crash_and_start(&team.stack).await;
    settle(&[&team.ana]).await;
    assert_eq!(version(&team.ana, id).await, held + 1);
    let query = team.library.queries[1].id;
    let edit = team.library.change_query(query);
    let saved = team
        .ana
        .sync()
        .save_team_queries(id, Vec::new(), vec![edit])
        .await
        .expect("an edit under the new key");
    went_up(&saved);
    team.ben.crash_and_start(&team.stack).await;
    check(
        id,
        &team.library,
        Step {
            name: "the app died in a key change",
            reads: &[&team.ana, &team.ben],
            kept_out: &[KeptOut {
                computer: &team.chi,
                held: held - 1,
                lost: false,
            }],
        },
    )
    .await;
}
