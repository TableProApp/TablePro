// One team from an unencrypted library to the end of its plan, on a link that holds.

use serde_json::json;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::{IdempotencyKey, KindName, ScopeName};
use tablepro_sync::api::key_flows::DeviceFlows;
use tablepro_sync::api::scopes::ScopesAnswer;
use tablepro_sync::api::team_encryption::{TeamAccess, TeamConversionPhase, TeamEncryption, TeamRiskReason};
use tablepro_sync::api::team_library::TeamLibraryControl;
use tablepro_sync::api::transport::{Change, ChangeOp, ChangeOutcome, Proof, PushBatch, ServiceTransport, Transport};
use uuid::Uuid;

use crate::computer::Computer;
use crate::library::{Library, new};
use crate::rehearsal::Rehearsal;
use crate::stack::{end_plan, in_the_database, portal_answers};
use crate::team::{
    KeptOut, Step, check, check_unencrypted, contents, convert_to_the_end, convert_until_asked, decide, encryption,
    is_a_member, is_turned_away, keys, settle, shows, team_seen, version, went_up,
};

fn old_library() -> Library {
    let mut library = Library::new();
    let folder = library.add_folder("Reports", None);
    let inner = library.add_folder("Monthly", Some(folder));
    let production = library.add_full_connection("Production");
    for name in ["Orders", "Signups", "Refunds", "Churn", "Trials"] {
        library.add_query(name, Some(inner));
    }
    library.queries[0].keyword = Some("đơn".to_owned());
    library.queries[0].connection = Some(production);
    library
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a tablepro-cloud stack"]
async fn a_team_encrypts_the_library_it_has_and_reads_it_until_after_its_plan_ends() {
    // Boxed, since a step's future is larger than a test thread's stack likes.
    let mut team = Box::pin(Rehearsal::started(old_library())).await;
    Box::pin(before_encryption(&mut team)).await;
    Box::pin(encryption_is_turned_on(&team)).await;
    Box::pin(the_old_app_is_shut_out(&team)).await;
    Box::pin(chi_joins(&team)).await;
    Box::pin(two_people_edit(&mut team)).await;
    Box::pin(both_change_one_query(&mut team)).await;
    Box::pin(chi_is_removed(&mut team)).await;

    let mut lost = Vec::new();
    let held = team.version().await;
    let new = Box::pin(on_a_new_computer(&team, &team.ben)).await;
    lost.push((std::mem::replace(&mut team.ben, new), held));
    Box::pin(the_lost_computers_are_out(&mut team, &lost)).await;
    let held = team.version().await;
    let new = Box::pin(on_a_new_computer(&team, &team.ana)).await;
    lost.push((std::mem::replace(&mut team.ana, new), held));
    Box::pin(the_lost_computers_are_out(&mut team, &lost)).await;

    Box::pin(the_plan_ends(&mut team)).await;
}

async fn before_encryption(team: &mut Rehearsal) {
    team.old_app.is_let_in(team.team, &team.library.mark).await;
    let removed = team.library.queries[3].id;
    team.library.remove_query(removed);
    team.old_app.deletes_query(team.team, removed).await;
    deleted_in_the_portal(team).await;
    a_newer_app_adds_a_query(team).await;

    let largest = team.library.add_largest_query("Everything", 0);
    let saved = team
        .ana
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![new(team.library.query(largest).saved())])
        .await
        .expect("the largest query");
    went_up(&saved);
    let all = [&team.ana, &team.ben, &team.chi];
    check_unencrypted(team.team, &team.library, "the old app's library", &all).await;

    // Chi reads the connection and not its secrets, which went up sealed.
    let id = team.library.add_connection_with_secrets("Billing");
    let connection = team.library.connection(id).saved();
    let published = team
        .ana
        .sync()
        .publish_team_connections(team.team, vec![connection])
        .await
        .expect("a publish");
    went_up(&published);
    check_unencrypted(team.team, &team.library, "secrets", &[&team.ana, &team.ben]).await;
    settle(&[&team.chi]).await;
    let mut without_secrets = team.library.clone();
    for connection in &mut without_secrets.connections {
        connection.secrets.clear();
    }
    shows("secrets", team.team, &without_secrets, &[&team.chi]).await;
}

