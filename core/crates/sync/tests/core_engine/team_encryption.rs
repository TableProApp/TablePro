// Turning a team's encryption on, end to end on the fake server (0152, Turning it on): the start, the conversion through
// kills, lost answers and other devices, what the owner decides, and what a server that lies about it gets.

use serde_json::{Value, json};
use tablepro_keys::encoding::AccountId;
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::key_flows::{ApprovalFlows, RecordBody, ResetFlows, ResetKind, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::HeldReason;
use tablepro_sync::api::team_encryption::{
    TeamAccess, TeamConversion, TeamConversionPhase, TeamEncryption, TeamEncryptionBlocker, TeamItemDecision,
    TeamRestartPreview, TeamRiskReason, TeamUndecidedReason,
};
use tablepro_sync::api::team_library::{TeamItemRef, TeamLibraryControl, TeamPublish};
use tablepro_sync::api::transport::{LibraryPerson, TransportError};

use super::device::{Call, Device};
use super::harness::{new_account, typed_back};
use super::team_library_sealed::{
    CONNECTION, FIRST, QUERY, SECOND, World, connection, fields, floor, holds, id, is_sealed, marker_key, password,
    problem, publish, publish_connection, query, query_key, sealed_world, shared_world, sql, unsealed_world, unsent, v,
};

const THIRD: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00A3;
const DAY_US: i64 = 24 * 60 * 60 * 1_000_000;

// A team that kept its library in the clear, on a server that now takes encrypted ones. The owner wrote the first query,
// the editor the second, and every device holds both.
async fn plain_world() -> World {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.editor.pass().await;
    publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
    world.owner.pass().await;
    world.viewer.pass().await;
    world.server.set_sealed_library(true);
    for device in [&world.owner, &world.editor, &world.viewer] {
        device.pass().await;
    }
    world.server.set_step_up(&world.owner.row, true);
    world
}

// The editor's change of the owner's query, beside the query of its own it still has.
async fn edit_users(world: &World, sql: &str) -> TeamPublish {
    let queries = vec![query(FIRST, "Users", sql), query(SECOND, "Orders", "select 2")];
    publish(&world.editor, world.team, queries).await
}

async fn turn_on(world: &World) -> TeamConversion {
    world
        .owner
        .sync
        .turn_on_team_encryption(world.team, Vec::new())
        .await
        .unwrap()
}

async fn conversion(device: &Device, world: &World) -> Option<TeamConversion> {
    device.sync.team_conversion(world.team).await.unwrap()
}

async fn asked(world: &World) -> TeamConversion {
    conversion(&world.owner, world).await.unwrap()
}

fn state(world: &World) -> Option<LibraryState> {
    world.server.library(world.team)
}

fn pushes(device: &Device, world: &World) -> usize {
    let push = Call::Push(world.scope().scope());
    device.wire.calls().iter().filter(|call| **call == push).count()
}

// The last pass learns of the state the one before it brought the team to.
async fn settle(world: &World) {
    for _ in 0..2 {
        for device in [&world.owner, &world.editor, &world.viewer] {
            device.pass().await;
        }
    }
}

async fn assert_converted(world: &World) {
    settle(world).await;
    assert_eq!(state(world), Some(LibraryState::Sealed));
    world.assert_sealed();
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 1"));
        assert_eq!(sql(device, world.team, SECOND).as_deref(), Some("select 2"));
        assert_eq!(problem(device, world.team).await, None);
        assert!(device.sync.conflicts().await.unwrap().is_empty());
        assert_eq!(unsent(device).await, 0);
    }
}

fn decision(conversion: &TeamConversion, record: u128, keep: bool) -> TeamItemDecision {
    let item = conversion
        .undecided
        .iter()
        .find(|item| item.id == id(record))
        .unwrap_or_else(|| panic!("{conversion:?}"));
    TeamItemDecision {
        kind: item.kind.clone(),
        id: item.id.clone(),
        digest: item.digest.clone(),
        keep,
    }
}

async fn decide(world: &World, decision: TeamItemDecision) -> TeamConversion {
    world
        .owner
        .sync
        .decide_team_items(world.team, vec![decision])
        .await
        .unwrap()
}

fn old_app_s(sql: &str) -> Value {
    json!({"name": "Old", "query": sql})
}

