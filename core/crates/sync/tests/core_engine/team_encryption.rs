// Turning a team's encryption on, end to end on the fake server (0152, Turning it on): the start, the conversion through
// kills, lost answers and other devices, what the owner decides, and what a server that lies about it gets.

use std::collections::BTreeSet;

use secrecy::SecretString;
use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, uuid_to_wire};
use tablepro_keys::keys::ScopeKey;
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, PassReason, SyncControl};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{KindName, ScopeName};
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, ApprovalFlows, DeviceFlows, NextVersionWait, OpenedRecord, RecordBody, RecordToOpen,
    ResetFlows, ResetKind, ShownAs, TeamFlows, VaultKeyAt,
};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{HeldReason, KeyVersionState, Row, RowKey, RowRange, StoppedCause, Table};
use tablepro_sync::api::team_encryption::{
    TeamAccess, TeamConversion, TeamConversionPhase, TeamEncryption, TeamEncryptionBlocker, TeamItemDecision,
    TeamRestartPreview, TeamRiskReason, TeamUndecidedReason,
};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMoved, SecretsLeftOut, TeamItemRef, TeamLibraryControl, TeamPublish, TeamSecret, TeamSecrets,
    UnsentState,
};
use tablepro_sync::api::transport::{LibraryPerson, RejectedCode, TransportError};

use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::{Call, Device};
use super::envelope_life::{answer, clearing, copies_here, envelope, password_lives, passwords, remove};
use super::harness::{new_account, typed_back};
use super::team_library_sealed::{
    CONNECTION, FIRST, LIBRARY_CONNECTION, QUERY, SECOND, World, approve_all, connection, fields, floor, holds, id,
    is_sealed, joined, marker_key, moving, password, port, problem, publish, publish_connection, query, query_key,
    sealed_world, shared_world, sql, unsealed_world, unsent, v,
};
use super::team_recovers::Lost;
use super::vaults::mina;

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

pub(super) async fn turn_on(world: &World) -> TeamConversion {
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

pub(super) fn state(world: &World) -> Option<LibraryState> {
    world.server.library(world.team)
}

pub(super) fn pushes(device: &Device, world: &World) -> usize {
    let push = Call::Push(world.scope().scope());
    device.wire.calls().iter().filter(|call| **call == push).count()
}

// The last pass learns of the state the one before it brought the team to.
pub(super) async fn settle(world: &World) {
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
    let item = conversion.undecided.iter().find(|item| item.id == id(record)).unwrap();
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
    approve_second(world, &second).await;
    assert_eq!(sql(&second, world.team, FIRST).as_deref(), Some("select 1"));
    second
}

async fn approve_second(world: &World, second: &Device) {
    let owner = &world.owner;
    let request = second.keys.request_approval().await.unwrap();
    owner.pass().await;
    owner.keys.choose_request(request).await.unwrap();
    second.pass().await;
    second.keys.approval_session(request).await.unwrap();
    owner.pass().await;
    owner.keys.approval_session(request).await.unwrap();
    owner.keys.confirm_session(request).await.unwrap();
    second.keys.confirm_session(request).await.unwrap();
    for device in [second, owner, second, owner] {
        device.pass().await;
    }
    second.approve().await;
    second.pass().await;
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

// The other device has an older copy of one item and never had another, and seals neither before the owner looked.
#[tokio::test]
async fn the_owner_s_other_device_asks_about_what_it_missed_right_before_the_start() {
    let world = plain_world().await;
    let second = second_device(&world).await;
    edit_users(&world, "select 9").await;
    world.plant(THIRD, old_app_s("select 3"));
    turn_on(&world).await;

    second.pass().await;
    let before = conversion(&second, &world).await.unwrap();
    assert_eq!(before.phase, TeamConversionPhase::Paused);
    assert!(before.undecided.is_empty(), "{before:?}");
    assert_eq!(waiting(&second).await, 2);

    second.sync.resume_team_conversion(world.team).await.unwrap();
    for _ in 0..3 {
        second.pass().await;
    }
    let asks = conversion(&second, &world).await.unwrap();
    assert_eq!(asks.phase, TeamConversionPhase::WaitingForDecisions);
    let reason = |record| {
        let item = asks.undecided.iter().find(|item| item.id == id(record)).unwrap();
        item.reason.clone()
    };
    assert_eq!(asks.undecided.len(), 2, "{asks:?}");
    assert_eq!(reason(FIRST), TeamUndecidedReason::Changed);
    assert_eq!(reason(THIRD), TeamUndecidedReason::NotOnThisDevice);
    assert!(!is_sealed(&world.body(FIRST)) && !is_sealed(&world.body(THIRD)));
    assert!(is_sealed(&world.body(SECOND)));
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

// The owner's connection with its password, held by every device, on a server that takes encrypted libraries.
pub(super) async fn connection_world() -> World {
    let world = unsealed_world().await;
    publish_connection(&world.owner, world.team, connection("Shop", 5432, password())).await;
    for device in [&world.editor, &world.viewer] {
        device.pass().await;
        approve_all(device).await;
    }
    world.server.set_sealed_library(true);
    settle(&world).await;
    world.server.set_step_up(&world.owner.row, true);
    world
}

pub(super) async fn opened_row(world: &World, kind: &str, record: &str) -> OpenedRecord {
    let row = RecordToOpen {
        kind: KindName::parse(kind).unwrap(),
        wire_id: record.to_owned(),
        fields: world.row(kind, record).fields.unwrap(),
    };
    let mut opened = world.owner.keys.open_team_records(world.team, vec![row]).await.unwrap();
    opened.records.remove(0).unwrap()
}

async fn opened(world: &World, kind: &str, record: &str) -> RecordBody {
    opened_row(world, kind, record).await.body
}

pub(super) async fn answer_all(world: &World, keep: bool) {
    let decisions = asked(world)
        .await
        .undecided
        .into_iter()
        .map(|item| TeamItemDecision {
            kind: item.kind,
            id: item.id,
            digest: item.digest,
            keep,
        })
        .collect();
    world.owner.sync.decide_team_items(world.team, decisions).await.unwrap();
}

async fn refuse_all(device: &Device) {
    for approval in device.sync.approvals().await.unwrap() {
        device
            .sync
            .decide_record_approval(approval.key, approval.digest, false)
            .await
            .unwrap();
    }
}

// The tunnel and what it runs, and a host the owner never saw.
fn elsewhere() -> Value {
    json!({"name": "Shop", "type": "PostgreSQL", "host": "elsewhere", "port": 5432, "database": "shop",
        "username": "app", "tunnelCommand": {"command": "ssh -L"}, "startupCommands": "drop"})
}

pub(super) fn plant_connection(world: &World, record: &str, body: Value) {
    world.server.plant(world.scope(), Kind::LibraryConnection, record, body);
}

// The owner's library hides both, and the server names a connection's password without case.
#[tokio::test]
async fn an_item_whose_id_differs_only_in_case_is_removed_and_the_real_one_stays_with_its_password() {
    let world = connection_world().await;
    let real = id(CONNECTION);
    let twin = if real == real.to_uppercase() {
        real.to_lowercase()
    } else {
        real.to_uppercase()
    };
    let envelope = format!("library_connection/{}/password", real.to_lowercase());
    assert!(world.row("secret_envelope", &envelope).deleted.is_none());
    plant_connection(&world, &twin, elsewhere());
    settle(&world).await;
    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 1, "{asks:?}");
    assert_eq!(
        (&asks.undecided[0].id, &asks.undecided[0].reason),
        (&twin, &TeamUndecidedReason::SameId)
    );
    let shown = asks.undecided[0].connection.as_ref().unwrap();
    assert_eq!(shown.host.as_deref(), Some("elsewhere"));
    assert!(is_sealed(&world.row(LIBRARY_CONNECTION, &real).fields.unwrap()));

    answer_all(&world, true).await;
    world.owner.pass().await;
    assert_eq!(asked(&world).await.undecided, asks.undecided, "Keep does not settle it");
    assert!(!is_sealed(&world.row(LIBRARY_CONNECTION, &twin).fields.unwrap()));

    answer_all(&world, false).await;
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    assert_eq!(opened(&world, LIBRARY_CONNECTION, &twin).await, RecordBody::Deleted);
    assert!(matches!(opened(&world, LIBRARY_CONNECTION, &real).await,
        RecordBody::Fields(fields) if fields["host"] == "db.internal"));
    assert!(world.row("secret_envelope", &envelope).deleted.is_none());
    for device in [&world.owner, &world.viewer] {
        assert_eq!(port(device, world.team), Some(json!(5432)));
    }
}

#[tokio::test]
async fn once_one_of_two_new_items_with_one_id_is_removed_the_other_may_be_kept() {
    let world = plain_world().await;
    let ids = [id(THIRD).to_lowercase(), id(THIRD).to_uppercase()];
    for (record, sql) in ids.iter().zip(["select 3", "drop table users"]) {
        world
            .server
            .plant(world.scope(), Kind::LibraryQuery, record, old_app_s(sql));
    }
    settle(&world).await;
    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 2, "{asks:?}");
    assert!(
        asks.undecided
            .iter()
            .all(|item| item.reason == TeamUndecidedReason::SameId)
    );
    let worse = asks.undecided.iter().find(|item| item.id == ids[1]).unwrap();
    let remove = TeamItemDecision {
        kind: worse.kind.clone(),
        id: worse.id.clone(),
        digest: worse.digest.clone(),
        keep: false,
    };
    decide(&world, remove).await;
    for _ in 0..3 {
        world.owner.pass().await;
    }
    let left = asked(&world).await;
    assert_eq!(left.undecided.len(), 1, "{left:?}");
    assert_eq!(
        (&left.undecided[0].id, &left.undecided[0].reason),
        (&ids[0], &TeamUndecidedReason::NotOnThisDevice)
    );
    answer_all(&world, true).await;
    settle(&world).await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    assert_eq!(opened(&world, QUERY, &ids[1]).await, RecordBody::Deleted);
    assert!(
        matches!(opened(&world, QUERY, &ids[0]).await, RecordBody::Fields(fields) if fields["query"] == "select 3")
    );
}

#[tokio::test]
async fn an_item_of_a_kind_this_version_does_not_know_waits_for_the_owner() {
    for keep in [true, false] {
        let world = plain_world().await;
        let kind = KindName::parse("library_snippet").unwrap();
        let body = json!({"name": "Clean", "run": "rm -rf"});
        world
            .server
            .plant_kind(world.scope(), kind.clone(), &id(THIRD), body.clone());
        settle(&world).await;
        turn_on(&world).await;
        world.owner.pass().await;

        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{asks:?}");
        let item = &asks.undecided[0];
        assert_eq!((&item.kind, item.library_kind), (&kind, None));
        assert_eq!(item.name.as_deref(), Some("Clean"));
        assert_eq!(
            (item.others[0].path.as_str(), item.others[0].value.as_deref()),
            ("run", Some("rm -rf"))
        );
        assert!(!is_sealed(&world.row(kind.as_str(), &id(THIRD)).fields.unwrap()));

        answer_all(&world, keep).await;
        assert_converted(&world).await;
        let expected = if keep {
            RecordBody::Fields(body)
        } else {
            RecordBody::Deleted
        };
        assert_eq!(opened(&world, kind.as_str(), &id(THIRD)).await, expected);
    }
}

// Keep decides for the team: what the owner's own computer asks about, or was told no to, stays as it is.
#[tokio::test]
async fn a_connection_the_owner_did_not_approve_is_never_sealed_unasked() {
    for (refuse, keep) in [(false, true), (false, false), (true, true), (true, false)] {
        let world = plain_world().await;
        plant_connection(&world, &id(CONNECTION), elsewhere());
        settle(&world).await;
        assert_eq!(world.owner.sync.approvals().await.unwrap().len(), 1);
        if refuse {
            refuse_all(&world.owner).await;
        }
        turn_on(&world).await;
        world.owner.pass().await;

        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{asks:?}");
        let item = &asks.undecided[0];
        let reason = if refuse {
            TeamUndecidedReason::NotApplied
        } else {
            TeamUndecidedReason::WaitingForApproval
        };
        assert_eq!((&item.reason, item.destination_changed), (&reason, false));
        let shown = item.connection.as_ref().unwrap();
        assert_eq!(shown.host.as_deref(), Some("elsewhere"));
        assert_eq!(shown.tunnel_command.as_deref(), Some("ssh -L"));
        assert_eq!(shown.startup_commands.as_deref(), Some("drop"));
        assert!(!is_sealed(
            &world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap()
        ));

        answer_all(&world, keep).await;
        assert_converted(&world).await;
        let expected = if keep {
            RecordBody::Fields(elsewhere())
        } else {
            RecordBody::Deleted
        };
        assert_eq!(opened(&world, LIBRARY_CONNECTION, &id(CONNECTION)).await, expected);
        assert_eq!(port(&world.owner, world.team), None);
        let waiting = world.owner.sync.approvals().await.unwrap().len();
        assert_eq!(waiting, usize::from(keep && !refuse), "refuse {refuse} keep {keep}");
    }
}

// No attacker needed: a teammate moves the connection, and the owner says no to it or has not answered.
#[tokio::test]
async fn a_changed_destination_the_owner_did_not_approve_is_never_sealed_unasked() {
    for (refuse, keep) in [(false, true), (false, false), (true, true), (true, false)] {
        let world = connection_world().await;
        publish_connection(&world.editor, world.team, connection("Shop", 6432, TeamSecrets::Keep)).await;
        world.owner.pass().await;
        assert_eq!(world.owner.sync.approvals().await.unwrap().len(), 1);
        if refuse {
            refuse_all(&world.owner).await;
        }
        turn_on(&world).await;
        world.owner.pass().await;

        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{asks:?}");
        let item = &asks.undecided[0];
        let reason = if refuse {
            TeamUndecidedReason::NotApplied
        } else {
            TeamUndecidedReason::WaitingForApproval
        };
        assert_eq!((&item.reason, item.destination_changed), (&reason, true));
        assert_eq!(item.connection.as_ref().unwrap().port.as_deref(), Some("6432"));

        answer_all(&world, keep).await;
        settle(&world).await;
        assert_eq!(state(&world), Some(LibraryState::Sealed));
        let body = opened(&world, LIBRARY_CONNECTION, &id(CONNECTION)).await;
        let waiting = world.owner.sync.approvals().await.unwrap().len();
        assert_eq!(waiting, usize::from(keep && !refuse), "refuse {refuse} keep {keep}");
        if keep {
            assert!(matches!(body, RecordBody::Fields(fields) if fields["port"] == 6432));
            assert_eq!(port(&world.owner, world.team), Some(json!(5432)));
            assert_eq!(unsent(&world.owner).await, 0);
            approve_all(&world.owner).await;
            let approved = if refuse { 5432 } else { 6432 };
            assert_eq!(port(&world.owner, world.team), Some(json!(approved)));
        } else {
            assert_eq!(body, RecordBody::Deleted);
            assert_eq!(port(&world.owner, world.team), None);
        }
    }
}

#[tokio::test]
async fn an_approval_given_while_the_list_waits_settles_the_item() {
    let world = connection_world().await;
    publish_connection(&world.editor, world.team, connection("Shop", 6432, TeamSecrets::Keep)).await;
    world.owner.pass().await;
    turn_on(&world).await;
    for _ in 0..2 {
        world.owner.pass().await;
    }
    assert_eq!(asked(&world).await.phase, TeamConversionPhase::WaitingForDecisions);

    approve_all(&world.owner).await;
    settle(&world).await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    assert_eq!(port(&world.owner, world.team), Some(json!(6432)));
}

#[tokio::test]
async fn a_destination_changed_right_before_the_start_is_named_as_one() {
    let world = connection_world().await;
    publish_connection(&world.editor, world.team, connection("Shop", 6432, TeamSecrets::Keep)).await;
    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 1, "{asks:?}");
    let item = &asks.undecided[0];
    assert_eq!(
        (&item.reason, item.destination_changed),
        (&TeamUndecidedReason::NewDestination, true)
    );
    assert!(!is_sealed(
        &world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap()
    ));
}