// The audit log keeps the name of what the portal deletes, until the encryption makes it forget.
async fn deleted_in_the_portal(team: &mut Rehearsal) {
    let query = team.library.queries[3].clone();
    let word = query.name.split('"').nth(1).expect("the name's own word").to_owned();
    team.library.remove_query(query.id);
    let path = format!(
        "DELETE /api/teams/{}/library/query/{}",
        ScopeName::Team(team.team).wire(),
        query.id.hyphenated()
    );
    let answers = portal_answers(&team.ana.browser, &[path]).await;
    assert!(answers[0].contains(" 204"), "{answers:?}");
    let found = in_the_database(std::slice::from_ref(&word)).await;
    assert!(found.contains(&format!("public.audit_events {word}")), "{found:?}");
}

// With a member this build does not know, through the sync protocol itself.
async fn a_newer_app_adds_a_query(team: &mut Rehearsal) {
    let id = team.library.add_query("Forecast", None);
    let query = team.library.queries.last_mut().expect("the query added");
    query.newer = [("from_a_newer_app".to_owned(), json!({"shown": ["注文", 1.5]}))]
        .into_iter()
        .collect();
    let fields = query.fields();
    let answer = team.ben.wire().scopes(None, Proof::None).await.expect("the scopes");
    let ScopesAnswer::Body { body, .. } = answer else {
        panic!("no scopes: {answer:?}");
    };
    let pushed = team
        .ben
        .wire()
        .push(PushBatch {
            scope: ScopeName::Team(team.team),
            epoch: Some(body.epoch),
            idempotency_key: Some(IdempotencyKey(Uuid::new_v4().to_string())),
            changes: vec![Change {
                kind: KindName::parse("library_query").expect("a kind"),
                record_id: id.hyphenated().to_string(),
                base: None,
                op: ChangeOp::Write {
                    patch: fields.clone(),
                    fields,
                },
                keep_replaced: false,
            }],
            proof: Proof::None,
        })
        .await
        .expect("the push");
    assert!(
        matches!(pushed.outcomes[..], [ChangeOutcome::Applied { .. }]),
        "{pushed:?}"
    );
}

async fn encryption_is_turned_on(team: &Rehearsal) {
    let (owner, id) = (&team.ana, team.team);
    let ready = owner.sync().team_encryption_readiness(id).await.expect("the readiness");
    assert!(matches!(ready.state, TeamEncryption::Off { .. }), "{ready:?}");
    assert_eq!(
        usize::try_from(ready.unsealed).ok(),
        Some(team.library.stored().len()),
        "{ready:?}"
    );
    assert_eq!(ready.people.len(), 1, "{ready:?}");
    let chi = &ready.people[0];
    assert_eq!(chi.account, team.chi.account_id());
    assert!(chi.reasons.contains(&TeamRiskReason::OldApp), "{chi:?}");
    assert!(chi.reasons.contains(&TeamRiskReason::NotConfirmed), "{chi:?}");

    let unnamed = owner
        .stepping_up(async || owner.sync().turn_on_team_encryption(id, Vec::new()).await)
        .await;
    assert_eq!(
        unnamed.expect_err("nobody was named").code(),
        "sync.team_library.not_ready"
    );
    let editor = team.ben.sync().turn_on_team_encryption(id, Vec::new()).await;
    assert_eq!(
        editor.expect_err("an editor asked").code(),
        "sync.team_library.not_owner"
    );
    owner.pass().await;
    assert!(matches!(encryption(owner, id).await, Some(TeamEncryption::Off { .. })));

    assert_eq!(team.turn_on().await.phase, TeamConversionPhase::Converting);
    team.old_app.is_shut_out("the start", id, &team.library).await;
    // No app shows a team's startup commands, so Ana is asked about them by name.
    let undecided = convert_until_asked(owner, id).await;
    assert_eq!(undecided.len(), 1, "{undecided:?}");
    let shown = undecided[0].connection.as_ref().expect("a connection");
    assert_eq!(
        shown.startup_commands.as_deref(),
        team.library.connections[0].settings["startupCommands"].as_str()
    );
    decide(owner, id, &undecided[0], true).await;
    convert_to_the_end(owner, id).await;
    check(
        id,
        &team.library,
        Step {
            name: "encrypted",
            reads: &[&team.ana, &team.ben],
            kept_out: &[KeptOut {
                computer: &team.chi,
                held: 0,
                lost: false,
            }],
        },
    )
    .await;
    let waiting = team_seen(&team.chi, id).await.expect("Chi is in the team");
    assert_eq!(waiting.access, Some(TeamAccess::WaitingForConfirmation));
}