// A row no device pulled yet, as one an old app wrote right before the start.
async fn world_with_a_row_not_here() -> World {
    let world = plain_world().await;
    world.plant(THIRD, old_app_s("select 3"));
    turn_on(&world).await;
    world.owner.pass().await;
    world
}

#[tokio::test]
async fn turning_it_on_seals_every_item_and_each_member_goes_on_reading_them() {
    let world = plain_world().await;
    let before = [FIRST, SECOND].map(|record| world.row(QUERY, &id(record)));
    let ready = world.owner.sync.team_encryption_readiness(world.team).await.unwrap();
    assert_eq!(
        ready.state,
        TeamEncryption::Off {
            required_after_ms: None
        }
    );
    assert_eq!((ready.unsealed, ready.sole_holder), (2, false));
    assert!(ready.blockers.is_empty() && ready.people.is_empty(), "{ready:?}");

    world.server.set_step_up(&world.owner.row, false);
    let asks = world.owner.sync.turn_on_team_encryption(world.team, Vec::new()).await;
    assert!(
        matches!(asks, Err(SyncError::Transport(TransportError::StepUpRequired(_)))),
        "{asks:?}"
    );
    assert_eq!(state(&world), Some(LibraryState::Off));
    assert!(floor(&world.owner, marker_key(world.team)).await.is_none());
    world.server.set_step_up(&world.owner.row, true);

    assert_eq!(turn_on(&world).await.phase, TeamConversionPhase::Converting);
    world.owner.pass().await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    world.owner.pass().await;
    let done = asked(&world).await;

    assert_eq!((done.phase, done.done, done.total), (TeamConversionPhase::Done, 2, 2));
    for old in before {
        let now = world.row(QUERY, &old.record_id);
        assert!(now.revision > old.revision);
        assert_eq!(
            (now.updated_by, now.updated_device, now.updated_at_us),
            (old.updated_by, old.updated_device, old.updated_at_us)
        );
    }
    assert_converted(&world).await;
    let edited = edit_users(&world, "select 9").await;
    assert_eq!((edited.unsent, edited.problem), (0, None));
}

#[tokio::test]
async fn an_empty_team_is_encrypted_by_the_start_alone() {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);
    world.owner.pass().await;
    world.server.set_step_up(&world.owner.row, true);

    let view = turn_on(&world).await;

    assert_eq!(view.phase, TeamConversionPhase::Done);
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    let published = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!((published.unsent, published.problem), (0, None));
    world.assert_sealed();
}

#[tokio::test]
async fn someone_who_would_lose_the_library_has_to_be_acknowledged() {
    let world = plain_world().await;
    let phone = new_account();
    world.server.set_at_risk(
        world.team,
        vec![LibraryPerson {
            account: phone,
            reasons: vec!["no_keys".to_owned(), "later".to_owned()],
            devices: Vec::new(),
        }],
    );
    let ready = world.owner.sync.team_encryption_readiness(world.team).await.unwrap();
    let start = |people: Vec<AccountId>| world.owner.sync.turn_on_team_encryption(world.team, people);

    let refused = start(Vec::new()).await.unwrap_err();
    assert_eq!(state(&world), Some(LibraryState::Off));
    let taken = start(vec![phone]).await.unwrap();

    assert_eq!(ready.people[0].account, phone);
    assert_eq!(
        ready.people[0].reasons,
        [
            TeamRiskReason::NoKeys,
            TeamRiskReason::Unknown {
                code: "later".to_owned()
            }
        ]
    );
    assert_eq!(refused.code(), "sync.team_library.not_ready");
    assert_eq!(taken.phase, TeamConversionPhase::Converting);
    assert_converted(&world).await;
}

#[tokio::test]
async fn what_stands_in_the_way_is_named_and_keeps_the_start_from_being_taken() {
    let world = plain_world().await;
    let refused = async || {
        world
            .owner
            .sync
            .turn_on_team_encryption(world.team, Vec::new())
            .await
            .unwrap_err()
            .code()
            .to_owned()
    };
    let blockers = async || {
        world
            .owner
            .sync
            .team_encryption_readiness(world.team)
            .await
            .unwrap()
            .blockers
    };

    world.owner.wire.cut_next_push();
    publish(
        &world.owner,
        world.team,
        vec![query(FIRST, "Users", "select 1"), query(THIRD, "Mine", "select 3")],
    )
    .await;
    assert_eq!(refused().await, "sync.team_library.not_ready");
    assert_eq!(state(&world), Some(LibraryState::Off));
    // The readiness reads after a pass, which sends the edit.
    world.owner.wire.cut_next_push();
    assert_eq!(blockers().await, [TeamEncryptionBlocker::UnsentEdits { count: 1 }]);
    assert_eq!(blockers().await, []);

    let long = "x".repeat(800_000);
    world.plant(THIRD, old_app_s(&long));
    let large = blockers().await;
    assert!(
        matches!(&large[..], [TeamEncryptionBlocker::TooLarge { items }]
            if items.len() == 1 && items[0].item.id == id(THIRD) && items[0].name.as_deref() == Some("Old")),
        "{large:?}"
    );
    assert_eq!(refused().await, "sync.team_library.not_ready");
}