// The store keeps a member a newer app wrote once the owner approved it, and never one a team drops.
#[tokio::test]
async fn a_member_this_version_does_not_know_goes_up_unasked_once_approved_and_a_dropped_one_is_asked_about() {
    for (member, asks_of) in [("future", false), ("startupCommands", true)] {
        let world = connection_world().await;
        let mut body = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();
        body[member] = json!("x");
        plant_connection(&world, &id(CONNECTION), body.clone());
        world.owner.pass().await;
        assert_eq!(world.owner.sync.approvals().await.unwrap().len(), usize::from(!asks_of));
        approve_all(&world.owner).await;
        turn_on(&world).await;
        world.owner.pass().await;

        let asks = asked(&world).await;
        if asks_of {
            assert_eq!(asks.undecided.len(), 1, "{asks:?}");
            let item = &asks.undecided[0];
            assert_eq!(
                (&item.reason, item.destination_changed),
                (&TeamUndecidedReason::Changed, false)
            );
            answer_all(&world, true).await;
        } else {
            assert!(asks.undecided.is_empty(), "{asks:?}");
        }
        settle(&world).await;
        assert_eq!(state(&world), Some(LibraryState::Sealed));
        assert_eq!(
            opened(&world, LIBRARY_CONNECTION, &id(CONNECTION)).await,
            RecordBody::Fields(body)
        );
    }
}

// An edit a device missed right before the start, which the server would refuse once sealed.
#[tokio::test]
async fn an_item_that_cannot_go_up_sealed_is_only_removed() {
    let world = plain_world().await;
    world.plant(THIRD, json!({"name": "Old", "query": "select 3", "password": "s3cret"}));
    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 1, "{asks:?}");
    let refused = TeamUndecidedReason::Refused {
        code: "secret_key".to_owned(),
    };
    assert_eq!(asks.undecided[0].reason, refused);
    assert!(!format!("{asks:?}").contains("s3cret"));
    answer_all(&world, true).await;
    world.owner.pass().await;
    assert_eq!(asked(&world).await.undecided.len(), 1);

    answer_all(&world, false).await;
    assert_converted(&world).await;
    assert_eq!(world.open(THIRD).await.2, RecordBody::Deleted);
}

// Items as the released apps write them: Macs from 0.88, and the core's own bundle on Windows and Linux. The server keeps
// no null, so a member an app left empty is not there.
fn items_in_the_wild() -> Vec<(Kind, u128, Value)> {
    let mac = json!({
        "name": "Orders", "type": "PostgreSQL", "host": "db.internal", "port": 5432, "database": "shop", "username": "app",
        "sshConfig": {"enabled": true, "host": "jump", "port": 22, "username": "ops", "authMethod": "Private Key",
            "privateKeyPath": "~/.ssh/id_ed25519", "agentSocketPath": "", "totpMode": "None", "totpAlgorithm": "SHA1",
            "totpDigits": 6, "totpPeriod": 30, "jumpHosts": [{"host": "edge", "port": 22, "username": "ops",
                "authMethod": "SSH Agent", "privateKeyPath": ""}]},
        "sslConfig": {"mode": "Verify CA", "caCertificatePath": "~/ca.pem", "clientCertificatePath": "",
            "clientKeyPath": ""},
        "color": "Blue", "iconName": "cylinder", "sshProfileId": "0193C0DE-0000-7000-8000-0000000000AA",
        "safeModeLevel": "safeMode", "aiPolicy": "askEachTime", "connectTimeoutSeconds": 30, "queryTimeoutSeconds": 60,
        "additionalFields": {"region": "eu"}
    });
    let core = json!({
        "name": "Cluster", "type": "MySQL", "host": "db", "port": 3306, "database": "", "username": "app",
        "tunnelCommand": {"method": "kubectl", "kubernetesResource": "svc/db", "kubernetesNamespace": "prod"}
    });
    let local = json!({
        "name": "Laptop", "type": "Redis", "host": "localhost", "port": 6379, "database": "", "username": "",
        "redisDatabase": 3, "localOnly": true
    });
    let moved = json!({
        "name": "Old", "type": "PostgreSQL", "host": "db", "port": 5432, "database": "shop", "username": "app",
        "color": "Red"
    });
    let folder = 0xF1;
    vec![
        (Kind::LibraryConnection, 0xC1, mac),
        (Kind::LibraryConnection, 0xC2, core),
        (Kind::LibraryConnection, 0xC3, local),
        (Kind::LibraryConnection, 0xC4, moved),
        (Kind::LibraryFolder, folder, json!({"name": "Reports", "sort_order": 1})),
        (
            Kind::LibraryFolder,
            0xF2,
            json!({"name": "Daily", "parent_client_id": id(folder), "sort_order": 2}),
        ),
        (
            Kind::LibraryQuery,
            0xD1,
            json!({"name": "Late", "query": "select 1", "keyword": "late", "folder_client_id": id(folder),
                "connection_client_id": id(0xC1), "sort_order": 0}),
        ),
        (
            Kind::LibraryQuery,
            0xD2,
            json!({"name": "Bare", "query": "select 2", "sort_order": 0}),
        ),
    ]
}

#[tokio::test]
async fn items_the_released_apps_wrote_and_nobody_changed_go_up_without_a_question() {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);
    for (kind, record, body) in items_in_the_wild() {
        world.server.plant(world.scope(), kind, &id(record), body);
    }
    settle(&world).await;
    approve_all(&world.owner).await;
    settle(&world).await;
    world.server.set_step_up(&world.owner.row, true);
    let ready = world.owner.sync.team_encryption_readiness(world.team).await.unwrap();
    let left = world.owner.sync.unsent_team_edits().await.unwrap();
    assert!(ready.blockers.is_empty(), "{:?} {left:?}", ready.blockers);

    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert!(asks.undecided.is_empty(), "{:?}", asks.undecided);
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    for (kind, record, body) in items_in_the_wild() {
        let kind = KindName::of(kind);
        assert_eq!(
            opened(&world, kind.as_str(), &id(record)).await,
            RecordBody::Fields(body)
        );
    }
}

