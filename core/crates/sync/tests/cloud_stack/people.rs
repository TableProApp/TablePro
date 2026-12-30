// Who is in an encrypted team and as what: an editor nobody confirmed yet, a role taken and given back, an owner with two
// computers, and a member who leaves while the owner is away.

use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_encryption::TeamAccess;
use tablepro_sync::api::team_library::{TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery};

use crate::computer::Computer;
use crate::in_hand::newest_signer;
use crate::library::{Library, new};
use crate::rehearsal::Rehearsal;
use crate::stack::{MemberChange, change_member, portal_answers, stored};
use crate::team::{
    KeptOut, Step, check, convert_to_the_end, is_a_member, is_turned_away, keys, settle, shows, team_seen, version,
    went_up,
};

fn library() -> Library {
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
async fn people_come_change_roles_and_leave_an_encrypted_team() {
    let mut team = Box::pin(Rehearsal::started(library())).await;
    team.turn_on().await;
    convert_to_the_end(&team.ana, team.team).await;

    Box::pin(an_unconfirmed_editor_writes(&mut team)).await;
    Box::pin(chi_only_reads_for_a_while(&mut team)).await;
    let second = Box::pin(ana_s_second_computer(&mut team)).await;
    Box::pin(chi_leaves_while_ana_is_away(&mut team, &second)).await;
}

async fn save(computer: &Computer, team: &Rehearsal, edit: TeamEdit<TeamQuery>) -> TeamPublish {
    computer
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit")
}

// What Chi writes waits on their computer, encrypted for nobody yet, and goes up once Ana confirms them.
async fn an_unconfirmed_editor_writes(team: &mut Rehearsal) {
    settle(&[&team.chi]).await;
    let seen = team_seen(&team.chi, team.team).await.expect("Chi is in the team");
    assert_eq!(seen.access, Some(TeamAccess::WaitingForConfirmation));
    let chis = team.library.add_query("Written by Chi", None);
    let before = team.library.clone();
    let waits = save(&team.chi, team, new(before.query(chis).saved())).await;
    assert_eq!(
        (waits.unsent, waits.problem.as_deref()),
        (1, Some("sync.team_library.not_confirmed")),
        "{waits:?}"
    );
    team.library.remove_query(chis);
    let step = Step {
        name: "an unconfirmed editor writes",
        reads: &[&team.ana, &team.ben],
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;

    team.library = before;
    team.confirm(&team.chi).await;
    let step = Step {
        name: "the editor confirmed",
        reads: &[&team.ana, &team.ben, &team.chi],
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
}

async fn chi_only_reads_for_a_while(team: &mut Rehearsal) {
    change_member(
        &team.ana.browser,
        team.team,
        &team.chi.user,
        MemberChange::Role("member"),
    )
    .await;
    settle(&[&team.ana, &team.ben, &team.chi]).await;
    let edit = team.library.variant(team.library.queries[0].id);
    let refused = team
        .chi
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await;
    assert_eq!(
        refused.expect_err("a member only reads").code(),
        "sync.team_library.not_writable"
    );
    let edit = team.library.change_query(team.library.queries[1].id);
    went_up(&save(&team.ben, team, edit).await);
    let reads = [&team.ana, &team.ben, &team.chi];
    let step = Step {
        name: "Chi only reads",
        reads: &reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;

    change_member(
        &team.ana.browser,
        team.team,
        &team.chi.user,
        MemberChange::Role("editor"),
    )
    .await;
    settle(&[&team.ana, &team.ben, &team.chi]).await;
    let edit = team.library.change_query(team.library.queries[0].id);
    went_up(&save(&team.chi, team, edit).await);
    let reads = [&team.ana, &team.ben, &team.chi];
    let step = Step {
        name: "Chi writes again",
        reads: &reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
}

async fn ana_s_second_computer(team: &mut Rehearsal) -> Computer {
    let mut second = Computer::signed_in(&team.stack, &team.ana.user, "Second").await;
    second.open().await;
    second.pass().await;
    shows("before Ana approved it", team.team, &Library::new(), &[&second]).await;
    second.approved_by(&team.ana).await;
    let before = team.version().await;
    let rotated = second.keys().rotate_team(team.team, Vec::new()).await;
    rotated.expect("a key change from the second computer");
    let edit = team.library.change_query(team.library.queries[2].id);
    went_up(&save(&second, team, edit).await);
    let reads = [&second, &team.ana, &team.ben, &team.chi];
    let step = Step {
        name: "the owner's second computer",
        reads: &reads,
        kept_out: &[],
    };
    check(team.team, &team.library, step).await;
    assert_eq!(version(&team.ana, team.team).await, before + 1);
    second
}

// Neither of Ana's computers is on, so Ben's changes the key: any editor who holds it does.
async fn chi_leaves_while_ana_is_away(team: &mut Rehearsal, second: &Computer) {
    is_a_member(&team.chi, team.team).await;
    let held = team.version().await;
    let path = format!("POST /api/teams/{}/leave", ScopeName::Team(team.team).wire());
    let answers = portal_answers(&team.chi.browser, &[path]).await;
    assert!(answers[0].contains(" 204"), "{answers:?}");
    settle(&[&team.ben]).await;
    let (newest, signer) = newest_signer(&stored(team.team).await);
    assert_eq!((newest, signer), (held + 1, team.ben.account_id()));
    assert!(!keys(&team.ben, team.team).await.rotation_due);

    let edit = team.library.change_query(team.library.queries[0].id);
    went_up(&save(&team.ben, team, edit).await);
    let step = Step {
        name: "Chi left",
        reads: &[&team.ben, &team.ana, second],
        kept_out: &[KeptOut {
            computer: &team.chi,
            held,
            lost: false,
        }],
    };
    check(team.team, &team.library, step).await;
    is_turned_away(&team.chi, team.team).await;
}