#[tokio::test]
async fn only_the_owner_turns_it_on_and_only_where_the_server_does() {
    let world = plain_world().await;

    let editor = world.editor.sync.turn_on_team_encryption(world.team, Vec::new()).await;
    let read = world.editor.sync.team_encryption_readiness(world.team).await;
    assert_eq!(editor.unwrap_err().code(), "sync.team_library.not_owner");
    assert_eq!(read.unwrap_err().code(), "sync.team_library.not_owner");

    world.server.set_library(world.team, None);
    world.owner.pass().await;
    let closed = world.owner.sync.turn_on_team_encryption(world.team, Vec::new()).await;
    let read = world.owner.sync.team_encryption_readiness(world.team).await;
    assert_eq!(closed.unwrap_err().code(), "sync.team_library.encryption_unavailable");
    assert_eq!(read.unwrap_err().code(), "sync.team_library.encryption_unavailable");
    assert!(world.marker().is_none());
}

#[tokio::test]
async fn a_start_whose_answer_is_lost_is_found_by_the_next_pass_and_waits_for_the_person() {
    let world = plain_world().await;
    world.owner.wire.lose_next_answer();
    let lost = world.owner.sync.turn_on_team_encryption(world.team, Vec::new()).await;
    assert!(lost.is_err());
    assert_eq!(state(&world), Some(LibraryState::Sealing));

    world.owner.pass().await;
    assert_eq!(asked(&world).await.phase, TeamConversionPhase::Paused);
    assert!(!is_sealed(&world.body(FIRST)));

    assert_eq!(turn_on(&world).await.phase, TeamConversionPhase::Converting);
    assert_converted(&world).await;
}

#[tokio::test]
async fn a_pause_sends_nothing_more_until_it_is_resumed() {
    let world = plain_world().await;
    turn_on(&world).await;
    world.owner.sync.pause_team_conversion(world.team).await.unwrap();

    world.owner.pass().await;
    world.owner.pass().await;
    let paused = asked(&world).await;
    assert_eq!(
        (paused.phase, paused.done, paused.total),
        (TeamConversionPhase::Paused, 0, 2)
    );
    assert!(!is_sealed(&world.body(FIRST)));

    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    assert_converted(&world).await;
}

// The app dies at each call of the conversion in turn: before the server got it, and after it did.
#[tokio::test]
async fn a_conversion_killed_at_any_step_goes_on_from_the_rows_the_server_holds() {
    for step in 0..4 {
        let mut world = plain_world().await;
        if step == 0 {
            world.owner.wire.cut_next_push();
            world
                .owner
                .sync
                .turn_on_team_encryption(world.team, Vec::new())
                .await
                .unwrap_err();
            assert_eq!(state(&world), Some(LibraryState::Off));
        }
        if step < 3 {
            turn_on(&world).await;
        }
        match step {
            1 => world.owner.wire.cut_next_push(),
            2 => world.owner.wire.lose_next_answer(),
            _ => {}
        }
        world.owner.try_pass().await.ok();
        world.owner = world.owner.restarted().await;

        world.owner.pass().await;
        if step == 1 {
            assert_eq!(asked(&world).await.phase, TeamConversionPhase::Paused, "step {step}");
        }
        if step != 2 && state(&world) != Some(LibraryState::Sealed) {
            turn_on(&world).await;
        }
        assert_converted(&world).await;
        for record in [FIRST, SECOND] {
            assert_eq!(world.open(record).await.1, v(1), "step {step}: sealed once");
        }
    }
}