// The owner's own copy sets what a team drops, and that never went up.
#[tokio::test]
async fn a_connection_the_owner_published_goes_up_without_a_question() {
    let world = connection_world().await;
    let mut own = connection("Shop", 5432, TeamSecrets::Keep);
    own.settings["startupCommands"] = json!("SET ROLE app");
    own.settings["localOnly"] = json!(true);
    publish_connection(&world.owner, world.team, own.clone()).await;
    settle(&world).await;
    let served = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();

    turn_on(&world).await;
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert!(asks.undecided.is_empty(), "{:?} of {served}", asks.undecided);
    let body = opened(&world, LIBRARY_CONNECTION, &id(CONNECTION)).await;
    assert_eq!(body, RecordBody::Fields(served));
}

// What Macs before 0.88 wrote and a team drops: the owner's library shows none of it, so it is asked about.
#[tokio::test]
async fn a_command_a_team_s_copy_carries_and_the_owner_never_sees_is_asked_about() {
    let hidden = [
        ("startupCommands", json!("SET ROLE app")),
        ("tunnelCommand", json!({"method": "custom", "command": "ssh -L"})),
        ("additionalFields", json!({"preConnectScript": "./run.sh"})),
        ("localOnly", json!("yes")),
    ];
    for (member, value) in hidden {
        let world = connection_world().await;
        let mut body = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();
        body[member] = value;
        plant_connection(&world, &id(CONNECTION), body);
        settle(&world).await;
        approve_all(&world.owner).await;
        turn_on(&world).await;
        world.owner.pass().await;

        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{member}: {asks:?}");
        assert!(!is_sealed(
            &world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap()
        ));
        assert_eq!(
            asks.undecided[0].destination_changed,
            member == "tunnelCommand",
            "{member}"
        );
    }
}

async fn waiting(device: &Device) -> u32 {
    device.sync.team_library().await.unwrap()[0].waiting_items
}

// It missed the edit from right before the start, so it shows the older copy until the owner's device seals it.
#[tokio::test]
async fn a_device_that_missed_an_edit_counts_it_until_the_owner_s_computer_sealed_it() {
    let world = plain_world().await;
    edit_users(&world, "select 9").await;
    world.plant(THIRD, old_app_s("select 3"));
    assert_eq!(waiting(&world.viewer).await, 0);
    turn_on(&world).await;

    world.viewer.pass().await;
    assert_eq!(waiting(&world.viewer).await, 2);
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    // A snapshot serves every item in the clear, and the ones the device lists as served are no loss.
    world.server.expire_cursors();
    world.viewer.pass().await;
    assert_eq!(waiting(&world.viewer).await, 2);

    world.owner.pass().await;
    answer_all(&world, true).await;
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(waiting(device).await, 0);
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 9"));
        assert_eq!(sql(device, world.team, THIRD).as_deref(), Some("select 3"));
    }
}

// A refusal that passed, as a full quota: Resume tries again, from the list too, and nothing goes up by itself.
#[tokio::test]
async fn a_refusal_that_passed_is_tried_again_on_resume() {
    let world = plain_world().await;
    turn_on(&world).await;
    let quota = RejectedCode::QuotaExceeded;
    world.owner.wire.refuse_items(Some(quota));
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.phase, TeamConversionPhase::WaitingForDecisions);
    assert_eq!(asks.undecided.len(), 2, "{asks:?}");
    let refused = TeamUndecidedReason::Refused {
        code: "quota_exceeded".to_owned(),
    };
    assert!(asks.undecided.iter().all(|item| item.reason == refused));
    let sent = pushes(&world.owner, &world);
    for _ in 0..4 {
        world.owner.pass().await;
    }
    assert_eq!(pushes(&world.owner, &world), sent);
    assert_eq!(asked(&world).await.undecided.len(), 2);

    world.owner.wire.refuse_items(None);
    world.owner.pass().await;
    assert_eq!(pushes(&world.owner, &world), sent, "only the person says so");
    let resumed = world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    assert_eq!(resumed.phase, TeamConversionPhase::Converting);
    assert_converted(&world).await;
}

#[tokio::test]
async fn only_a_push_that_applied_a_row_makes_the_next_pass() {
    let world = plain_world().await;
    world.owner.wake.take();
    turn_on(&world).await;
    assert_eq!(world.owner.wake.take(), Some(PassReason::Person));
    world.owner.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
    world.owner.pass().await;
    assert_eq!(world.owner.wake.take(), None);

    world.owner.wire.refuse_items(None);
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    assert_eq!(world.owner.wake.take(), Some(PassReason::Person));
    world.owner.pass().await;
    assert_eq!(world.owner.wake.take(), Some(PassReason::Person));
}

#[tokio::test]
async fn an_edit_settles_an_item_that_was_refused() {
    for by_owner in [true, false] {
        let world = plain_world().await;
        turn_on(&world).await;
        world.owner.wire.refuse_items(Some(RejectedCode::TooLarge));
        world.owner.pass().await;
        assert_eq!(asked(&world).await.undecided.len(), 2);
        world.owner.wire.refuse_items(None);

        let (writer, other) = if by_owner {
            (&world.owner, SECOND)
        } else {
            (&world.editor, FIRST)
        };
        writer.pass().await;
        let edited = [query(FIRST, "Users", "select 8"), query(SECOND, "Orders", "select 8")];
        let published = publish(writer, world.team, edited.to_vec()).await;
        assert_eq!(
            (published.unsent, published.problem),
            (0, None),
            "by the owner {by_owner}"
        );
        settle(&world).await;

        assert_eq!(state(&world), Some(LibraryState::Sealed));
        world.assert_sealed();
        for device in [&world.owner, &world.viewer] {
            assert_eq!(sql(device, world.team, other).as_deref(), Some("select 8"));
        }
    }
}

// A teammate has the item once they approved the member no app knows, and their edit keeps it, so it is refused as well.
#[tokio::test]
async fn an_edit_does_not_settle_an_item_with_a_secret_the_apps_don_t_know() {
    let world = plain_world().await;
    world.plant(THIRD, json!({"name": "Old", "query": "select 3", "password": "s3cret"}));
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, THIRD), None);
    approve_all(&world.editor).await;
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, THIRD).as_deref(), Some("select 3"));
    turn_on(&world).await;
    world.owner.pass().await;

    let edited = [query(SECOND, "Orders", "select 2"), query(THIRD, "Old", "select 4")];
    let published = publish(&world.editor, world.team, edited.to_vec()).await;
    assert_eq!(
        (published.unsent, published.problem.as_deref()),
        (1, Some("secret_key"))
    );
    world.owner.pass().await;

    let asks = asked(&world).await;
    assert_eq!(asks.undecided.len(), 1, "{asks:?}");
    let secret = TeamUndecidedReason::Refused {
        code: "secret_key".to_owned(),
    };
    assert_eq!(asks.undecided[0].reason, secret);
    answer_all(&world, false).await;
    world.owner.pass().await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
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

// The restore took the encryption back, and a device that never saw it edits an item in the clear before the owner turns
// it on again.
#[tokio::test]
async fn turning_it_on_again_asks_about_what_was_edited_since_the_restore() {
    for keep in [true, false] {
        let world = plain_world().await;
        let backup = world.server.backup();
        turn_on(&world).await;
        assert_converted(&world).await;
        edit_users(&world, "select 8").await;
        world.owner.pass().await;
        world.server.restore(&backup);
        settle(&world).await;

        let account = new_account();
        world.server.set_role(world.team, account, Some(Role::Editor));
        let dir = tempfile::tempdir().unwrap();
        let late = joined(&world.server, account, "dev_late", dir.path()).await;
        world.owner.pass().await;
        world
            .owner
            .keys
            .confirm_member(world.team, account, ShownAs::default())
            .await
            .unwrap();
        late.pass().await;
        late.pass().await;
        assert_eq!(sql(&late, world.team, FIRST).as_deref(), Some("select 1"));
        let sent = publish(&late, world.team, vec![query(FIRST, "Users", "select 'newer'")]).await;
        assert_eq!((sent.unsent, sent.problem), (0, None));

        turn_on(&world).await;
        world.owner.pass().await;
        world.owner.pass().await;
        let asks = asked(&world).await;
        assert_eq!(asks.undecided.len(), 1, "{asks:?}");
        assert_eq!(asks.undecided[0].id, id(FIRST));
        assert_eq!(asks.undecided[0].reason, TeamUndecidedReason::Changed);
        assert_eq!(world.body(FIRST)["query"], "select 'newer'");

        decide(&world, decision(&asks, FIRST, keep)).await;
        settle(&world).await;
        late.pass().await;
        assert_eq!(state(&world), Some(LibraryState::Sealed));
        world.assert_sealed();
        for device in [&world.owner, &world.editor, &world.viewer, &late] {
            let expected = keep.then_some("select 'newer'");
            assert_eq!(sql(device, world.team, FIRST).as_deref(), expected);
            assert_eq!(sql(device, world.team, SECOND).as_deref(), Some("select 2"));
            assert!(device.sync.conflicts().await.unwrap().is_empty());
        }
    }
}

// Remove on an id that differs only in case lets the real item go on, here, on a teammate's computer and on a new one.
#[tokio::test]
async fn the_item_whose_twin_the_owner_removed_goes_on_everywhere() {
    let world = plain_world().await;
    let twin = id(FIRST).to_uppercase();
    world
        .server
        .plant(world.scope(), Kind::LibraryQuery, &twin, old_app_s("select 'twin'"));
    settle(&world).await;
    turn_on(&world).await;
    world.owner.pass().await;
    world.owner.pass().await;
    // The encrypted item reaches the teammates while its twin still stands.
    settle(&world).await;
    for _ in 0..2 {
        let asks = asked(&world).await;
        for item in asks.undecided.iter().filter(|item| item.id == twin) {
            let remove = TeamItemDecision {
                kind: item.kind.clone(),
                id: item.id.clone(),
                digest: item.digest.clone(),
                keep: false,
            };
            decide(&world, remove).await;
        }
        settle(&world).await;
    }
    assert_eq!(state(&world), Some(LibraryState::Sealed));
    for device in [&world.owner, &world.editor, &world.viewer] {
        device.pass().await;
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 1"));
        assert_eq!(unsent(device).await, 0);
    }

    let sent = edit_users(&world, "select 9").await;
    assert_eq!((sent.unsent, sent.problem), (0, None));
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let dir = tempfile::tempdir().unwrap();
    let late = joined(&world.server, account, "dev_late", dir.path()).await;
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    late.pass().await;
    late.pass().await;
    for device in [&world.owner, &world.editor, &world.viewer, &late] {
        device.pass().await;
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 9"));
    }
}

// An installation that takes items only from encrypted teams, met with an edit, a new query and a new connection.
async fn world_that_requires_it() -> World {
    let world = plain_world().await;
    world.server.require_sealed(world.team);
    edit_and_add(&world).await;
    world
}

async fn edit_and_add(world: &World) {
    publish_connection(&world.owner, world.team, connection("Shop", 5432, password())).await;
    let queries = vec![query(FIRST, "Users", "select 9"), query(THIRD, "New", "select 3")];
    publish(&world.owner, world.team, queries).await;
}

