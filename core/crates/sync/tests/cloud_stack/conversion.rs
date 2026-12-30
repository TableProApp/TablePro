// What the owner meets while turning it on: what stands in the way, a pause, items to keep or remove, a teammate at work
// meanwhile, and the team changing hands halfway through.

use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::team_encryption::{
    TeamConversionPhase, TeamEncryptionBlocker, TeamUndecidedItem, TeamUndecidedReason,
};
use tablepro_sync::api::team_library::{TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery};
use uuid::Uuid;

use crate::computer::Computer;
use crate::faults::sealed_items;
use crate::library::{Library, new};
use crate::old_app::OldApp;
use crate::rehearsal::Rehearsal;
use crate::stack::{MemberChange, change_member};
use crate::team::{
    KeptOut, Step, at_risk, check, conversion, convert_to_the_end, convert_until_asked, decide, is_turned_away, settle,
    version, went_up,
};
use crate::wire::{Call, Fault};

fn library() -> Library {
    let mut library = Library::new();
    let folder = library.add_folder("Reports", None);
    for name in ["Orders", "Signups", "Refunds", "Churn"] {
        library.add_query(name, Some(folder));
    }
    library.add_connection("Production");
    library
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn an_owner_clears_the_way_pauses_decides_and_hands_the_team_over_halfway() {
    let mut team = Box::pin(Rehearsal::started(library())).await;
    Box::pin(team.confirm(&team.chi)).await;
    Box::pin(ana_s_own_edits_stand_in_the_way(&mut team)).await;
    Box::pin(an_item_too_large_stands_in_the_way(&mut team)).await;
    let held = team.version().await;
    Box::pin(a_key_change_stands_in_the_way(&team)).await;

    // Two items an old app writes after Ana last looked, which Ana's app has not seen at the start.
    let old_app = OldApp::signed_in(&team.stack, &team.ben.user).await;
    let people = at_risk(&team.ana, team.team).await;
    let kept = team.library.add_query("Written late", None);
    let removed = team.library.add_query("Written late too", None);
    let late = [kept, removed].map(|id| team.library.query(id).pushed());
    let (status, answer) = old_app.push(team.team, &late).await;
    assert_eq!(status, 200, "{answer}");
    team.turn_on_naming(people).await;

    Box::pin(a_pause_sends_nothing(&mut team)).await;
    Box::pin(the_team_changes_hands_halfway(&team)).await;
    Box::pin(a_teammate_edits_what_is_on_its_way(&mut team)).await;
    Box::pin(the_new_owner_decides(&mut team, kept, removed)).await;
    old_app.is_shut_out("handed over", team.team, &team.library).await;
    Box::pin(is_encrypted(&team, "handed over", held)).await;
    is_turned_away(&team.chi, team.team).await;

    Box::pin(the_team_goes_back(&mut team)).await;
    Box::pin(is_encrypted(&team, "handed back", held)).await;
}

async fn is_encrypted(team: &Rehearsal, name: &str, held: u32) {
    let step = Step {
        name,
        reads: &[&team.ana, &team.ben],
        kept_out: &[KeptOut {
            computer: &team.chi,
            held,
            lost: false,
        }],
    };
    check(team.team, &team.library, step).await;
}

async fn save(computer: &Computer, team: &Rehearsal, edit: TeamEdit<TeamQuery>) -> TeamPublish {
    computer
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit")
}

async fn blockers(team: &Rehearsal) -> Vec<TeamEncryptionBlocker> {
    let ready = team.ana.sync().team_encryption_readiness(team.team).await;
    ready.expect("the readiness").blockers
}

async fn is_not_taken(team: &Rehearsal, name: &str) {
    let people = team.ana.sync().team_encryption_readiness(team.team).await;
    let people: Vec<_> = people
        .expect("the readiness")
        .people
        .into_iter()
        .map(|person| person.account)
        .collect();
    let refused = team
        .ana
        .stepping_up(async || team.ana.sync().turn_on_team_encryption(team.team, people.clone()).await)
        .await;
    assert_eq!(refused.expect_err(name).code(), "sync.team_library.not_ready", "{name}");
}

async fn ana_s_own_edits_stand_in_the_way(team: &mut Rehearsal) {
    let (first, second) = (team.library.queries[0].id, team.library.queries[1].id);
    let edit = team.library.change_query(first);
    team.ana.wire().arm(Call::Edit, Fault::Cut);
    assert_eq!(save(&team.ana, team, edit).await.unsent, 1);
    // The readiness is read after a pass, which would send the edit.
    team.ana.wire().arm(Call::Edit, Fault::Cut);
    assert_eq!(blockers(team).await, [TeamEncryptionBlocker::UnsentEdits { count: 1 }]);
    assert_eq!(blockers(team).await, []);

    let anas = team.library.variant(second);
    let bens = team.library.change_query(second);
    team.ana.wire().set_offline(true);
    assert_eq!(save(&team.ana, team, anas).await.unsent, 1);
    went_up(&save(&team.ben, team, bens).await);
    team.ana.wire().set_offline(false);
    assert_eq!(
        blockers(team).await,
        [TeamEncryptionBlocker::OpenConflicts { count: 1 }]
    );
    is_not_taken(team, "an open conflict").await;
    let mut conflicts = team.ana.sync().conflicts().await.expect("the conflicts");
    let conflict = conflicts.remove(0);
    team.ana
        .sync()
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepTheirs)
        .await
        .expect("Ben's kept");
    assert_eq!(blockers(team).await, []);
}