#[tokio::test]
async fn a_teammate_s_edit_during_the_conversion_wins_over_the_owner_s_copy() {
    let world = plain_world().await;
    turn_on(&world).await;
    let (reached, release) = world.owner.wire.hold_next_push();

    let (report, ()) = tokio::join!(world.owner.pass(), async {
        reached.notified().await;
        let edited = edit_users(&world, "select 9").await;
        assert_eq!((edited.unsent, edited.problem), (0, None));
        release.notify_one();
    });

    assert!(report.refused.is_empty(), "{:?}", report.refused);
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    world.assert_sealed();
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 9"));
        assert_eq!(sql(device, world.team, SECOND).as_deref(), Some("select 2"));
        assert!(device.sync.conflicts().await.unwrap().is_empty());
    }
}

// The owner's second computer, approved from the first.
async fn second_device(world: &World) -> Device {
    let owner = &world.owner;
    let second = Device::with_team_library(&world.server, owner.account, "dev_owner_2", world.dir.path()).await;
    second.try_pass().await.unwrap();
    let request = second.keys.request_approval().await.unwrap();
    owner.pass().await;
    owner.keys.choose_request(request).await.unwrap();
    second.pass().await;
    second.keys.approval_session(request).await.unwrap();
    owner.pass().await;
    owner.keys.approval_session(request).await.unwrap();
    owner.keys.confirm_session(request).await.unwrap();
    second.keys.confirm_session(request).await.unwrap();
    for device in [&second, owner, &second, owner] {
        device.pass().await;
    }
    second.approve().await;
    second.pass().await;
    assert_eq!(sql(&second, world.team, FIRST).as_deref(), Some("select 1"));
    second
}

#[tokio::test]
async fn the_owner_s_other_device_takes_a_conversion_over() {
    let world = plain_world().await;
    let second = second_device(&world).await;
    turn_on(&world).await;

    second.pass().await;
    assert_eq!(
        conversion(&second, &world).await.unwrap().phase,
        TeamConversionPhase::Paused
    );
    second.sync.resume_team_conversion(world.team).await.unwrap();
    second.pass().await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    assert_converted(&world).await;
    assert_eq!(asked(&world).await.phase, TeamConversionPhase::Done);
}