async fn the_old_app_is_shut_out(team: &Rehearsal) {
    team.old_app.is_shut_out("encrypted", team.team, &team.library).await;

    let library = format!("/api/teams/{}/library", ScopeName::Team(team.team).wire());
    let query = team.library.queries[0].id.hyphenated().to_string();
    let answers = portal_answers(
        &team.ana.browser,
        &[
            format!("GET {library}"),
            format!("DELETE {library}/query/{query}"),
            format!("GET {library}/status"),
        ],
    )
    .await;
    assert_eq!(answers.len(), 3, "{answers:?}");
    for refused in &answers[..2] {
        assert!(
            refused.contains(" 409 ") && refused.contains("library_sealed"),
            "{refused}"
        );
    }
    assert!(answers[2].contains(" 200 "), "{answers:?}");
    assert!(
        answers.iter().all(|answer| !answer.contains(&team.library.mark)),
        "{answers:?}"
    );
}

async fn chi_joins(team: &Rehearsal) {
    team.confirm(&team.chi).await;
    let all = [&team.ana, &team.ben, &team.chi];
    check(
        team.team,
        &team.library,
        Step {
            name: "Chi confirmed",
            reads: &all,
            kept_out: &[],
        },
    )
    .await;
    is_a_member(&team.chi, team.team).await;
}

async fn two_people_edit(team: &mut Rehearsal) {
    let (first, second, third) = (
        team.library.queries[0].id,
        team.library.queries[3].id,
        team.library.queries[2].id,
    );
    assert!(!team.library.query(second).newer.is_empty());
    let production = team
        .library
        .connections
        .iter()
        .find(|connection| !connection.secrets.is_empty())
        .expect("the connection with secrets")
        .id;
    let anas = team.library.change_query(first);
    let bens = team.library.change_query(second);
    let folder = team.library.add_folder("Finance", None);
    let added = team.library.add_query("Invoices", Some(folder));
    let bens_folder = new(team.library.folders.last().expect("a folder").saved());
    let bens_query = new(team.library.query(added).saved());
    let (ana, ben) = (team.ana.sync(), team.ben.sync());
    let (anas, bens) = tokio::join!(
        ana.save_team_queries(team.team, Vec::new(), vec![anas]),
        ben.save_team_queries(team.team, vec![bens_folder], vec![bens, bens_query]),
    );
    went_up(&anas.expect("Ana's edit"));
    went_up(&bens.expect("Ben's edits"));

    let secrets = team.library.change_secrets(production);
    let gone = team.library.remove_query(third);
    let changed = team
        .ben
        .sync()
        .publish_team_connections(team.team, vec![secrets])
        .await
        .expect("new secrets");
    went_up(&changed);
    let removed = team
        .ana
        .sync()
        .remove_team_items(team.team, vec![gone])
        .await
        .expect("a deletion");
    went_up(&removed);
    let all = [&team.ana, &team.ben, &team.chi];
    check(
        team.team,
        &team.library,
        Step {
            name: "two people editing",
            reads: &all,
            kept_out: &[],
        },
    )
    .await;
}

// Ben changes a query offline that Ana changes meanwhile, and keeps their own.
async fn both_change_one_query(team: &mut Rehearsal) {
    let id = team.library.queries[0].id;
    let anas = team.library.variant(id);
    let bens = team.library.change_query(id);
    team.ben.wire().set_offline(true);
    let waits = team
        .ben
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![bens])
        .await
        .expect("an edit kept on Ben's computer");
    assert_eq!(waits.unsent, 1, "{waits:?}");
    let saved = team
        .ana
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![anas])
        .await
        .expect("Ana's edit");
    went_up(&saved);
    team.ben.wire().set_offline(false);
    team.ben.pass().await;
    let mut conflicts = team.ben.sync().conflicts().await.expect("the conflicts");
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    let conflict = conflicts.remove(0);
    team.ben
        .sync()
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
        .await
        .expect("Ben's own kept");
    let all = [&team.ben, &team.ana, &team.chi];
    check(
        team.team,
        &team.library,
        Step {
            name: "a conflict resolved",
            reads: &all,
            kept_out: &[],
        },
    )
    .await;
}

