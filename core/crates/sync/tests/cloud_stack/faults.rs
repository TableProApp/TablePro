// The same team on a bad day: the start, the conversion and two key changes each cut off, answered to nobody, or taken
// by the server as the app died, and the server killed between two requests of the conversion and of a key change.

use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_encryption::{TeamConversionPhase, TeamEncryption};
use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::library::Library;
use crate::rehearsal::Rehearsal;
use crate::stack::{kill_server, stored};
use crate::team::{
    KeptOut, Step, check, check_unencrypted, conversion, convert_to_the_end, encryption, keys, settle, shows, version,
    went_up,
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
    Box::pin(the_server_dies_between_two_pushes(&team)).await;
    Box::pin(a_key_change_is_cut_off(&mut team)).await;
    Box::pin(the_app_dies_in_a_key_change(&mut team)).await;
}

// The next pass makes that call, and fails of the fault and of nothing else.
async fn pass_fails(computer: &Computer, call: Call, fault: Fault, name: &str) {
    computer.wire().arm(call, fault);
    let went = computer.try_pass().await;
    failed_of(computer, fault, went, name);
}

fn failed_of<T: std::fmt::Debug>(computer: &Computer, fault: Fault, went: Result<T, SyncError>, name: &str) {
    assert!(
        !computer.wire().is_armed(),
        "{name}: that call was never made: {went:?}"
    );
    let error = went.expect_err(name);
    assert!(fault.caused(&error), "{name}: {error:?}");
}

// The pass that hears of the removal may not be the one that changes the key.
async fn key_change_fails(computer: &Computer, fault: Fault, name: &str) {
    computer.wire().arm(Call::Rotation, fault);
    for _ in 0..3 {
        let went = computer.try_pass().await;
        if !computer.wire().is_armed() {
            // The pass goes on over a key change that failed, and may not fail itself.
            if let Err(error) = went {
                assert!(fault.caused(&error), "{name}: {error:?}");
            }
            return;
        }
        went.expect(name);
    }
    panic!("{name}: no pass tried the key change");
}

// Nothing answers at the server's address, as when it died and not when it refuses.
async fn finds_no_server(computer: &Computer) {
    let error = computer.try_pass().await.expect_err("the server is down");
    assert_eq!(error.code(), "sync.network", "{error:?}");
    assert!(
        !Fault::Cut.caused(&error) && !Fault::AnswerLost.caused(&error),
        "{error:?}"
    );
}

// Whatever the server holds sealed and in the clear, everyone reads the whole library.
async fn all_still_read(team: &Rehearsal, name: &str) {
    let everyone = [&team.ana, &team.ben, &team.chi];
    for computer in everyone {
        computer.pass().await;
        computer.approve_all().await;
    }
    shows(name, team.team, &team.library, &everyone).await;
}

pub async fn sealed_items(team: &Rehearsal) -> usize {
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
    failed_of(ana, Fault::Cut, cut, "a start cut off");
    ana.pass().await;
    assert!(matches!(encryption(ana, id).await, Some(TeamEncryption::Off { .. })));

    // Spent only once the server took it, so the page that confirms it is Ana comes first.
    ana.wire().arm(Call::Start, Fault::AnswerLost);
    let lost = ana
        .stepping_up(async || ana.sync().turn_on_team_encryption(id, people.clone()).await)
        .await;
    failed_of(ana, Fault::AnswerLost, lost, "a start whose answer was lost");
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

    pass_fails(&team.ana, Call::Conversion, Fault::Cut, "a conversion cut off").await;
    assert_eq!(sealed_items(team).await, 0);
    assert_eq!(
        conversion(&team.ana, id).await.phase,
        TeamConversionPhase::WaitingForNetwork
    );

    let name = "a conversion whose answer was lost";
    pass_fails(&team.ana, Call::Conversion, Fault::AnswerLost, name).await;
    let first = sealed_items(team).await;
    assert!(first > 0 && first < QUERIES, "{first} items are sealed");

    team.ana.wire().arm(Call::Conversion, Fault::Dies);
    tokio::select! {
        went = team.ana.try_pass() => panic!("the app outlived the push that kills it: {went:?}"),
        () = team.ana.wire().reached() => {}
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

async fn the_server_dies_between_two_pushes(team: &Rehearsal) {
    let (ana, id) = (&team.ana, team.team);
    ana.sync()
        .resume_team_conversion(id)
        .await
        .expect("the conversion resumed");
    // The next push lands and the server goes before Ana's app hears of it.
    let name = "the push before the server died";
    pass_fails(ana, Call::Conversion, Fault::AnswerLost, name).await;
    let down = kill_server().await;
    finds_no_server(ana).await;
    shows("the server is down", id, &team.library, &[ana]).await;
    down.start().await;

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
    key_change_fails(&team.ana, Fault::Cut, "a key change cut off").await;
    let now = keys(&team.ana, id).await;
    assert_eq!(
        (version(&team.ana, id).await, now.rotation_due),
        (held, true),
        "{now:?}"
    );

    let down = kill_server().await;
    finds_no_server(&team.ana).await;
    down.start().await;

    key_change_fails(&team.ana, Fault::AnswerLost, "a key change whose answer was lost").await;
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
        () = team.ana.wire().reached() => {}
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