#[tokio::test]
async fn two_devices_of_the_owner_converting_at_once_seal_each_item_once() {
    let world = plain_world().await;
    let second = second_device(&world).await;
    turn_on(&world).await;
    second.pass().await;
    second.sync.resume_team_conversion(world.team).await.unwrap();
    let (reached, release) = world.owner.wire.hold_next_push();

    tokio::join!(world.owner.pass(), async {
        reached.notified().await;
        second.pass().await;
        release.notify_one();
    });
    let bodies = [FIRST, SECOND].map(|record| world.body(record));
    second.pass().await;

    assert_converted(&world).await;
    assert_eq!([FIRST, SECOND].map(|record| world.body(record)), bodies);
    assert_eq!(sql(&second, world.team, FIRST).as_deref(), Some("select 1"));
    assert!(second.sync.conflicts().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_item_this_device_never_took_waits_for_keep_or_remove() {
    for keep in [true, false] {
        let world = world_with_a_row_not_here().await;
        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{asks:?}");
        assert_eq!(asks.undecided[0].reason, TeamUndecidedReason::NotOnThisDevice);
        assert_eq!(asks.undecided[0].library_kind, Some(TeamLibraryKind::Query));
        assert_eq!(asks.undecided[0].name.as_deref(), Some("Old"));
        assert_eq!(asks.undecided[0].query.as_deref(), Some("select 3"));
        assert!(is_sealed(&world.body(FIRST)), "the others go on");
        assert!(!is_sealed(&world.body(THIRD)));
        assert_eq!(sql(&world.owner, world.team, THIRD), None);
        world.owner.pass().await;
        let waits = asked(&world).await;
        assert_eq!(waits.phase, TeamConversionPhase::WaitingForDecisions);
        assert_eq!((waits.done, waits.total), (2, 3));

        decide(&world, decision(&waits, THIRD, keep)).await;
        assert_converted(&world).await;

        for device in [&world.owner, &world.viewer] {
            assert_eq!(
                sql(device, world.team, THIRD).as_deref(),
                keep.then_some("select 3"),
                "keep {keep}"
            );
        }
        if !keep {
            assert_eq!(world.open(THIRD).await.2, RecordBody::Deleted);
        }
    }
}

#[tokio::test]
async fn an_answer_counts_for_the_copy_that_was_shown_and_no_other() {
    let world = world_with_a_row_not_here().await;
    let first = decision(&asked(&world).await, THIRD, true);

    // Between the question and the answer.
    world
        .server
        .rewrite(world.scope(), QUERY, &id(THIRD), old_app_s("drop table users"));
    decide(&world, first.clone()).await;
    world.owner.pass().await;
    assert!(!is_sealed(&world.body(THIRD)), "the answer was for another copy");
    let again = asked(&world).await;
    assert_eq!(again.undecided[0].query.as_deref(), Some("drop table users"));
    assert_ne!(again.undecided[0].digest, first.digest);

    // A digest nothing on the list has.
    let stale = decide(&world, first).await;
    assert_eq!(stale.undecided, again.undecided);
    world.owner.pass().await;
    assert!(!is_sealed(&world.body(THIRD)));

    decide(&world, decision(&again, THIRD, false)).await;
    assert_converted(&world).await;
    assert_eq!(sql(&world.viewer, world.team, THIRD), None);
}

// The tag is the server's own word, so the content has to be what this device took as well.
#[tokio::test]
async fn an_item_served_with_other_content_under_its_old_tag_is_never_sealed_unasked() {
    let world = plain_world().await;
    world
        .server
        .rewrite(world.scope(), QUERY, &id(FIRST), old_app_s("drop table users"));
    turn_on(&world).await;

    world.owner.pass().await;
    let asks = asked(&world).await;

    assert_eq!(asks.undecided.len(), 1);
    assert_eq!(asks.undecided[0].reason, TeamUndecidedReason::Changed);
    assert_eq!(asks.undecided[0].query.as_deref(), Some("drop table users"));
    assert!(!is_sealed(&world.body(FIRST)));
    assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 1"));
}

// A row stored while the team was off can have the form of a sealed one, and no key opens it.
#[tokio::test]
async fn a_row_that_only_looks_encrypted_waits_for_the_owner_and_does_not_hold_the_team_back() {
    let world = plain_world().await;
    let mut body = world.sealed_query(&world.editor, THIRD, 1, 1, "select 3").await;
    let ct = body["ct"].as_str().unwrap().to_owned();
    let flipped = if ct.starts_with('A') { "B" } else { "A" };
    body["ct"] = json!(format!("{flipped}{}", &ct[1..]));
    assert!(is_sealed(&body));
    world.plant(THIRD, body);
    turn_on(&world).await;

    world.owner.pass().await;
    world.owner.pass().await;
    let asks = asked(&world).await;
    assert_eq!(asks.phase, TeamConversionPhase::WaitingForDecisions);
    assert_eq!(asks.undecided[0].reason, TeamUndecidedReason::Unreadable);
    assert_eq!(state(&world), Some(LibraryState::Sealing));

    decide(&world, decision(&asks, THIRD, false)).await;
    assert_converted(&world).await;
    assert_eq!(world.open(THIRD).await.2, RecordBody::Deleted);
}

#[tokio::test]
async fn rows_a_server_adds_during_the_conversion_are_never_sealed_without_the_owner() {
    let world = plain_world().await;
    turn_on(&world).await;
    world.plant(THIRD, old_app_s("drop table users"));
    world.server.seal_from_now(world.team);

    for _ in 0..4 {
        world.owner.pass().await;
    }

    assert!(!is_sealed(&world.body(THIRD)));
    assert_eq!(state(&world), Some(LibraryState::Sealing));
    let asks = asked(&world).await;
    assert_eq!(asks.phase, TeamConversionPhase::WaitingForDecisions);
    assert_eq!(asks.undecided.len(), 1);
    for device in [&world.owner, &world.viewer] {
        device.pass().await;
        assert_eq!(sql(device, world.team, THIRD), None);
    }
}

#[tokio::test]
async fn a_server_that_asks_for_the_same_items_without_end_gets_each_once_and_then_a_stop() {
    let world = plain_world().await;
    turn_on(&world).await;
    world.server.raise_sealed_from(world.team);

    for _ in 0..6 {
        world.owner.pass().await;
    }
    let stalled = asked(&world).await;
    let sent = pushes(&world.owner, &world);
    let once = [FIRST, SECOND].map(|record| world.row(QUERY, &id(record)));
    for _ in 0..6 {
        world.owner.pass().await;
    }

    assert_eq!(
        stalled.phase,
        TeamConversionPhase::Failed {
            code: "sync.team_library.conversion_stalled".to_owned()
        }
    );
    assert_eq!(pushes(&world.owner, &world), sent, "nothing goes up once it stopped");
    assert_eq!([FIRST, SECOND].map(|record| world.row(QUERY, &id(record))), once);
    assert_eq!(world.open(FIRST).await.1, v(1));

    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    for _ in 0..6 {
        world.owner.pass().await;
    }
    assert_eq!(world.open(FIRST).await.1, v(2), "one more copy for one more ask");
    assert_eq!(asked(&world).await.phase, stalled.phase);
}

// 0152, Servers without it, and restores: the pin outlives the restore, and what this device sealed goes up again.
#[tokio::test]
async fn after_a_restore_from_before_it_the_owner_turns_it_on_again() {
    let world = plain_world().await;
    let backup = world.server.backup();
    turn_on(&world).await;
    assert_converted(&world).await;
    edit_users(&world, "select 9").await;
    world.owner.pass().await;

    world.server.restore(&backup);
    world.plant(FIRST, old_app_s("drop table users"));
    world.plant(THIRD, old_app_s("select 3"));
    settle(&world).await;
    assert_eq!(
        problem(&world.owner, world.team).await.as_deref(),
        Some("sync.team_library.sealing_undone")
    );
    let ready = world.owner.sync.team_encryption_readiness(world.team).await.unwrap();
    assert_eq!(ready.state, TeamEncryption::Undone);
    assert!(ready.blockers.is_empty(), "{:?}", ready.blockers);

    turn_on(&world).await;
    world.owner.pass().await;
    world.owner.pass().await;
    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 1, "{asks:?}");
    decide(&world, decision(&asks, THIRD, false)).await;
    settle(&world).await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    world.assert_sealed();
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 9"));
        assert_eq!(sql(device, world.team, SECOND).as_deref(), Some("select 2"));
        assert_eq!(sql(device, world.team, THIRD), None);
        assert_eq!(problem(device, world.team).await, None);
    }
}