async fn an_item_too_large_stands_in_the_way(team: &mut Rehearsal) {
    let large = team.library.add_largest_query("Everything", 1);
    went_up(&save(&team.ben, team, new(team.library.query(large).saved())).await);
    let found = blockers(team).await;
    let [TeamEncryptionBlocker::TooLarge { items }] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].item.id, large.hyphenated().to_string());
    is_not_taken(team, "an item too large").await;
    let gone = team.library.remove_query(large);
    let removed = team.ben.sync().remove_team_items(team.team, vec![gone]).await;
    went_up(&removed.expect("a deletion"));
    assert_eq!(blockers(team).await, []);
}

async fn a_key_change_stands_in_the_way(team: &Rehearsal) {
    team.remove_chi().await;
    team.ana.wire().arm(Call::Rotation, Fault::Cut);
    let found = blockers(team).await;
    assert!(!team.ana.wire().is_armed());
    assert_eq!(found, [TeamEncryptionBlocker::RotationDue]);
    settle(&[&team.ana, &team.ben]).await;
    assert_eq!(blockers(team).await, []);
}

async fn a_pause_sends_nothing(team: &mut Rehearsal) {
    let owner = team.ana.sync();
    owner.pause_team_conversion(team.team).await.expect("a pause");
    for _ in 0..2 {
        team.ana.pass().await;
    }
    assert_eq!(
        conversion(&team.ana, team.team).await.phase,
        TeamConversionPhase::Paused
    );
    assert_eq!(sealed_items(team).await, 0, "a paused conversion went on");

    // Ben goes on working, and what they write goes up encrypted.
    let edit = team.library.change_query(team.library.queries[2].id);
    went_up(&save(&team.ben, team, edit).await);
    assert_eq!(sealed_items(team).await, 1);
}

// Ana hands the team over with one item encrypted and the rest still to do, so Ben's app has to convert those.
async fn the_team_changes_hands_halfway(team: &Rehearsal) {
    change_member(&team.ana.browser, team.team, &team.ben.user, MemberChange::Owner).await;
    settle(&[&team.ana, &team.ben]).await;
    let refused = team.ana.sync().resume_team_conversion(team.team).await;
    assert_eq!(
        refused.expect_err("Ana owns it no more").code(),
        "sync.team_library.not_owner"
    );
    assert_eq!(
        conversion(&team.ben, team.team).await.phase,
        TeamConversionPhase::Paused,
        "the new owner's app went on without them"
    );
    assert_eq!(sealed_items(team).await, 1);
}

// Ben's app sends the old copy of a query as Ana changes it: Ana's change stands, and nobody is asked.
async fn a_teammate_edits_what_is_on_its_way(team: &mut Rehearsal) {
    let resumed = team.ben.sync().resume_team_conversion(team.team).await;
    assert_eq!(resumed.expect("the conversion").phase, TeamConversionPhase::Converting);
    let edit = team.library.change_query(team.library.queries[3].id);
    team.ben.wire().arm(Call::Conversion, Fault::Held);
    let team = &*team;
    tokio::join!(team.ben.pass(), async {
        team.ben.wire().reached().await;
        went_up(&save(&team.ana, team, edit).await);
        team.ben.wire().release();
    });
    settle(&[&team.ana, &team.ben]).await;
    for computer in [&team.ana, &team.ben] {
        assert!(computer.sync().conflicts().await.expect("the conflicts").is_empty());
    }
}

fn named(undecided: &[TeamUndecidedItem], id: Uuid) -> &TeamUndecidedItem {
    let id = id.hyphenated().to_string();
    let item = undecided.iter().find(|item| item.id == id);
    item.unwrap_or_else(|| panic!("{id} is not asked about: {undecided:?}"))
}

async fn the_new_owner_decides(team: &mut Rehearsal, kept: Uuid, removed: Uuid) {
    let undecided = convert_until_asked(&team.ben, team.team).await;
    assert_eq!(undecided.len(), 2, "{undecided:?}");
    for id in [kept, removed] {
        let item = named(&undecided, id);
        assert_eq!(item.reason, TeamUndecidedReason::NotOnThisDevice);
        assert_eq!(item.query.as_deref(), Some(team.library.query(id).sql.as_str()));
    }
    assert_eq!(sealed_items(team).await, 4, "the others go on");
    decide(&team.ben, team.team, named(&undecided, kept), true).await;
    decide(&team.ben, team.team, named(&undecided, removed), false).await;
    team.library.remove_query(removed);
    convert_to_the_end(&team.ben, team.team).await;
}

async fn the_team_goes_back(team: &mut Rehearsal) {
    change_member(&team.ben.browser, team.team, &team.ana.user, MemberChange::Owner).await;
    settle(&[&team.ana, &team.ben]).await;
    let before = team.version().await;
    let rotated = team.ana.keys().rotate_team(team.team, Vec::new()).await;
    rotated.expect("the owner's own key change");
    settle(&[&team.ana, &team.ben]).await;
    assert_eq!(version(&team.ben, team.team).await, before + 1);
    let edit = team.library.change_query(team.library.queries[0].id);
    went_up(&save(&team.ben, team, edit).await);
}