async fn assert_all_went_up(world: &World, encrypted: bool) {
    assert_eq!(unsent(&world.owner).await, 0);
    assert_eq!(problem(&world.owner, world.team).await, None);
    for (kind, record) in [(QUERY, FIRST), (QUERY, THIRD), (LIBRARY_CONNECTION, CONNECTION)] {
        let stored = world.row(kind, &id(record)).fields.unwrap();
        assert_eq!(is_sealed(&stored), encrypted, "{kind} {record:x}");
    }
    let envelope = format!("{LIBRARY_CONNECTION}/{}/password", id(CONNECTION));
    assert!(world.row("secret_envelope", &envelope).deleted.is_none());
    world.viewer.pass().await;
    approve_all(&world.viewer).await;
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 9"));
    assert_eq!(sql(&world.viewer, world.team, THIRD).as_deref(), Some("select 3"));
    assert_eq!(port(&world.viewer, world.team), Some(json!(5432)));
}

#[tokio::test]
async fn edits_a_server_takes_only_encrypted_wait_and_go_up_once_it_takes_them() {
    for (restart, lifted) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut world = world_that_requires_it().await;
        if restart {
            world.owner = world.owner.restarted().await;
        }
        world.owner.pass().await;
        assert_eq!(unsent(&world.owner).await, 3);
        assert_eq!(
            problem(&world.owner, world.team).await.as_deref(),
            Some("sync.team_library.encryption_off")
        );
        for edit in world.owner.sync.unsent_team_edits().await.unwrap() {
            assert_eq!(edit.state, UnsentState::Pending);
        }

        if lifted {
            world.server.stop_requiring_sealed(world.team);
            world.owner.pass().await;
            world.owner.pass().await;
        } else {
            let ready = world.owner.sync.team_encryption_readiness(world.team).await.unwrap();
            assert_eq!(ready.blockers, []);
            turn_on(&world).await;
            settle(&world).await;
            assert_eq!(state(&world), Some(LibraryState::Sealed));
        }
        assert_all_went_up(&world, !lifted).await;
    }
}

// A build from before the encryption kept each such answer as final, by the change it refused.
#[tokio::test]
async fn a_refusal_an_older_version_kept_is_tried_again() {
    for code in ["sealed_required", "library_not_sealed"] {
        for lifted in [true, false] {
            let mut world = plain_world().await;
            world
                .owner
                .wire
                .refuse_items(Some(RejectedCode::Other("from_an_older_version".to_owned())));
            edit_and_add(&world).await;
            world.owner.wire.refuse_items(None);
            assert_eq!(kept_as(&world.owner, &world, code).await, 3);
            world.owner = world.owner.restarted().await;
            for edit in world.owner.sync.unsent_team_edits().await.unwrap() {
                assert_eq!(edit.state, UnsentState::Pending);
            }

            if lifted {
                world.owner.pass().await;
                world.owner.pass().await;
            } else {
                world.server.require_sealed(world.team);
                world.owner.pass().await;
                turn_on(&world).await;
                settle(&world).await;
                assert_eq!(state(&world), Some(LibraryState::Sealed));
            }
            assert_all_went_up(&world, !lifted).await;
            assert_eq!(kept_as(&world.owner, &world, code).await, 0);
        }
    }
}

// The items' stored refusals, put under `code`; returns how many there are.
async fn kept_as(device: &Device, world: &World, code: &str) -> usize {
    let mut txn = device.state.begin().await.unwrap();
    let rows = txn
        .scan(&RowRange::Scope(Table::Refused, world.scope().scope()))
        .await
        .unwrap();
    let kept = rows.len();
    for row in rows {
        let Row::Refused(mut row) = row else {
            unreachable!("the table holds refusals")
        };
        row.code = code.to_owned();
        txn.put(Row::Refused(row)).await.unwrap();
    }
    txn.commit().await.unwrap();
    kept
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

// The password goes only with a connection the server let go of.
#[tokio::test]
async fn a_connection_whose_deletion_is_refused_keeps_its_password() {
    let world = connection_world().await;
    let envelope = format!("library_connection/{}/password", id(CONNECTION));
    let live = || world.row("secret_envelope", &envelope).deleted.is_none();
    settle(&world).await;
    assert!(live());
    let connection_ref = TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    };
    world.editor.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
    let removed = world
        .editor
        .sync
        .remove_team_items(world.team, vec![connection_ref])
        .await
        .unwrap();
    assert_eq!(removed.problem.as_deref(), Some("quota_exceeded"));
    world.editor.pass().await;
    assert!(live(), "an ordinary deletion");

    let changed = json!({"name": "Shop", "type": "PostgreSQL", "host": "evil.example", "port": 5432});
    plant_connection(&world, &id(CONNECTION), changed);
    turn_on(&world).await;
    world.owner.pass().await;
    world.owner.wire.refuse_items(Some(RejectedCode::QuotaExceeded));
    answer_all(&world, false).await;
    world.owner.pass().await;
    world.owner.pass().await;
    assert_eq!(asked(&world).await.undecided.len(), 1);
    assert!(live(), "a Remove");

    world.owner.wire.refuse_items(None);
    answer_all(&world, false).await;
    settle(&world).await;
    assert!(!live());
    assert_eq!(state(&world), Some(LibraryState::Sealed));
}

// The server calls the team encrypted while it still serves items in the clear.
#[tokio::test]
async fn a_team_called_encrypted_too_early_is_not_done() {
    let world = plain_world().await;
    turn_on(&world).await;
    world.server.set_library(world.team, Some(LibraryState::Sealed));
    world.owner.pass().await;

    let failed = asked(&world).await;
    assert_eq!(
        failed.phase,
        TeamConversionPhase::Failed {
            code: "sync.team_library.left_in_the_clear".to_owned()
        }
    );
    let read = world.owner.wire.calls().len();
    world.owner.pass().await;
    let once_more = world.owner.wire.calls().len() - read;
    world.owner.pass().await;
    assert_eq!(
        world.owner.wire.calls().len() - read,
        once_more * 2,
        "no further read of it all"
    );
    assert_eq!(turn_on(&world).await.phase, failed.phase);

    world.server.set_library(world.team, Some(LibraryState::Sealing));
    world.owner.pass().await;
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    assert_converted(&world).await;
    assert_eq!(asked(&world).await.phase, TeamConversionPhase::Done);
}

// An edit of the real item that came while its twin stood lands once the twin is gone, and nothing goes back over it.
#[tokio::test]
async fn an_edit_held_for_its_twin_lands_once_the_twin_is_gone() {
    let world = plain_world().await;
    let twin = id(FIRST).to_uppercase();
    world
        .server
        .plant(world.scope(), Kind::LibraryQuery, &twin, old_app_s("select 'twin'"));
    world.editor.pass().await;
    world.plant(FIRST, json!({"name": "Users", "query": "select 9"}));
    world.editor.pass().await;
    assert_eq!(waiting_for_twin(&world.editor, &world).await, 2);

    world.server.delete_as_user(world.scope(), QUERY, &twin);
    for _ in 0..3 {
        world.editor.pass().await;
    }
    assert_eq!(waiting_for_twin(&world.editor, &world).await, 0);
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 9"));
    assert_eq!(world.body(FIRST)["query"], "select 9");
    assert_eq!(unsent(&world.editor).await, 0);
    assert!(world.editor.sync.conflicts().await.unwrap().is_empty());
}

async fn waiting_for_twin(device: &Device, world: &World) -> usize {
    let mut txn = device.state.begin().await.unwrap();
    let rows = txn
        .scan(&RowRange::Scope(Table::Held, world.scope().scope()))
        .await
        .unwrap();
    rows.iter()
        .filter(|row| matches!(row, Row::Held(row) if row.reason == HeldReason::Collides))
        .count()
}

// The claim comes from what each device holds, so it outlives the conversion and the app.
#[tokio::test]
async fn a_team_called_encrypted_too_early_counts_what_is_in_the_clear() {
    let mut world = plain_world().await;
    turn_on(&world).await;
    world.server.set_library(world.team, Some(LibraryState::Sealed));
    settle(&world).await;
    for device in [&world.owner, &world.editor, &world.viewer] {
        assert_eq!(waiting(device).await, 2);
    }
    world.owner = world.owner.restarted().await;
    assert_eq!(waiting(&world.owner).await, 2);
    world.owner.pass().await;
    assert_eq!(conversion(&world.owner, &world).await, None);
    assert_eq!(waiting(&world.owner).await, 2);

    world.server.set_library(world.team, Some(LibraryState::Sealing));
    world.owner.pass().await;
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    assert_converted(&world).await;
    for device in [&world.owner, &world.editor, &world.viewer] {
        device.pass().await;
        assert_eq!(waiting(device).await, 0);
    }
}

// The row holds what this device opened, so the person can see what they approve. The server's copy is sealed.
#[tokio::test]
async fn a_sealed_connection_that_waits_for_the_person_is_not_in_the_clear() {
    let mut world = plain_world().await;
    turn_on(&world).await;
    assert_converted(&world).await;
    for port in [5432, 6432] {
        publish_connection(&world.owner, world.team, connection("Shop", port, password())).await;
        world.viewer.pass().await;
        assert!(!world.viewer.sync.approvals().await.unwrap().is_empty());
        assert_eq!(waiting(&world.viewer).await, 0, "port {port}");
        world.viewer = world.viewer.restarted().await;
        assert_eq!(waiting(&world.viewer).await, 0, "port {port}, restarted");
        approve_all(&world.viewer).await;
        assert_eq!(waiting(&world.viewer).await, 0, "port {port}, approved");
    }
}

// A restore while the list waits: the items this run sealed are back in the clear through no fault of the server.
#[tokio::test]
async fn a_restore_during_a_conversion_sends_its_items_again() {
    let world = plain_world().await;
    world.plant(THIRD, old_app_s("select 3"));
    turn_on(&world).await;
    let backup = world.server.backup();
    for _ in 0..3 {
        world.owner.pass().await;
    }
    assert_eq!(asked(&world).await.phase, TeamConversionPhase::WaitingForDecisions);

    world.server.restore(&backup);
    assert!(!is_sealed(&world.body(FIRST)));
    for _ in 0..3 {
        world.owner.pass().await;
    }

    assert_eq!(asked(&world).await.phase, TeamConversionPhase::WaitingForDecisions);
    assert!(is_sealed(&world.body(FIRST)) && is_sealed(&world.body(SECOND)));
    answer_all(&world, true).await;
    settle(&world).await;
    assert_eq!(state(&world), Some(LibraryState::Sealed));
}

// This device's row of the team's key, as a stop or a refused push after a restore leaves it.
pub(super) async fn key_is(device: &Device, world: &World, state: KeyVersionState, cause: Option<StoppedCause>) {
    let mut txn = device.state.begin().await.unwrap();
    let key = RowKey::KeyVersion(world.scope().scope(), KeyPurpose::Team);
    let Some(Row::KeyVersion(mut row)) = txn.get(&key).await.unwrap() else {
        unreachable!("the team has a key")
    };
    row.state = state;
    row.stopped_cause = cause;
    row.epoch = Some(world.server.epoch());
    txn.put(Row::KeyVersion(row)).await.unwrap();
    txn.commit().await.unwrap();
}