async fn chi_is_removed(team: &mut Rehearsal) {
    let held = team.version().await;
    team.remove_chi().await;
    settle(&[&team.ana, &team.ben]).await;
    let now = keys(&team.ana, team.team).await;
    assert!(!now.rotation_due, "{now:?}");
    assert_eq!(version(&team.ben, team.team).await, held + 1);
    assert_eq!(now.members.len(), 2, "{now:?}");

    write_under_the_new_key(team).await;
    check(
        team.team,
        &team.library,
        Step {
            name: "Chi removed",
            reads: &[&team.ana, &team.ben],
            kept_out: &[KeptOut {
                computer: &team.chi,
                held,
                lost: false,
            }],
        },
    )
    .await;
    is_turned_away(&team.chi, team.team).await;
}

// A key change seals nothing again, so what someone removed must not read is what the team writes after it.
async fn write_under_the_new_key(team: &mut Rehearsal) {
    let query = team.library.queries[0].id;
    let connection = team
        .library
        .connections
        .iter()
        .find(|connection| !connection.secrets.is_empty())
        .expect("the connection with secrets")
        .id;
    let query = team.library.change_query(query);
    let secrets = team.library.change_secrets(connection);
    let saved = team
        .ben
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![query])
        .await
        .expect("an edit");
    went_up(&saved);
    let changed = team
        .ana
        .sync()
        .publish_team_connections(team.team, vec![secrets])
        .await
        .expect("new secrets");
    went_up(&changed);
}

// `person`'s computer is gone and no other device of theirs can approve the new one, so the recovery key does. The
// account's keys change with it, and the team's after them. Answers the new computer.
async fn on_a_new_computer(team: &Rehearsal, person: &Computer) -> Computer {
    let before = team.version().await;
    let mut new = Computer::signed_in(&team.stack, &person.user, "New").await;
    new.open().await;
    new.pass().await;
    assert!(
        contents(&new, team.team).await.is_empty(),
        "a computer nobody approved reads the library"
    );
    new.recover(person).await;
    let teammate = if person.account_id() == team.ana.account_id() {
        &team.ben
    } else {
        &team.ana
    };
    settle(&[&new, teammate]).await;
    new.stepping_up(async || new.keys().remove_device_row(person.row().clone()).await)
        .await
        .expect("the lost computer removed");
    settle(&[&new, teammate]).await;
    for computer in [&new, teammate] {
        let now = keys(computer, team.team).await;
        assert!(!now.rotation_due && now.holder, "{now:?}");
        assert!(version(computer, team.team).await > before, "{now:?}");
    }
    new
}

async fn the_lost_computers_are_out(team: &mut Rehearsal, lost: &[(Computer, u32)]) {
    write_under_the_new_key(team).await;
    let kept_out: Vec<KeptOut<'_>> = lost
        .iter()
        .map(|(computer, held)| KeptOut {
            computer,
            held: *held,
            lost: true,
        })
        .collect();
    check(
        team.team,
        &team.library,
        Step {
            name: "a lost computer",
            reads: &[&team.ana, &team.ben],
            kept_out: &kept_out,
        },
    )
    .await;
    for (computer, _) in lost {
        let refused = computer.try_pass().await.expect_err("a removed computer still syncs");
        assert_eq!(refused.code(), "sync.signed_out", "{refused:?}");
    }
}

async fn the_plan_ends(team: &mut Rehearsal) {
    end_plan(&team.ana.user).await;
    settle(&[&team.ana, &team.ben]).await;
    let edit = team.library.variant(team.library.queries[0].id);
    let waits = team
        .ana
        .sync()
        .save_team_queries(team.team, Vec::new(), vec![edit])
        .await
        .expect("an edit kept on Ana's computer");
    assert_eq!(
        (waits.unsent, waits.problem.as_deref()),
        (1, Some("sync.team_library.pull_only")),
        "{waits:?}"
    );
    let status = team.ana.sync().team_scope_status().await.expect("the team's status");
    assert!(
        status.iter().any(|one| one.team == team.team && one.pull_only),
        "{status:?}"
    );
    team.ana
        .sync()
        .discard_team_edits(Some(team.team))
        .await
        .expect("the edit discarded");

    // Read again from the disk, and from the server.
    team.ben.crash_and_start(&team.stack).await;
    check(
        team.team,
        &team.library,
        Step {
            name: "the plan ended",
            reads: &[&team.ana, &team.ben],
            kept_out: &[KeptOut {
                computer: &team.chi,
                held: 1,
                lost: false,
            }],
        },
    )
    .await;
}