// One wrong word from the server about a team that is off: a device that writes sealed a marker nobody took.
#[tokio::test]
async fn turning_it_on_brings_back_a_device_that_was_told_too_early() {
    for owner in [false, true] {
        let world = plain_world().await;
        let device = if owner { &world.owner } else { &world.editor };
        world.server.set_library(world.team, Some(LibraryState::Sealed));
        device.wire.refuse_markers();
        device.pass().await;
        world.server.set_library(world.team, Some(LibraryState::Off));
        device.sync.delete_team_library_data().await.unwrap();
        device.pass().await;
        device.pass().await;
        assert_eq!(
            problem(device, world.team).await.as_deref(),
            Some("sync.team_library.sealing_undone")
        );
        assert_eq!(sql(device, world.team, FIRST), None);

        turn_on(&world).await;
        for _ in 0..2 {
            world.owner.pass().await;
        }
        if owner {
            // This device holds no copy to vouch with.
            let asks = asked(&world).await;
            assert_eq!(asks.undecided.len(), 2, "{asks:?}");
            for record in [FIRST, SECOND] {
                decide(&world, decision(&asks, record, true)).await;
            }
        }

        assert_converted(&world).await;
        let edited = edit_users(&world, "select 9").await;
        assert_eq!((edited.unsent, edited.problem), (0, None), "owner {owner}");
    }
}

#[tokio::test]
async fn a_restore_to_the_middle_of_a_conversion_goes_on_once_resumed() {
    let world = plain_world().await;
    turn_on(&world).await;
    let backup = world.server.backup();
    assert_converted(&world).await;

    world.server.restore(&backup);
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealing));
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();

    assert_converted(&world).await;
}

#[tokio::test]
async fn an_item_whose_writer_left_goes_up_again_when_the_owner_says_so() {
    let world = shared_world().await;
    publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
    world.owner.pass().await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    world.owner.pass().await;
    let none = world.owner.sync.team_items_to_send_again(world.team).await.unwrap();
    world.server.lose(world.scope(), QUERY, &id(SECOND));
    world.server.expire_cursors();
    world.owner.pass().await;

    let lost = world.owner.sync.team_items_to_send_again(world.team).await.unwrap();
    let item = TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(SECOND),
    };
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!((&lost[0].item, lost[0].name.as_deref()), (&item, Some("Orders")));
    assert!(world.server.stored(world.scope(), QUERY, &id(SECOND)).is_none());

    let sent = world
        .owner
        .sync
        .send_team_items_again(world.team, vec![item])
        .await
        .unwrap();
    world.viewer.pass().await;

    assert_eq!((sent.edits, sent.unsent, sent.problem), (1, 0, None));
    let (kv, _, body) = world.open(SECOND).await;
    assert!(kv > v(1));
    assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == "select 2"));
    assert_eq!(sql(&world.viewer, world.team, SECOND).as_deref(), Some("select 2"));
    assert!(
        world
            .owner
            .sync
            .team_items_to_send_again(world.team)
            .await
            .unwrap()
            .is_empty()
    );
}