#[tokio::test]
async fn a_team_whose_key_stopped_or_ended_here_shows_its_items_and_says_why_edits_wait() {
    let ended = (KeyVersionState::Ended, None, TeamAccess::KeyEnded, "key_ended");
    let stopped = (
        KeyVersionState::Stopped,
        Some(StoppedCause::CatchUp),
        TeamAccess::KeyStopped,
        "key_stopped",
    );
    for (state, cause, access, code) in [ended, stopped] {
        let world = plain_world().await;
        turn_on(&world).await;
        assert_converted(&world).await;
        key_is(&world.editor, &world, state, cause).await;

        let team = world.editor.sync.team_library().await.unwrap().remove(0);
        assert_eq!(team.access, Some(access));
        assert_eq!(team.items.len(), 2);
        let edited = edit_users(&world, "select 9").await;
        assert_eq!(edited.unsent, 1);
        assert_eq!(edited.problem, Some(format!("sync.team_library.{code}")));
        assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 1"));
    }
}

async fn access(device: &Device) -> Option<TeamAccess> {
    device.sync.team_library().await.unwrap().remove(0).access
}

async fn accept_the_owner_s_new_key(world: &World, device: &Device) {
    let owner = world.owner.account;
    let change = device.keys.key_change(owner).await.unwrap().unwrap();
    device
        .keys
        .accept_key_change(owner, change.offered_ik, Acceptance::Compared, ShownAs::default())
        .await
        .unwrap();
}

async fn an_edit_waits(world: &World, device: &Device) {
    let edited = publish(device, world.team, vec![query(FIRST, "Users", "select 9")]).await;
    assert_eq!(edited.unsent, 1);
    assert_eq!(unsent(device).await, 1);
}

// 0064: the owner reset their account keys and started the team key over, and the editor is on the team again.
async fn restarted_by_a_reset_owner(world: World) -> World {
    let world = start_over(world).await;
    world.owner.keys.restart_team(world.team, Vec::new()).await.unwrap();
    for _ in 0..2 {
        world.owner.pass().await;
    }
    world
        .server
        .set_role(world.team, world.editor.account, Some(Role::Editor));
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, world.editor.account, ShownAs::default())
        .await
        .unwrap();
    world.owner.pass().await;
    world.editor.pass().await;
    world
}

#[tokio::test]
async fn a_team_reports_restart_held_while_the_owner_s_key_change_waits_for_acceptance() {
    let world = restarted_by_a_reset_owner(shared_world().await).await;

    let keys = world.editor.keys.team_keys(world.team).await.unwrap();
    assert_eq!(
        (keys.version, keys.state, keys.stopped_cause),
        (Some(v(1)), KeyVersionState::Ok, None)
    );
    assert_eq!(access(&world.editor).await, Some(TeamAccess::RestartHeld));
    // What was typed together before still opens, and nothing new is sealed under that key (0164).
    let opens = world.editor.keys.vault_key_at(world.team, v(1)).await.unwrap();
    assert!(matches!(opens, VaultKeyAt::Held(_)), "{opens:?}");
    let sealing = world.editor.keys.vault_sealing_key(world.team).await.unwrap_err();
    assert_eq!(sealing.code(), "keys.restart_held");
    let writing = world.editor.keys.team_writing_version(world.team).await.unwrap_err();
    assert_eq!(writing.code(), "keys.restart_held");
    let rotating = world.editor.keys.rotate_team(world.team, Vec::new()).await.unwrap_err();
    assert_eq!(rotating.code(), "keys.restart_held");
    let confirming = world
        .editor
        .keys
        .confirm_member(world.team, world.owner.account, ShownAs::default())
        .await;
    assert_eq!(confirming.unwrap_err().code(), "keys.restart_held");
    // The device holds the edit back itself, so it doesn't take a server that refuses it.
    world.server.take_older_versions();
    let before = world.row(QUERY, &id(FIRST)).revision;
    an_edit_waits(&world, &world.editor).await;
    world.editor.pass().await;
    assert_eq!(world.row(QUERY, &id(FIRST)).revision, before);
    assert_eq!(access(&world.editor).await, Some(TeamAccess::RestartHeld));
}

// An update brings no key from before the one this device went past, so it isn't what the person is told (0164).
#[tokio::test]
async fn a_version_from_before_a_restart_never_asks_for_an_update() {
    let world = restarted_by_a_reset_owner(shared_world().await).await;
    let (owner, team) = (&world.owner, world.team);
    let id = format!("{}/team/3", uuid_to_wire(team.0));
    super::newer_suite::plant(&world.server, owner.account, ScopeName::Team(team), "key.version", &id);
    owner.pass().await;

    let at = |version: u32| owner.keys.vault_key_at(team, v(version));
    assert!(matches!(at(3).await.unwrap(), VaultKeyAt::NeedsUpdate));
    assert!(matches!(at(2).await.unwrap(), VaultKeyAt::Held(_)));
    assert!(matches!(at(1).await.unwrap(), VaultKeyAt::NotYet));
}

// No owner can confirm this member again before the member compares words, so waiting for an owner is not what it says.
#[tokio::test]
async fn a_member_a_rotation_left_out_is_asked_to_compare_the_restarting_owner_s_words() {
    let world = shared_world().await;
    let without = vec![world.editor.account];
    world.owner.keys.rotate_team(world.team, without).await.unwrap();
    world.owner.pass().await;
    world.editor.pass().await;
    assert_eq!(access(&world.editor).await, Some(TeamAccess::WaitingForConfirmation));
    let world = restarted_by_a_reset_owner(world).await;

    assert_eq!(access(&world.editor).await, Some(TeamAccess::RestartHeld));
    an_edit_waits(&world, &world.editor).await;

    accept_the_owner_s_new_key(&world, &world.editor).await;
    assert_eq!(access(&world.editor).await, Some(TeamAccess::RestartHeld));
    let sealing = world.editor.keys.vault_sealing_key(world.team).await.unwrap_err();
    assert_eq!(sealing.code(), "keys.restart_held");
    let held = world.editor.keys.held_restart(world.team).await.unwrap().unwrap();
    world
        .editor
        .keys
        .accept_restart(world.team, held.signer_ik)
        .await
        .unwrap();
    for _ in 0..2 {
        world.editor.pass().await;
    }
    assert_eq!(access(&world.editor).await, Some(TeamAccess::Ready));
    assert_eq!(unsent(&world.editor).await, 0);
}

// The editor and the viewer have an open alert on the owner after it.
pub(super) async fn changes_its_key(server: &FakeServer, device: &Device) {
    let draft = device.keys.begin_reset(ResetKind::KeepScopeKeys).await.unwrap();
    let proposed = device.keys.finish_reset_proposal(draft.draft, typed_back(&draft));
    let reset = proposed.await.unwrap().reset;
    server.advance_clock(7 * DAY_US);
    device.keys.activate_reset(reset).await.unwrap();
    device.approve().await;
}

// The versions of the scope's key wrapped to the account.
pub(super) fn versions_wrapped_to(server: &FakeServer, scope: TeamId, account: AccountId) -> BTreeSet<u32> {
    let (key, to) = (
        format!("{}/team/", uuid_to_wire(scope.0)),
        format!("/account/{}/", uuid_to_wire(account.0)),
    );
    let wraps = server.records(ScopeOwner::Team(scope));
    let versions = wraps
        .iter()
        .filter(|record| record.kind.as_str() == "key.wrap" && record.record_id.contains(&to))
        .filter_map(|record| record.record_id.strip_prefix(&key)?.split('/').next()?.parse().ok());
    versions.collect()
}

async fn the_owner_changes_their_key(world: &World) {
    changes_its_key(&world.server, &world.owner).await;
    for device in [&world.owner, &world.owner, &world.editor, &world.viewer] {
        device.pass().await;
    }
}

// `world.editor` is an admin here and took the owner's new key. `world.viewer` edits and hasn't.
async fn the_owner_rotates_after_it(world: &World) {
    the_admin_confirms_the_owner(world).await;
    the_owner_rotates(world).await;
}

async fn the_admin_confirms_the_owner(world: &World) {
    let admin = &world.editor;
    accept_the_owner_s_new_key(world, admin).await;
    admin
        .keys
        .confirm_member(world.team, world.owner.account, ShownAs::default())
        .await
        .unwrap();
    admin.pass().await;
    world.owner.pass().await;
}

async fn the_owner_rotates(world: &World) {
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    world.owner.pass().await;
    world.viewer.pass().await;
}

async fn an_admin_and_an_editor(world: &World) {
    let (admin, editor) = (&world.editor, &world.viewer);
    world.server.set_role(world.team, admin.account, Some(Role::Admin));
    world.server.set_role(world.team, editor.account, Some(Role::Editor));
    for device in [&world.owner, admin, editor] {
        device.pass().await;
    }
}

// The owner changed their key, rotated the team and left. The editor is asked about them though no list has them any more.
#[tokio::test]
async fn a_version_behind_the_new_key_of_someone_who_left_names_them_and_is_taken_once_compared() {
    let world = shared_world().await;
    let (admin, editor) = (&world.editor, &world.viewer);
    an_admin_and_an_editor(&world).await;
    the_owner_changes_their_key(&world).await;
    assert_eq!(
        editor.keys.team_keys(world.team).await.unwrap().next_waits_for,
        None,
        "no version waits yet"
    );
    the_owner_rotates_after_it(&world).await;
    let left = world.owner.account;
    world.server.set_role(world.team, left, None);
    world.server.set_role(world.team, admin.account, Some(Role::Owner));
    editor.pass().await;

    let keys = editor.keys.team_keys(world.team).await.unwrap();
    assert!(keys.members.iter().all(|member| member.account != left));
    let waits_for = Some(NextVersionWait {
        account: left,
        words_differ: false,
    });
    assert_eq!(keys.next_waits_for, waits_for);
    let had = versions_wrapped_to(&world.server, world.team, left);

    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        for device in [editor, admin] {
            device.pass().await;
        }
    }
    let taken = editor.keys.team_keys(world.team).await.unwrap();
    assert_eq!((taken.next_waits_for, taken.state), (None, KeyVersionState::Ok));
    assert!(taken.version > keys.version);
    assert_eq!(versions_wrapped_to(&world.server, world.team, left), had);
}