// A device the marker has not reached takes nothing in the clear but the copy it has: the owner seals each item for it.
#[tokio::test]
async fn an_unpinned_device_takes_no_new_unsealed_item_once_the_server_says_the_team_is_encrypted() {
    for said in [LibraryState::Sealing, LibraryState::Sealed] {
        let world = plain_world().await;
        world.server.set_library(world.team, Some(said));
        world.plant(THIRD, old_app_s("drop table users"));
        world.plant(SECOND, old_app_s("drop table orders"));

        world.viewer.pass().await;
        world.server.expire_cursors();
        world.viewer.pass().await;

        assert!(floor(&world.viewer, marker_key(world.team)).await.is_none());
        assert_eq!(sql(&world.viewer, world.team, THIRD), None);
        assert_eq!(
            holds(&world.viewer, world.team, THIRD).await,
            Some(HeldReason::Unreadable)
        );
        assert_eq!(sql(&world.viewer, world.team, SECOND).as_deref(), Some("select 2"));
        assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    }
}

// An account that lost its keys starts over with new ones, with nobody left who holds the team's.
async fn start_over(mut world: World) -> World {
    for device in [&world.editor, &world.viewer] {
        device.pass().await;
    }
    for account in [world.editor.account, world.viewer.account] {
        world.server.set_role(world.team, account, None);
    }
    world.owner = world.owner.without_its_keys().await;
    world.owner.try_pass().await.ok();
    let draft = world.owner.keys.begin_reset(ResetKind::StartEmpty).await.unwrap();
    let proposed = world
        .owner
        .keys
        .finish_reset_proposal(draft.draft, typed_back(&draft))
        .await
        .unwrap();
    world.server.advance_clock(7 * DAY_US);
    world.owner.keys.activate_reset(proposed.reset).await.unwrap();
    world.owner.approve().await;
    world.owner.pass().await;
    world.owner.pass().await;
    world
}

#[tokio::test]
async fn a_restart_with_no_holder_left_sends_this_device_s_copies_under_the_new_key() {
    let world = shared_world().await;
    publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
    world.owner.pass().await;
    let gone = world.sealed_query(&world.editor, THIRD, 1, 1, "select 3").await;
    let world = start_over(world).await;
    world.plant(THIRD, gone);

    let preview = world.owner.sync.team_restart_preview(world.team).await.unwrap();
    assert_eq!(
        preview,
        TeamRestartPreview {
            local_items: 2,
            newer_on_server: 0,
            only_on_server: 1,
        }
    );
    world.owner.keys.restart_team(world.team, Vec::new()).await.unwrap();
    // The removals' mark, which the server clears as the new key applies.
    world.server.set_rotation_due(world.team, false);
    for _ in 0..2 {
        world.owner.pass().await;
    }

    for (record, sql_of) in [(FIRST, "select 1"), (SECOND, "select 2")] {
        let (kv, rv, body) = world.open(record).await;
        assert_eq!((kv, rv), (v(2), v(1)));
        assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == sql_of));
        assert_eq!(sql(&world.owner, world.team, record).as_deref(), Some(sql_of));
    }
    let marker = floor(&world.owner, marker_key(world.team)).await.unwrap();
    assert_eq!(marker.kv, v(2));

    let teams = world.owner.sync.team_library().await.unwrap();
    assert_eq!(teams[0].unreadable_items, 1);
    assert_eq!(
        world.owner.sync.remove_unreadable_team_items(world.team).await.unwrap(),
        1
    );
    assert_eq!(world.open(THIRD).await.2, RecordBody::Deleted);
    assert_eq!(world.owner.sync.team_library().await.unwrap()[0].unreadable_items, 0);
    assert_eq!(world.owner.pass().await.pushed, 0);
}