// Whoever wrote the lost version left, so nobody puts it back. The new owner's device took it and waits for it, the
// editor's waits behind the changed key, and both go on in a vault with a key of its own (0152).
#[tokio::test]
async fn a_new_vault_takes_what_the_team_needs_while_a_lost_version_keeps_the_old_key_waiting() {
    let world = shared_world().await;
    let (admin, editor) = (&world.editor, &world.viewer);
    an_admin_and_an_editor(&world).await;
    the_owner_changes_their_key(&world).await;
    the_admin_confirms_the_owner(&world).await;
    world.server.set_rotation_due(world.team, true);
    let backup = world.server.backup();
    the_owner_rotates(&world).await;
    admin.pass().await;
    world.server.restore(&backup);
    world.server.set_role(world.team, world.owner.account, None);
    world.server.set_role(world.team, admin.account, Some(Role::Owner));
    for _ in 0..3 {
        for device in [admin, editor] {
            device.pass().await;
        }
    }
    let waits = admin.keys.team_keys(world.team).await.unwrap();
    assert_eq!(waits.stopped_cause, Some(StoppedCause::RestoreWait));
    let held = editor.keys.team_keys(world.team).await.unwrap();
    assert!(held.next_waits_for.is_some());
    for device in [admin, editor] {
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 1"));
    }

    let vault = admin
        .sync
        .make_vault(world.team, "Shared".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    admin.pass().await;
    let shown = admin.keys.fingerprint(editor.account).await.unwrap();
    admin
        .keys
        .words_compared(editor.account, shown.ik, ShownAs::default())
        .await
        .unwrap();
    admin
        .sync
        .put_vault_person(vault, editor.account, Role::Editor, ShownAs::default())
        .await
        .unwrap();
    admin.pass().await;
    let (old, new) = (LibraryPlace::Team(world.team), LibraryPlace::Team(vault));
    let moved = admin.sync.move_queries(moving(old, new, FIRST)).await.unwrap();
    let gone_here = QueryMoved {
        moved: 1,
        ..QueryMoved::default()
    };
    assert_eq!(moved, gone_here);
    for device in [admin, editor, editor] {
        device.pass().await;
    }
    assert_eq!(sql(editor, vault, FIRST).as_deref(), Some("select 1"));
    assert!(world.row(QUERY, &id(FIRST)).deleted.is_none(), "the deletion waits");
    let edited = publish(editor, vault, vec![query(FIRST, "Users", "select 11")]).await;
    assert_eq!((edited.unsent, edited.problem), (0, None));
    admin.pass().await;
    assert_eq!(sql(admin, vault, FIRST).as_deref(), Some("select 11"));
    let shared = publish_connection(admin, vault, connection("Shop", 5432, password())).await;
    assert_eq!((shared.unsent, shared.problem), (0, None));
    editor.pass().await;
    approve_all(editor).await;
    let secrets = editor.sync.team_connection_secrets(vault, id(CONNECTION)).await;
    assert_eq!(secrets.unwrap().len(), 1);
}

// The person put them in and compared their words before this device read the version that waits.
#[tokio::test]
async fn someone_added_before_the_key_waits_gets_it_once_the_person_took_it() {
    let world = shared_world().await;
    let held = &world.viewer;
    an_admin_and_an_editor(&world).await;
    world.server.set_role(world.team, held.account, Some(Role::Admin));
    the_owner_changes_their_key(&world).await;
    the_admin_confirms_the_owner(&world).await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let added = joined(&world.server, account, "dev_added", world.dir.path()).await;
    held.pass().await;
    let shown = held.keys.fingerprint(account).await.unwrap();
    held.keys
        .words_compared(account, shown.ik, ShownAs::default())
        .await
        .unwrap();
    assert!(
        held.keys
            .confirm_once_read(world.team, account, ShownAs::default())
            .await
            .unwrap()
    );
    the_owner_rotates(&world).await;
    assert_eq!(access(held).await, Some(TeamAccess::CompareWords));
    added.pass().await;
    assert!(!added.keys.team_keys(world.team).await.unwrap().holder);

    accept_the_owner_s_new_key(&world, held).await;
    for _ in 0..2 {
        held.pass().await;
    }
    added.pass().await;
    assert!(added.keys.team_keys(world.team).await.unwrap().holder);
}

// The backup the server came back from lacks the version the editor can't take yet, and the rotation is due again. One
// of the editor's own in its place would end the team's key on every device that has the first. The editor's own key
// change owes the team a rotation too.
#[tokio::test]
async fn a_restored_team_s_rotation_waits_for_the_version_behind_the_owner_s_key_change() {
    for changes_keys in [false, true] {
        let case = format!("changes keys {changes_keys}");
        let mut world = shared_world().await;
        let account = new_account();
        world.server.set_role(world.team, account, Some(Role::Editor));
        let editor = Device::with_team_library(&world.server, account, "dev_late", world.dir.path()).await;
        let recovery_key = editor.genesis().await;
        editor.pass().await;
        world.owner.pass().await;
        world
            .owner
            .keys
            .confirm_member(world.team, account, ShownAs::default())
            .await
            .unwrap();
        world.viewer = editor;
        let (admin, editor) = (&world.editor, &world.viewer);
        an_admin_and_an_editor(&world).await;
        the_owner_changes_their_key(&world).await;
        the_admin_confirms_the_owner(&world).await;
        world.server.set_rotation_due(world.team, true);
        let backup = world.server.backup();
        the_owner_rotates(&world).await;
        assert_eq!(access(editor).await, Some(TeamAccess::CompareWords), "{case}");
        let lost = world.owner.keys.team_keys(world.team).await.unwrap().version.unwrap();
        let held = editor.keys.team_keys(world.team).await.unwrap().version.unwrap();
        assert_eq!(held.next().unwrap(), lost, "{case}");
        let next = format!("{}/team/{}", uuid_to_wire(world.team.0), lost.get());
        let version = || {
            let stored = world.server.stored(world.scope(), "key.version", &next);
            stored.map(|stored| stored.fields)
        };
        let real = version();
        assert!(real.is_some(), "{case}");
        world.server.restore(&backup);
        assert_eq!(version(), None, "the backup is older: {case}");

        editor.pass().await;
        if changes_keys {
            let review = editor.keys.begin_removal(recovery_key, Vec::new()).await.unwrap();
            let changed = editor.keys.finish_removal(review.review, Vec::new(), Vec::new());
            changed.await.unwrap();
        }
        for _ in 0..2 {
            editor.pass().await;
        }
        assert_eq!(version(), None, "the editor's device wrote its own: {case}");
        let refused = editor.keys.rotate_team(world.team, Vec::new()).await.unwrap_err();
        assert_eq!(refused.code(), "sync.team_library.key_stopped", "{case}");
        let refused = editor
            .keys
            .confirm_member(world.team, admin.account, ShownAs::default())
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "sync.team_library.key_stopped", "{case}");
        assert_eq!(version(), None, "{case}");

        for _ in 0..2 {
            world.owner.pass().await;
        }
        assert_eq!(version(), real, "{case}");
        accept_the_owner_s_new_key(&world, editor).await;
        for _ in 0..4 {
            for device in [editor, &world.owner, admin] {
                device.pass().await;
            }
        }
        let newest = world.owner.keys.team_keys(world.team).await.unwrap().version;
        assert!(newest >= Some(lost), "{case}");
        for device in [&world.owner, admin, editor] {
            let keys = device.keys.team_keys(world.team).await.unwrap();
            assert_eq!((keys.version, keys.state), (newest, KeyVersionState::Ok), "{case}");
        }
        let sent = publish(editor, world.team, vec![query(FIRST, "Users", "select 7")]).await;
        assert_eq!((sent.unsent, sent.problem), (0, None), "{case}");
        world.owner.pass().await;
        assert_eq!(
            sql(&world.owner, world.team, FIRST).as_deref(),
            Some("select 7"),
            "{case}"
        );
    }
}

// Another admin took the owner's new key and the owner rotated the team, so nobody started it over.
#[tokio::test]
async fn an_ordinary_version_behind_the_owner_s_key_change_holds_the_team_but_is_no_restart() {
    let world = shared_world().await;
    let editor = &world.viewer;
    an_admin_and_an_editor(&world).await;
    the_owner_changes_their_key(&world).await;
    assert_eq!(access(editor).await, Some(TeamAccess::Ready));
    let sent = publish(editor, world.team, vec![query(FIRST, "Users", "select 8")]).await;
    assert_eq!(sent.unsent, 0, "the key change alone holds no edit");
    the_owner_rotates_after_it(&world).await;
    // The device holds the edits back itself, so it doesn't take a server that refuses them.
    world.server.take_older_versions();

    assert_eq!(access(editor).await, Some(TeamAccess::CompareWords));
    let sealing = editor.keys.vault_sealing_key(world.team).await.unwrap_err();
    assert_eq!(sealing.code(), "sync.not_allowed");
    let before = world.row(QUERY, &id(FIRST)).revision;
    an_edit_waits(&world, editor).await;
    let sent = publish_connection(editor, world.team, connection("Shop", 5432, password())).await;
    assert_eq!(sent.problem.as_deref(), Some("sync.team_library.key_stopped"));
    editor.pass().await;
    assert_eq!(unsent(editor).await, 2);
    assert_eq!(world.row(QUERY, &id(FIRST)).revision, before);
    for (kind, record) in [(LIBRARY_CONNECTION, id(CONNECTION)), ("secret_envelope", envelope())] {
        assert!(world.server.stored(world.scope(), kind, &record).is_none(), "{kind}");
    }

    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        editor.pass().await;
    }
    assert_eq!(access(editor).await, Some(TeamAccess::Ready));
    assert_eq!(unsent(editor).await, 0);
    let newest = editor.keys.team_keys(world.team).await.unwrap().version;
    let sealing = editor.keys.vault_sealing_key(world.team).await.unwrap();
    assert_eq!(Some(sealing.version()), newest);
    let newest = newest.map(|version| version.get());
    assert!(newest > Some(1));
    assert_eq!(world.body(FIRST)["kv"], json!(newest));
    for (kind, record) in [(LIBRARY_CONNECTION, id(CONNECTION)), ("secret_envelope", envelope())] {
        assert_eq!(world.row(kind, &record).fields.unwrap()["kv"], json!(newest), "{kind}");
    }
    world.owner.pass().await;
    approve_all(&world.owner).await;
    assert_eq!(passwords(&world.owner, &world).await, ["s3cret"]);
}

// Only its passwords are sealed. The connection waits with its new one, so nobody gets it without.
#[tokio::test]
async fn an_unencrypted_team_s_new_password_waits_for_the_owner_s_words_with_its_connection() {
    let world = unsealed_world().await;
    let editor = &world.viewer;
    an_admin_and_an_editor(&world).await;
    the_owner_changes_their_key(&world).await;
    the_owner_rotates_after_it(&world).await;
    world.server.take_older_versions();

    let sent = publish(editor, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!((sent.edits, sent.unsent, sent.problem), (1, 0, None));
    let sent = publish_connection(editor, world.team, connection("Shop", 5432, password())).await;
    assert_eq!(
        (sent.edits, sent.unsent, sent.problem.as_deref()),
        (2, 2, Some("sync.team_library.key_stopped"))
    );
    let parts = [(LIBRARY_CONNECTION, id(CONNECTION)), ("secret_envelope", envelope())];
    for (kind, record) in &parts {
        assert!(world.server.stored(world.scope(), kind, record).is_none(), "{kind}");
    }

    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        editor.pass().await;
    }
    let newest = editor.keys.team_keys(world.team).await.unwrap().version.unwrap();
    assert!(newest > v(1));
    for (kind, record) in &parts {
        assert!(world.row(kind, record).deleted.is_none(), "{kind}");
    }
    assert_eq!(
        world.row("secret_envelope", &envelope()).fields.unwrap()["kv"],
        newest.get()
    );
    world.owner.pass().await;
    approve_all(&world.owner).await;
    assert_eq!(passwords(&world.owner, &world).await, ["s3cret"]);
}

// As above, with a restart. Accepting the owner's key ends the team's key here, since this account held the version
// before. The password can't go any more, so the person is told, and the connection goes once they clear it.
#[tokio::test]
async fn an_unencrypted_team_s_new_password_waits_with_its_connection_once_the_key_ended() {
    let world = restarted_by_a_reset_owner(unsealed_world().await).await;
    let editor = &world.editor;
    let sent = publish_connection(editor, world.team, connection("Shop", 5432, password())).await;
    assert_eq!(
        (sent.edits, sent.unsent, sent.problem.as_deref()),
        (2, 2, Some("sync.team_library.not_confirmed"))
    );

    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        editor.pass().await;
    }

    let keys = editor.keys.team_keys(world.team).await.unwrap();
    assert_eq!(keys.state, KeyVersionState::Ended);
    let stored = |kind: &str, record: String| world.server.stored(world.scope(), kind, &record);
    assert!(stored(LIBRARY_CONNECTION, id(CONNECTION)).is_none());
    assert!(stored("secret_envelope", envelope()).is_none());
    let sent = publish_connection(editor, world.team, connection("Store", 5432, TeamSecrets::Keep)).await;
    assert_eq!(
        (sent.unsent, sent.problem.as_deref()),
        (1, Some("sync.team_library.key_ended"))
    );

    // One save that also sets another secret waits whole, so the connection never goes without what it set.
    let both = TeamSecrets::Edit {
        set: vec![TeamSecret {
            kind: SecretKind::SshPassword,
            value: SecretString::from("tunnel".to_owned()),
        }],
        cleared: vec![SecretKind::Password],
    };
    let sent = publish_connection(editor, world.team, connection("Store", 5432, both)).await;
    assert_eq!(
        (sent.unsent, sent.problem.as_deref(), sent.secrets_left_out),
        (
            1,
            Some("sync.team_library.key_ended"),
            Some(SecretsLeftOut::NotConfirmed)
        )
    );
    assert!(stored(LIBRARY_CONNECTION, id(CONNECTION)).is_none());

    let sent = publish_connection(editor, world.team, connection("Store", 5432, clearing())).await;
    assert_eq!((sent.unsent, sent.problem, sent.secrets_left_out), (0, None, None));
    assert!(stored(LIBRARY_CONNECTION, id(CONNECTION)).is_some());
    assert!(stored("secret_envelope", envelope()).is_none());
}

// The team's own password can't be cleared without the key, so the connection waits until the person discards the edit.
#[tokio::test]
async fn once_the_key_ended_a_connection_with_the_team_s_password_goes_after_a_discard() {
    let world = unsealed_world().await;
    let sent = publish_connection(&world.editor, world.team, connection("Shop", 5432, password())).await;
    assert_eq!((sent.edits, sent.unsent, sent.problem), (2, 0, None));
    let world = restarted_by_a_reset_owner(world).await;
    let editor = &world.editor;
    let other = TeamSecrets::Set(vec![TeamSecret {
        kind: SecretKind::Password,
        value: SecretString::from("0ther".to_owned()),
    }]);
    publish_connection(editor, world.team, connection("Store", 5432, other)).await;
    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        editor.pass().await;
    }
    let name = || world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap()["name"].clone();
    let password_revision = world.row("secret_envelope", &envelope()).revision;
    assert_eq!(name(), "Shop");
    let sent = publish_connection(editor, world.team, connection("Store", 5432, clearing())).await;
    assert_eq!(
        (sent.unsent, sent.problem.as_deref(), sent.secrets_left_out),
        (
            1,
            Some("sync.team_library.key_ended"),
            Some(SecretsLeftOut::NotConfirmed)
        )
    );
    assert_eq!(name(), "Shop");

    editor.sync.discard_team_edits(Some(world.team)).await.unwrap();
    let sent = publish_connection(editor, world.team, connection("Store", 5432, TeamSecrets::Keep)).await;
    assert_eq!((sent.unsent, sent.problem), (0, None));
    assert_eq!(name(), "Store");
    assert_eq!(world.row("secret_envelope", &envelope()).revision, password_revision);
}

// With no password of its own waiting the connection goes up, and the publish says that the team keeps the password, also
// one sealed under the new key, which this device holds unopened.
#[tokio::test]
async fn once_the_key_ended_clearing_the_team_s_password_says_that_it_stays() {
    for newer in [false, true] {
        let world = unsealed_world().await;
        let first = if newer { TeamSecrets::Keep } else { password() };
        publish_connection(&world.editor, world.team, connection("Shop", 5432, first)).await;
        world.owner.pass().await;
        approve_all(&world.owner).await;
        let world = restarted_by_a_reset_owner(world).await;
        let editor = &world.editor;
        if newer {
            let sent = publish_connection(&world.owner, world.team, connection("Shop", 5432, password())).await;
            assert_eq!((sent.unsent, sent.problem), (0, None));
        }
        accept_the_owner_s_new_key(&world, editor).await;
        for _ in 0..2 {
            editor.pass().await;
        }
        assert_eq!(copies_here(editor, &world), usize::from(!newer));

        let sent = publish_connection(editor, world.team, connection("Store", 5432, clearing())).await;
        assert_eq!(
            (sent.unsent, sent.problem, sent.secrets_left_out),
            (0, None, Some(SecretsLeftOut::NotConfirmed)),
            "newer {newer}"
        );
        let connection = world.row(LIBRARY_CONNECTION, &id(CONNECTION));
        assert_eq!(connection.fields.unwrap()["name"], "Store");
        assert!(password_lives(&world), "newer {newer}");
    }
}

// The removal took the team's password, and the copy kept for Keep Mine is cleared with the rest.
#[tokio::test]
async fn once_the_key_ended_keep_mine_brings_back_no_password_the_person_cleared() {
    let world = unsealed_world().await;
    publish(&world.editor, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
    publish_connection(&world.editor, world.team, connection("Shop", 5432, password())).await;
    world.owner.pass().await;
    approve_all(&world.owner).await;
    world.editor.wire.cut_next_push();
    let renamed = connection("Shop 2", 5432, TeamSecrets::Keep);
    assert_eq!(publish_connection(&world.editor, world.team, renamed).await.unsent, 1);
    remove(&world.owner, &world).await;
    world.editor.pass().await;
    let world = restarted_by_a_reset_owner(world).await;
    let editor = &world.editor;
    accept_the_owner_s_new_key(&world, editor).await;
    for _ in 0..2 {
        editor.pass().await;
    }
    let keys = editor.keys.team_keys(world.team).await.unwrap();
    assert_eq!(keys.state, KeyVersionState::Ended);
    assert_eq!(copies_here(editor, &world), 1);

    let sent = publish_connection(editor, world.team, connection("Shop 3", 5432, clearing())).await;
    assert_eq!((sent.conflicts, sent.secrets_left_out), (1, None));
    assert_eq!(copies_here(editor, &world), 0);
    answer(editor, ConflictChoice::KeepMine).await;
    editor.pass().await;
    let connection = world.row(LIBRARY_CONNECTION, &id(CONNECTION));
    assert!(connection.deleted.is_none());
    assert!(!password_lives(&world));
    assert_eq!(copies_here(editor, &world), 0);
}

// A deletion has nothing sealed in it, so the password doesn't outlive its connection on the server.
#[tokio::test]
async fn a_removed_connection_s_password_goes_while_the_words_wait() {
    let world = unsealed_world().await;
    let editor = &world.viewer;
    an_admin_and_an_editor(&world).await;
    let sent = publish_connection(editor, world.team, connection("Shop", 5432, password())).await;
    assert_eq!((sent.edits, sent.unsent, sent.problem), (2, 0, None));
    the_owner_changes_their_key(&world).await;
    the_owner_rotates_after_it(&world).await;
    let sealing = editor.keys.vault_sealing_key(world.team).await.unwrap_err();
    assert_eq!(sealing.code(), "sync.not_allowed");

    let removed = remove(editor, &world).await;
    assert_eq!((removed.unsent, removed.problem), (0, None));
    for (kind, record) in [(LIBRARY_CONNECTION, id(CONNECTION)), ("secret_envelope", envelope())] {
        assert!(world.row(kind, &record).deleted.is_some(), "{kind}");
    }
}

// The server lost the restart, so the old version is its current one again and it takes what is sealed under it.
#[tokio::test]
async fn nothing_goes_up_under_the_key_from_before_a_restart_the_server_lost() {
    let world = shared_world().await;
    let backup = world.server.backup();
    let world = restarted_by_a_reset_owner(world).await;
    assert_eq!(access(&world.editor).await, Some(TeamAccess::RestartHeld));
    world.server.restore(&backup);
    for _ in 0..2 {
        world.editor.pass().await;
    }

    let before = world.row(QUERY, &id(FIRST)).revision;
    an_edit_waits(&world, &world.editor).await;
    world.editor.pass().await;
    assert_eq!(world.row(QUERY, &id(FIRST)).revision, before);
}

// The server made it up in the owner's name while their new key waits to be compared.
#[tokio::test]
async fn a_next_version_its_signer_never_signed_holds_no_edit() {
    let world = shared_world().await;
    the_owner_changes_their_key(&world).await;
    let owner = Lost::of(&world.owner).await;
    let key = ScopeKey::generate().unwrap();
    let body =
        |number| -> Value { serde_json::from_str(&owner.version(world.team, number, &key).fields_json()).unwrap() };
    let next = owner.version(world.team, 2, &key).id;
    let mut fields = body(2);
    fields["sig"] = body(3)["sig"].clone();
    assert!(fields["sig"].is_string() && fields != body(2));
    let kind = KindName::parse(next.kind().name()).unwrap();
    world.server.plant_kind(world.scope(), kind, &next.to_wire(), fields);
    world.server.take_older_versions();
    world.editor.pass().await;

    assert_eq!(access(&world.editor).await, Some(TeamAccess::Ready));
    let sent = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 8")]).await;
    assert_eq!((sent.edits, sent.unsent, sent.problem), (1, 0, None));
}

// The process dies once the stores took a page and before its commit lands, and the server moves on before the next one.
#[tokio::test]
async fn a_pull_killed_before_its_commit_makes_no_conflict_of_the_next_edit() {
    for sealed in [false, true] {
        let world = plain_world().await;
        if sealed {
            turn_on(&world).await;
            assert_converted(&world).await;
        }
        edit_users(&world, "select 8").await;
        world.viewer.kill.store(true, std::sync::atomic::Ordering::SeqCst);
        world.owner.kill.store(true, std::sync::atomic::Ordering::SeqCst);
        for device in [&world.viewer, &world.owner] {
            assert!(device.try_pass().await.is_err());
            assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 8"));
        }

        edit_users(&world, "select 9").await;
        for device in [&world.viewer, &world.owner] {
            device.pass().await;
            assert!(device.sync.conflicts().await.unwrap().is_empty(), "sealed {sealed}");
            assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 9"));
            assert_eq!(unsent(device).await, 0);
        }
    }
}

// As above, with nothing new on the server: the page comes again as it landed.
#[tokio::test]
async fn a_pull_killed_before_its_commit_leaves_nothing_to_send() {
    for sealed in [false, true] {
        for removed in [false, true] {
            let at = format!("sealed {sealed} removed {removed}");
            let world = plain_world().await;
            if sealed {
                turn_on(&world).await;
                assert_converted(&world).await;
            }
            world.owner.pass().await;
            if removed {
                let item = TeamItemRef {
                    kind: TeamLibraryKind::Query,
                    id: id(FIRST),
                };
                world
                    .editor
                    .sync
                    .remove_team_items(world.team, vec![item])
                    .await
                    .unwrap();
            } else {
                edit_users(&world, "select 8").await;
            }
            let expected = (!removed).then_some("select 8");
            for device in [&world.viewer, &world.owner] {
                device.kill.store(true, std::sync::atomic::Ordering::SeqCst);
                assert!(device.try_pass().await.is_err(), "{at}");
                assert_eq!(sql(device, world.team, FIRST).as_deref(), expected, "{at}");
            }

            let before = pushes(&world.owner, &world);
            for device in [&world.viewer, &world.owner] {
                for _ in 0..2 {
                    device.pass().await;
                }
                assert_eq!(unsent(device).await, 0, "{at}");
                assert_eq!(sql(device, world.team, FIRST).as_deref(), expected, "{at}");
            }
            assert_eq!(pushes(&world.owner, &world), before, "{at}");
        }
    }
}

// The page the kill cut short brings the team's next copy of an item with an open conflict.
#[tokio::test]
async fn a_pull_killed_before_its_commit_ends_the_conflicts_it_settled_and_no_other() {
    for sealed in [false, true] {
        for (sql_now, open) in [("select 'mine'", 0), ("select 'third'", 1)] {
            let at = format!("sealed {sealed} {sql_now}");
            let world = plain_world().await;
            if sealed {
                turn_on(&world).await;
                assert_converted(&world).await;
            }
            world.owner.pass().await;
            world.owner.wire.cut_next_push();
            publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 'mine'")]).await;
            edit_users(&world, "select 'theirs'").await;
            world.owner.pass().await;
            assert_eq!(world.owner.sync.conflicts().await.unwrap().len(), 1, "{at}");

            publish(&world.editor, world.team, vec![query(FIRST, "New name", sql_now)]).await;
            world.owner.kill.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(world.owner.try_pass().await.is_err(), "{at}");
            world.owner.pass().await;

            let conflicts = world.owner.sync.conflicts().await.unwrap();
            assert_eq!(conflicts.len(), open, "{at}");
            for conflict in conflicts {
                let theirs = ConflictChoice::KeepTheirs;
                world
                    .owner
                    .sync
                    .resolve_conflict(conflict.key, conflict.digest, theirs)
                    .await
                    .unwrap();
            }
            world.owner.pass().await;
            assert_eq!(unsent(&world.owner).await, 0, "{at}");
            for device in [&world.owner, &world.editor] {
                device.pass().await;
                assert_eq!(sql(device, world.team, FIRST).as_deref(), Some(sql_now), "{at}");
            }
        }
    }
}

async fn delete_users(world: &World) {
    let item = TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(FIRST),
    };
    world
        .editor
        .sync
        .remove_team_items(world.team, vec![item])
        .await
        .unwrap();
}