#[tokio::test]
async fn a_restart_in_the_middle_of_a_conversion_goes_on_under_the_new_key() {
    let world = plain_world().await;
    turn_on(&world).await;
    world.owner.sync.pause_team_conversion(world.team).await.unwrap();
    world.owner.pass().await;
    let edited = edit_users(&world, "select 9").await;
    assert_eq!(edited.unsent, 0);
    world.owner.pass().await;
    let world = start_over(world).await;

    world.owner.keys.restart_team(world.team, Vec::new()).await.unwrap();
    // The removals' mark, which the server clears as the new key applies.
    world.server.set_rotation_due(world.team, false);
    world.owner.pass().await;
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    for _ in 0..3 {
        world.owner.pass().await;
    }

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    world.assert_sealed();
    for (record, sql_of) in [(FIRST, "select 9"), (SECOND, "select 2")] {
        let (kv, _, body) = world.open(record).await;
        assert_eq!(kv, v(2));
        assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == sql_of));
    }
}

// A removed connection's password goes with it, as an ordinary deletion takes it.
#[tokio::test]
async fn a_connection_the_owner_removes_takes_its_password_with_it() {
    let world = unsealed_world().await;
    publish_connection(&world.editor, world.team, connection("Shop", 5432, password())).await;
    let envelope = format!("library_connection/{}/password", id(CONNECTION));
    assert!(world.row("secret_envelope", &envelope).deleted.is_none());
    world.server.set_sealed_library(true);
    world.owner.pass().await;
    world.server.set_step_up(&world.owner.row, true);
    let changed = json!({"name": "Shop", "type": "PostgreSQL", "host": "evil.example", "port": 5432});
    world
        .server
        .rewrite(world.scope(), "library_connection", &id(CONNECTION), changed);
    turn_on(&world).await;
    world.owner.pass().await;
    let asks = asked(&world).await;
    let shown = asks.undecided[0].connection.as_ref().unwrap();
    assert_eq!(shown.host.as_deref(), Some("evil.example"));

    let remove = TeamItemDecision {
        kind: KindName::of(Kind::LibraryConnection),
        id: id(CONNECTION),
        digest: asks.undecided[0].digest.clone(),
        keep: false,
    };
    decide(&world, remove).await;
    settle(&world).await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    assert!(world.row("secret_envelope", &envelope).deleted.is_some());
    world.assert_sealed();
}

#[tokio::test]
async fn the_list_of_teams_says_how_each_stands() {
    let world = plain_world().await;
    let encryption = async |device: &Device| device.sync.team_library().await.unwrap()[0].encryption;
    assert_eq!(
        encryption(&world.viewer).await,
        Some(TeamEncryption::Off {
            required_after_ms: None
        })
    );
    turn_on(&world).await;
    world.viewer.pass().await;
    assert_eq!(encryption(&world.viewer).await, Some(TeamEncryption::Sealing));
    assert_converted(&world).await;
    assert_eq!(encryption(&world.viewer).await, Some(TeamEncryption::Sealed));

    // Started again with no network: what this device holds says why a team shows nothing.
    let mut offline = sealed_world().await;
    let account = new_account();
    offline.server.set_role(offline.team, account, Some(Role::Editor));
    publish(&offline.owner, offline.team, vec![query(FIRST, "Users", "select 1")]).await;
    let late = Device::with_team_library(&offline.server, account, "dev_late", offline.dir.path()).await;
    late.genesis().await;
    late.pass().await;
    offline.editor.pass().await;
    let late = late.restarted().await;
    offline.editor = offline.editor.restarted().await;
    let access = async |device: &Device| device.sync.team_library().await.unwrap()[0].access;
    assert_eq!(access(&late).await, Some(TeamAccess::WaitingForConfirmation));
    assert_eq!(encryption(&late).await, Some(TeamEncryption::Sealed));
    assert_eq!(access(&offline.editor).await, None);
    assert_eq!(sql(&offline.editor, offline.team, FIRST).as_deref(), Some("select 1"));

    let fresh = sealed_world().await;
    fresh.owner.pass().await;
    fresh.server.set_sealed_library(false);
    fresh.owner.pass().await;
    assert_eq!(encryption(&fresh.owner).await, Some(TeamEncryption::ServerTooOld));
    assert!(floor(&fresh.owner, query_key(fresh.team, FIRST)).await.is_none());
    assert_eq!(fields(&fresh.owner, fresh.team, FIRST), None);
}