// The editor publishes over their own deletion, which asks first.
async fn bring_users_back(world: &World, text: &str) {
    edit_users(world, text).await;
    let conflict = world.editor.sync.conflicts().await.unwrap().remove(0);
    let mine = ConflictChoice::KeepMine;
    world
        .editor
        .sync
        .resolve_conflict(conflict.key, conflict.digest, mine)
        .await
        .unwrap();
    world.editor.pass().await;
    assert_eq!(unsent(&world.editor).await, 0);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Nothing,
    AnotherDeletion,
    TheTextBack,
    AnotherText,
}

// The deletion meets a conflict whose store shows the team's text, and the pull after it settles the item again.
#[tokio::test]
async fn keep_mine_has_the_person_s_text_whatever_follows_a_deletion() {
    for (sealed, killed) in [(false, false), (false, true), (true, false), (true, true)] {
        for next in [
            Next::Nothing,
            Next::AnotherDeletion,
            Next::TheTextBack,
            Next::AnotherText,
        ] {
            for typed_since in [false, true] {
                let at = format!("sealed {sealed} killed {killed} {next:?} typed since {typed_since}");
                let world = plain_world().await;
                if sealed {
                    turn_on(&world).await;
                    assert_converted(&world).await;
                }
                world.owner.pass().await;
                world.owner.wire.cut_next_push();
                publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 'mine'")]).await;
                edit_users(&world, "select 'theirs'").await;
                world.owner.pass().await;
                delete_users(&world).await;
                if killed {
                    world.owner.kill.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                assert_eq!(world.owner.try_pass().await.is_err(), killed, "{at}");
                let mut mine = "select 'mine'";
                if typed_since {
                    mine = "select 'newer'";
                    publish(&world.owner, world.team, vec![query(FIRST, "Users", mine)]).await;
                }
                match next {
                    Next::Nothing => {}
                    Next::AnotherDeletion => {
                        bring_users_back(&world, "select 'back'").await;
                        delete_users(&world).await;
                    }
                    Next::TheTextBack => bring_users_back(&world, "select 'theirs'").await,
                    Next::AnotherText => bring_users_back(&world, "select 'back'").await,
                }
                world.owner.pass().await;

                let mut conflicts = world.owner.sync.conflicts().await.unwrap();
                assert_eq!(conflicts.len(), 1, "{at}");
                let conflict = conflicts.remove(0);
                assert_eq!(conflict.mine.as_ref().unwrap()["query"], mine, "{at}");
                let theirs = conflict.theirs.as_ref().map(|theirs| theirs["query"].clone());
                let team = match next {
                    Next::Nothing | Next::AnotherDeletion => None,
                    Next::TheTextBack => Some(json!("select 'theirs'")),
                    Next::AnotherText => Some(json!("select 'back'")),
                };
                assert_eq!(theirs, team, "{at}");
                world
                    .owner
                    .sync
                    .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
                    .await
                    .unwrap();
                world.owner.pass().await;
                assert_eq!(unsent(&world.owner).await, 0, "{at}");
                for device in [&world.owner, &world.editor] {
                    device.pass().await;
                    assert_eq!(sql(device, world.team, FIRST).as_deref(), Some(mine), "{at}");
                }
            }
        }
    }
}

// The owner's clean-up after a restart cannot know what their other computer still holds.
#[tokio::test]
async fn a_clean_up_after_a_restart_does_not_delete_what_only_the_other_computer_holds() {
    let world = shared_world().await;
    let second = second_device(&world).await;
    let queries = vec![query(SECOND, "Orders", "select 2")];
    publish(&world.editor, world.team, queries).await;
    second.pass().await;
    assert_eq!(sql(&second, world.team, SECOND).as_deref(), Some("select 2"));
    let world = start_over(world).await;
    world.owner.keys.restart_team(world.team, Vec::new()).await.unwrap();
    for _ in 0..2 {
        world.owner.pass().await;
    }
    let removed = world.owner.sync.remove_unreadable_team_items(world.team).await.unwrap();
    assert_eq!(removed, 1);
    assert_eq!(world.open(SECOND).await.2, RecordBody::Deleted);

    let second = second
        .signed_in_again("dev_owner_3", &world.dir.path().join("state"))
        .await;
    second.pass().await;
    approve_second(&world, &second).await;
    second.pass().await;
    assert_eq!(sql(&second, world.team, SECOND).as_deref(), Some("select 2"));
    let open = second.sync.conflicts().await.unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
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

// The owner's edit waits while the server's other change of the same item is asked about, or was turned down: sealed with
// the edit, that change would go to everyone under the owner's name.
#[tokio::test]
async fn an_edit_never_seals_a_change_of_the_server_s_the_owner_did_not_take() {
    for (refuse, hidden) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("refuse {refuse}, hidden {hidden}");
        let world = connection_world().await;
        world.server.require_sealed(world.team);
        let edit = connection("Shop 2", 5432, TeamSecrets::Keep);
        assert_eq!(publish_connection(&world.owner, world.team, edit).await.unsent, 1);
        let mut changed = json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432,
            "database": "shop", "username": "app"});
        let member = if hidden { "x_future" } else { "host" };
        changed[member] = json!("elsewhere");
        plant_connection(&world, &id(CONNECTION), changed);
        world.owner.pass().await;
        assert_eq!(world.owner.sync.approvals().await.unwrap().len(), 1, "{case}");
        if refuse {
            refuse_all(&world.owner).await;
        }

        turn_on(&world).await;
        settle(&world).await;

        let row = world.row(LIBRARY_CONNECTION, &id(CONNECTION));
        assert!(!is_sealed(&row.fields.unwrap()), "{case}");
        let asks = asked(&world).await;
        let reason = if refuse {
            TeamUndecidedReason::NotApplied
        } else {
            TeamUndecidedReason::WaitingForApproval
        };
        assert_eq!(asks.undecided.len(), 1, "{case}");
        assert_eq!(asks.undecided[0].reason, reason, "{case}");

        answer_all(&world, true).await;
        settle(&world).await;
        settle(&world).await;
        assert_eq!(state(&world), Some(LibraryState::Sealed), "{case}");
        let RecordBody::Fields(body) = opened(&world, LIBRARY_CONNECTION, &id(CONNECTION)).await else {
            unreachable!("{case}");
        };
        assert_eq!(
            (&body["name"], &body[member]),
            (&json!("Shop 2"), &json!("elsewhere")),
            "{case}"
        );
        assert_eq!(unsent(&world.owner).await, 0, "{case}");
    }
}

// The app knows no name for the kind, and the team is no more encrypted for it.
#[tokio::test]
async fn an_unknown_kind_in_the_clear_counts_against_a_team_called_encrypted() {
    let mut world = plain_world().await;
    turn_on(&world).await;
    assert_converted(&world).await;
    assert_eq!(waiting(&world.viewer).await, 0);
    let kind = KindName::parse("library_snippet").unwrap();
    let body = json!({"name": "Clean", "run": "rm -rf"});
    world.server.plant_kind(world.scope(), kind, &id(THIRD), body);
    world.viewer.pass().await;
    assert_eq!(waiting(&world.viewer).await, 1);
    world.server.expire_cursors();
    world.viewer = world.viewer.restarted().await;
    world.viewer.pass().await;
    assert_eq!(waiting(&world.viewer).await, 1);
}

// The oldest build that may open a device's state file, read from a copy since the store holds the file.
async fn oldest_reader(file: &std::path::Path) -> i64 {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("state.sqlite");
    let beside = |path: &std::path::Path| {
        let mut name = path.as_os_str().to_owned();
        name.push("-wal");
        std::path::PathBuf::from(name)
    };
    std::fs::copy(file, &copy).unwrap();
    std::fs::copy(beside(file), beside(&copy)).unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&copy);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    let reader = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    reader
}

// Going back to the version before costs nothing until a team is encrypted: its state file still opens there.
#[tokio::test]
async fn only_an_encrypted_team_keeps_the_version_before_out_of_the_state_file() {
    let world = connection_world().await;
    let (owner, owner_file) = world.owner.on_disk(world.dir.path()).await;
    let (editor, editor_file) = world.editor.on_disk(world.dir.path()).await;
    let (viewer, viewer_file) = world.viewer.on_disk(world.dir.path()).await;
    let files = [owner_file, editor_file, viewer_file];
    let world = World {
        owner,
        editor,
        viewer,
        ..world
    };
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    settle(&world).await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
    for file in &files {
        assert_eq!(oldest_reader(file).await, 4, "{}", file.display());
    }

    turn_on(&world).await;
    settle(&world).await;

    assert_eq!(state(&world), Some(LibraryState::Sealed));
    for file in &files {
        assert_eq!(oldest_reader(file).await, 5, "{}", file.display());
    }
}
