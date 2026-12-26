// A team's library end to end on the fake server once it is encrypted (0152): what goes up, which copies count, and what
// a device that saw the marker refuses from a server that says otherwise.

use std::sync::Arc;

use secrecy::SecretString;
use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{RecordBody, RecordToOpen, RecordToSeal, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{FloorCopy, HeldReason, HeldRow, Row, RowKey, RowRange, Table};
use tablepro_sync::api::team_library::{
    TeamConnection, TeamItemRef, TeamLibraryControl, TeamPublish, TeamQuery, TeamSecret, TeamSecrets,
};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{ScopeOwner, StoredRecord};
use uuid::Uuid;

use super::device::Device;
use super::harness::new_account;

const FIRST: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00A1;
const SECOND: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00A2;
const QUERY: &str = "library_query";

fn id(query: u128) -> String {
    Uuid::from_u128(query).hyphenated().to_string()
}

fn query(query: u128, name: &str, sql: &str) -> TeamQuery {
    TeamQuery {
        id: Uuid::from_u128(query),
        name: name.to_owned(),
        query: sql.to_owned(),
        keyword: None,
        folder: None,
        connection: None,
        sort_order: 0,
    }
}

// Exactly a sealed body, which says nothing of an item but its size.
fn is_sealed(fields: &Value) -> bool {
    tablepro_keys::body::parse_sealed(fields.to_string().as_bytes()).is_ok()
}

fn v(version: u32) -> Version {
    Version::new(version).unwrap()
}

struct World {
    server: Arc<FakeServer>,
    team: TeamId,
    owner: Device,
    editor: Device,
    viewer: Device,
    _dir: tempfile::TempDir,
}

async fn joined(server: &Arc<FakeServer>, account: AccountId, row: &str, dir: &std::path::Path) -> Device {
    let device = Device::with_team_library(server, account, row, dir).await;
    device.genesis().await;
    device.pass().await;
    device
}

async fn publish(device: &Device, team: TeamId, queries: Vec<TeamQuery>) -> TeamPublish {
    device
        .sync
        .publish_team_saved_queries(team, Vec::new(), queries)
        .await
        .unwrap()
}

// An owner with the team's key, and an editor and a viewer it confirmed, on a server that lists no `sealed_library` yet.
async fn unsealed_world() -> World {
    let server = FakeServer::new();
    let (owner_id, editor_id, viewer_id) = (new_account(), new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(
        team,
        &[
            (owner_id, Role::Owner),
            (editor_id, Role::Editor),
            (viewer_id, Role::Member),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let owner = joined(&server, owner_id, "dev_owner", dir.path()).await;
    owner.keys.create_team_keys(team).await.unwrap();
    let editor = joined(&server, editor_id, "dev_editor", dir.path()).await;
    let viewer = joined(&server, viewer_id, "dev_viewer", dir.path()).await;
    owner.pass().await;
    owner.keys.confirm_member(team, editor_id).await.unwrap();
    owner.keys.confirm_member(team, viewer_id).await.unwrap();
    editor.pass().await;
    viewer.pass().await;
    World {
        server,
        team,
        owner,
        editor,
        viewer,
        _dir: dir,
    }
}

// The same team created encrypted, with nothing in it.
async fn sealed_world() -> World {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);
    world.server.set_library(world.team, Some(LibraryState::Sealed));
    world
}

// An encrypted team whose first query every device holds.
async fn shared_world() -> World {
    let world = sealed_world().await;
    let published = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!((published.edits, published.unsent, published.problem), (1, 0, None));
    world.editor.pass().await;
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    world
}

impl World {
    fn scope(&self) -> ScopeOwner {
        ScopeOwner::Team(self.team)
    }

    fn row(&self, kind: &str, record: &str) -> StoredRecord {
        self.server.stored(self.scope(), kind, record).unwrap()
    }

    fn body(&self, record: u128) -> Value {
        self.row(QUERY, &id(record)).fields.unwrap()
    }

    fn marker(&self) -> Option<StoredRecord> {
        self.server.stored(self.scope(), "library_state", "state")
    }

    async fn seal(&self, by: &Device, kind: Kind, record: &str, kv: u32, rv: u32, body: RecordBody) -> Value {
        let mut sealed = by
            .keys
            .seal_team_records(
                self.team,
                v(kv),
                vec![RecordToSeal {
                    kind: tablepro_sync::api::ids::KindName::of(kind),
                    wire_id: record.to_owned(),
                    local_id: record.to_owned(),
                    rv: v(rv),
                    body,
                }],
            )
            .await
            .unwrap();
        sealed.remove(0).fields
    }

    async fn sealed_query(&self, by: &Device, record: u128, kv: u32, rv: u32, sql: &str) -> Value {
        let fields = json!({"name": "Users", "query": sql});
        self.seal(by, Kind::LibraryQuery, &id(record), kv, rv, RecordBody::Fields(fields))
            .await
    }

    async fn open(&self, record: u128) -> (Version, Version, RecordBody) {
        let mut opened = self
            .owner
            .keys
            .open_team_records(
                self.team,
                vec![RecordToOpen {
                    kind: tablepro_sync::api::ids::KindName::of(Kind::LibraryQuery),
                    wire_id: id(record),
                    fields: self.body(record),
                }],
            )
            .await
            .unwrap();
        let opened = opened.records.remove(0).unwrap();
        (opened.kv, opened.rv, opened.body)
    }

    fn plant(&self, record: u128, body: Value) {
        self.server.plant(self.scope(), Kind::LibraryQuery, &id(record), body);
    }

    // The owner's start call, with the marker its app seals.
    async fn start(&self) {
        let state = json!({"state": "sealed"});
        let marker = self
            .seal(
                &self.owner,
                Kind::LibraryState,
                "state",
                1,
                1,
                RecordBody::Fields(state),
            )
            .await;
        self.server.set_sealed_library(true);
        self.server.start_sealing(self.team, marker);
    }

    // No row of the library says anything in the clear.
    fn assert_sealed(&self) {
        for record in self.server.records(self.scope()) {
            if record.kind.as_str().starts_with("library_") {
                assert!(is_sealed(&record.fields.unwrap()), "{}", record.kind.as_str());
            }
        }
    }
}

fn fields(device: &Device, team: TeamId, query: u128) -> Option<Value> {
    device
        .store
        .as_ref()
        .unwrap()
        .team_blocking(&ScopeName::Team(team).wire())
        .unwrap()?
        .items
        .into_iter()
        .find(|item| item.kind == TeamLibraryKind::Query && item.id == id(query))
        .map(|item| item.fields)
}

fn sql(device: &Device, team: TeamId, query: u128) -> Option<String> {
    fields(device, team, query).map(|fields| fields["query"].as_str().unwrap().to_owned())
}

async fn held(device: &Device, team: TeamId) -> Vec<HeldRow> {
    device
        .state
        .begin()
        .await
        .unwrap()
        .scan(&RowRange::Scope(Table::Held, ScopeName::Team(team)))
        .await
        .unwrap()
        .into_iter()
        .filter_map(|row| match row {
            Row::Held(row) => Some(row),
            _ => None,
        })
        .collect()
}

async fn refusals(device: &Device, team: TeamId) -> Vec<Row> {
    let range = RowRange::Scope(Table::Refused, ScopeName::Team(team));
    device.state.begin().await.unwrap().scan(&range).await.unwrap()
}

async fn holds(device: &Device, team: TeamId, query: u128) -> Option<HeldReason> {
    held(device, team)
        .await
        .into_iter()
        .find(|row| row.key.record_id == id(query))
        .map(|row| row.reason)
}

async fn floor(device: &Device, key: RecordKey) -> Option<FloorCopy> {
    match device
        .state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::SealedFloor(key))
        .await
        .unwrap()
    {
        Some(Row::SealedFloor(row)) => row.copy,
        _ => None,
    }
}

fn query_key(team: TeamId, query: u128) -> RecordKey {
    RecordKey::new(ScopeName::Team(team), Kind::LibraryQuery, id(query))
}

fn marker_key(team: TeamId) -> RecordKey {
    RecordKey::new(ScopeName::Team(team), Kind::LibraryState, "state")
}

async fn problem(device: &Device, team: TeamId) -> Option<String> {
    device
        .sync
        .team_scope_status()
        .await
        .unwrap()
        .into_iter()
        .find(|status| status.team == team)
        .and_then(|status| status.problem)
}

async fn unsent(device: &Device) -> usize {
    device.sync.unsent_team_edits().await.unwrap().len()
}

#[tokio::test]
async fn the_first_publish_of_an_encrypted_team_sends_the_marker_then_the_items_sealed() {
    let world = shared_world().await;

    world.assert_sealed();
    let marker = world.marker().expect("the first device that writes sends it");
    assert!(marker.revision < world.row(QUERY, &id(FIRST)).revision);
    assert_eq!(world.open(FIRST).await.0, v(1));
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    let again = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!(again.edits, 0);
    assert_eq!(world.owner.pass().await.pushed, 0);
}

#[tokio::test]
async fn an_edit_and_a_deletion_go_up_as_sealed_writes_at_the_next_revision() {
    let world = shared_world().await;

    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.owner.pass().await;
    assert_eq!(world.open(FIRST).await.1, v(2));
    assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 2"));

    let item = TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(FIRST),
    };
    let removed = world
        .owner
        .sync
        .remove_team_items(world.team, vec![item])
        .await
        .unwrap();
    world.viewer.pass().await;

    assert_eq!((removed.unsent, removed.problem), (0, None));
    assert_eq!(
        world.row(QUERY, &id(FIRST)).deleted,
        None,
        "the server cannot tell a deletion"
    );
    assert_eq!(world.open(FIRST).await, (v(1), v(3), RecordBody::Deleted));
    assert_eq!(sql(&world.viewer, world.team, FIRST), None);
    assert_eq!(world.owner.pass().await.pushed, 0);
}

#[tokio::test]
async fn a_copy_moved_swapped_or_rewritten_is_held_and_the_store_keeps_its_value() {
    let world = shared_world().await;
    let other = world
        .sealed_query(&world.editor, SECOND, 1, 9, "drop table users")
        .await;
    let folder = world
        .seal(
            &world.editor,
            Kind::LibraryFolder,
            &id(FIRST),
            1,
            9,
            RecordBody::Fields(json!({"name": "Users"})),
        )
        .await;
    let mut rewritten = world.sealed_query(&world.editor, FIRST, 1, 9, "drop table users").await;
    rewritten["kv"] = json!(2);

    for body in [other, folder, rewritten] {
        world.plant(FIRST, body);
        world.viewer.pass().await;

        assert!(holds(&world.viewer, world.team, FIRST).await.is_some());
        assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    }
}

#[tokio::test]
async fn an_item_that_names_a_secret_at_any_depth_is_held() {
    let world = shared_world().await;
    let fields = json!({"name": "Users", "query": "select 9", "extra": [{"Password": "s3cret"}]});
    let body = world
        .seal(
            &world.editor,
            Kind::LibraryQuery,
            &id(FIRST),
            1,
            9,
            RecordBody::Fields(fields),
        )
        .await;

    world.plant(FIRST, body);
    world.viewer.pass().await;

    assert_eq!(
        holds(&world.viewer, world.team, FIRST).await,
        Some(HeldReason::Unreadable)
    );
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn an_older_copy_is_refused_and_a_device_that_vouches_and_writes_sends_its_own_back() {
    let world = shared_world().await;
    let first = world.body(FIRST);
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.viewer.pass().await;

    world.plant(FIRST, first);
    world.viewer.pass().await;
    assert_eq!(
        holds(&world.viewer, world.team, FIRST).await,
        Some(HeldReason::Unreadable)
    );
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(world.open(FIRST).await.1, v(1), "a viewer writes nothing back");

    world.editor.pass().await;
    let (kv, rv, body) = world.open(FIRST).await;
    assert_eq!((kv, rv), (v(1), v(3)));
    assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == "select 2"));
    assert_eq!(world.editor.pass().await.pushed, 0);
    world.viewer.pass().await;
    assert_eq!(holds(&world.viewer, world.team, FIRST).await, None);
}

#[tokio::test]
async fn a_pinned_device_sends_no_plaintext_whatever_the_server_says_of_the_team() {
    let world = shared_world().await;
    let edited = || vec![query(FIRST, "Users", "select 2")];

    world.server.set_library(world.team, Some(LibraryState::Off));
    let published = publish(&world.editor, world.team, edited()).await;
    assert_eq!(published.unsent, 1);
    assert_eq!(published.problem.as_deref(), Some("sync.team_library.sealing_undone"));

    world.server.set_library(world.team, None);
    world.editor.pass().await;
    assert_eq!(
        problem(&world.editor, world.team).await.as_deref(),
        Some("sync.team_library.sealing_undone")
    );

    world.server.set_sealed_library(false);
    world.editor.pass().await;
    assert_eq!(
        problem(&world.editor, world.team).await.as_deref(),
        Some("sync.server_too_old")
    );

    world.assert_sealed();
    assert_eq!(world.open(FIRST).await.1, v(1));
    assert_eq!(unsent(&world.editor).await, 1);
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 2"));

    world.server.set_sealed_library(true);
    world.server.set_library(world.team, Some(LibraryState::Sealed));
    world.editor.pass().await;
    assert_eq!(world.open(FIRST).await.1, v(2));
    assert_eq!(problem(&world.editor, world.team).await, None);
}

#[tokio::test]
async fn a_pinned_device_takes_no_unsealed_item() {
    let world = shared_world().await;

    world.plant(FIRST, json!({"name": "Users", "query": "drop table users"}));
    world.plant(SECOND, json!({"name": "New", "query": "drop table users"}));
    world.editor.pass().await;
    world.server.expire_cursors();
    world.editor.pass().await;

    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(sql(&world.editor, world.team, SECOND), None);
    assert_eq!(held(&world.editor, world.team).await.len(), 2);
}

// The rows a team leaves behind say which copies are too old, and nothing an item said.
#[tokio::test]
async fn a_team_listed_again_with_older_items_brings_none_of_them_back() {
    for signs_out in [false, true] {
        let world = shared_world().await;
        publish(
            &world.owner,
            world.team,
            vec![query(FIRST, "Users", "select 1"), query(SECOND, "Old", "select 7")],
        )
        .await;
        let (first, second) = (world.body(FIRST), world.body(SECOND));
        publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 2")]).await;
        world.editor.pass().await;
        assert_eq!(sql(&world.editor, world.team, SECOND), None);

        if signs_out {
            world.editor.sync.delete_team_library_data().await.unwrap();
        } else {
            world.server.set_listed(world.team, false);
            world.editor.pass().await;
            world.server.set_listed(world.team, true);
        }
        let left = floor(&world.editor, query_key(world.team, FIRST)).await.unwrap();
        assert_eq!((left.kv, left.rv, left.wrote, left.fields), (v(1), v(2), false, None));
        assert!(floor(&world.editor, marker_key(world.team)).await.is_some());
        assert_eq!(sql(&world.editor, world.team, FIRST), None);

        let current = world.body(FIRST);
        world.plant(FIRST, first);
        world.plant(SECOND, second);
        world.server.expire_cursors();
        world.editor.pass().await;
        assert_eq!(sql(&world.editor, world.team, FIRST), None);
        assert_eq!(sql(&world.editor, world.team, SECOND), None, "it was deleted");
        assert_eq!(world.open(FIRST).await.1, v(1), "nothing to write back");
        assert_eq!(unsent(&world.editor).await, 0);

        world.plant(FIRST, current);
        world.editor.pass().await;
        assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 2"));
    }
}

#[tokio::test]
async fn a_team_listed_again_as_unencrypted_gets_no_plaintext_from_a_device_that_signed_out_and_in() {
    let world = shared_world().await;
    world.editor.sync.delete_team_library_data().await.unwrap();
    world.server.set_library(world.team, Some(LibraryState::Off));

    let published = publish(&world.editor, world.team, vec![query(SECOND, "New", "select 7")]).await;

    assert_eq!(published.problem.as_deref(), Some("sync.team_library.sealing_undone"));
    assert!(world.server.stored(world.scope(), QUERY, &id(SECOND)).is_none());
}

#[tokio::test]
async fn items_before_the_marker_are_taken_and_none_after_it_in_a_delta_or_a_snapshot() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;

    world.start().await;
    world.plant(SECOND, json!({"name": "Late", "query": "drop table users"}));
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(sql(&world.editor, world.team, SECOND), None);
    assert_eq!(
        holds(&world.editor, world.team, SECOND).await,
        Some(HeldReason::Unreadable)
    );

    world.server.expire_cursors();
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST), None);
    assert_eq!(sql(&world.viewer, world.team, SECOND), None);
    assert_eq!(held(&world.viewer, world.team).await.len(), 2);
    assert_eq!(world.server.library(world.team), Some(LibraryState::Sealing));
}

// An item not converted yet: its unsealed copy came before the marker, so the edit goes up sealed on its tag and merges
// against the copy the device last agreed on.
#[tokio::test]
async fn an_edit_during_the_conversion_goes_up_sealed_and_ends_it_with_the_last_item() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.editor.pass().await;
    world.start().await;

    let published = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.owner.pass().await;

    assert_eq!((published.unsent, published.problem), (0, None));
    world.assert_sealed();
    assert_eq!(world.open(FIRST).await.1, v(1));
    assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(world.server.library(world.team), Some(LibraryState::Sealed));
}

#[tokio::test]
async fn a_plaintext_edit_that_races_the_start_call_goes_up_sealed_in_the_same_pass() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.editor.pass().await;
    world.server.set_sealed_library(true);

    let (reached, release) = world.editor.wire.hold_next_push();
    let edit = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]);
    let (published, ()) = tokio::join!(edit, async {
        reached.notified().await;
        world.start().await;
        release.notify_one();
    });

    assert_eq!((published.unsent, published.problem), (0, None));
    world.assert_sealed();
    assert_eq!(world.open(FIRST).await.1, v(1));
}

#[tokio::test]
async fn an_edit_before_a_rotation_counts_after_it_and_one_slipped_in_later_does_not() {
    let world = shared_world().await;
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    let slipped = world.sealed_query(&world.editor, FIRST, 1, 3, "drop table users").await;
    world.owner.pass().await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();

    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));

    world.plant(FIRST, slipped.clone());
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(
        holds(&world.viewer, world.team, FIRST).await,
        Some(HeldReason::Unreadable)
    );

    // The rule a snapshot has to have, since it says nothing of the order: any version, but nothing below a floor.
    world.server.expire_cursors();
    world.viewer.pass().await;
    assert_eq!(
        sql(&world.viewer, world.team, FIRST).as_deref(),
        Some("drop table users")
    );
}

#[tokio::test]
async fn a_rotation_reseals_nothing_and_the_next_edit_starts_over_under_the_new_version() {
    let world = shared_world().await;
    let before = world.row(QUERY, &id(FIRST));
    world.owner.pass().await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();

    for _ in 0..2 {
        world.owner.pass().await;
        world.editor.pass().await;
    }
    assert_eq!(world.row(QUERY, &id(FIRST)), before);

    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    let (kv, rv, _) = world.open(FIRST).await;
    assert_eq!((kv, rv), (v(2), v(1)));
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
}

#[tokio::test]
async fn an_edit_made_offline_goes_up_under_the_newest_key() {
    let world = shared_world().await;
    world.editor.wire.cut_next_push();
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    assert_eq!(unsent(&world.editor).await, 1);
    world.owner.pass().await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();

    world.editor.pass().await;

    let (kv, rv, _) = world.open(FIRST).await;
    assert_eq!((kv, rv), (v(2), v(1)));
    assert_eq!(unsent(&world.editor).await, 0);
}

#[tokio::test]
async fn a_push_under_a_version_a_rotation_just_ended_seals_again_in_the_same_pass() {
    let world = shared_world().await;
    let (reached, release) = world.editor.wire.hold_next_push();

    let edit = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]);
    let (published, ()) = tokio::join!(edit, async {
        reached.notified().await;
        world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
        release.notify_one();
    });

    assert_eq!((published.unsent, published.problem), (0, None));
    let (kv, rv, _) = world.open(FIRST).await;
    assert_eq!((kv, rv), (v(2), v(1)));
}

#[tokio::test]
async fn items_wait_while_the_team_is_due_a_rotation() {
    let world = shared_world().await;
    world.server.set_rotation_due(world.team, true);
    let before = world.row(QUERY, &id(FIRST));

    let published = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    assert_eq!(published.unsent, 1);
    assert_eq!(published.problem.as_deref(), Some("sync.team_library.rotation_due"));
    assert_eq!(world.row(QUERY, &id(FIRST)), before);

    world.server.set_rotation_due(world.team, false);
    world.editor.pass().await;
    world.owner.pass().await;
    let (kv, _, body) = world.open(FIRST).await;
    assert!(kv > v(1), "a holder's device rotated on its own");
    assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == "select 2"));
    assert_eq!(problem(&world.editor, world.team).await, None);
}

#[tokio::test]
async fn a_lost_answer_settles_from_the_copy_the_server_took() {
    let world = shared_world().await;

    world.editor.wire.lose_next_answer();
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    let taken = world.row(QUERY, &id(FIRST));
    world.editor.pass().await;

    assert_eq!(world.row(QUERY, &id(FIRST)), taken);
    assert_eq!(unsent(&world.editor).await, 0);
    let floor = floor(&world.editor, query_key(world.team, FIRST)).await.unwrap();
    assert_eq!((floor.rv, floor.wrote), (v(2), true));
}

#[tokio::test]
async fn edits_of_two_fields_both_land_and_edits_of_one_field_ask_the_person() {
    let world = shared_world().await;
    world.owner.wire.cut_next_push();
    publish(&world.owner, world.team, vec![query(FIRST, "People", "select 1")]).await;
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    world.owner.pass().await;
    world.editor.pass().await;
    for device in [&world.owner, &world.editor] {
        let fields = fields(device, world.team, FIRST).unwrap();
        assert_eq!(
            (&fields["name"], &fields["query"]),
            (&json!("People"), &json!("select 2"))
        );
    }

    world.owner.wire.cut_next_push();
    publish(&world.owner, world.team, vec![query(FIRST, "People", "select 3")]).await;
    publish(&world.editor, world.team, vec![query(FIRST, "People", "select 4")]).await;
    world.owner.pass().await;
    let conflict = world.owner.sync.conflicts().await.unwrap().remove(0);
    assert_eq!(conflict.fields, vec!["query".to_owned()]);
    world
        .owner
        .sync
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
        .await
        .unwrap();
    world.owner.pass().await;
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 3"));
    world.assert_sealed();
}

#[tokio::test]
async fn an_edit_against_a_sealed_deletion_asks_and_keep_mine_writes_the_live_item_after_it() {
    let world = shared_world().await;
    world.editor.wire.cut_next_push();
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    publish(&world.owner, world.team, Vec::new()).await;
    assert_eq!(world.open(FIRST).await.2, RecordBody::Deleted);

    world.editor.pass().await;
    let conflict = world.editor.sync.conflicts().await.unwrap().remove(0);
    assert_eq!(conflict.theirs, None);
    world
        .editor
        .sync
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
        .await
        .unwrap();
    world.editor.pass().await;
    world.owner.pass().await;

    assert_eq!(world.open(FIRST).await.1, v(3));
    assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 2"));
}

// Only a restore or a dishonest server makes two copies of one revision.
#[tokio::test]
async fn two_copies_at_one_revision_ask_the_device_that_wrote_one_and_any_other_takes_the_served() {
    let world = shared_world().await;
    let sibling = world.sealed_query(&world.editor, FIRST, 1, 1, "select 9").await;

    world.plant(FIRST, sibling);
    world.owner.pass().await;
    world.viewer.pass().await;

    let conflict = world.owner.sync.conflicts().await.unwrap().remove(0);
    assert!(conflict.fields.contains(&"query".to_owned()), "{:?}", conflict.fields);
    assert!(!conflict.fields.contains(&"name".to_owned()), "{:?}", conflict.fields);
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 9"));
}

#[tokio::test]
async fn members_this_build_does_not_know_survive_an_edit() {
    let world = shared_world().await;
    let fields = json!({"name": "Users", "query": "select 1", "from_a_newer_build": {"deep": [1, 2]}});
    let body = world
        .seal(
            &world.owner,
            Kind::LibraryQuery,
            &id(FIRST),
            1,
            2,
            RecordBody::Fields(fields),
        )
        .await;
    world.plant(FIRST, body);
    world.editor.pass().await;

    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    let RecordBody::Fields(fields) = world.open(FIRST).await.2 else {
        panic!("live");
    };
    assert_eq!(fields["query"], "select 2");
    assert_eq!(fields["from_a_newer_build"], json!({"deep": [1, 2]}));
}

#[tokio::test]
async fn a_server_tombstone_deletes_only_an_item_with_no_floor() {
    let world = unsealed_world().await;
    publish(
        &world.owner,
        world.team,
        vec![query(FIRST, "Users", "select 1"), query(SECOND, "Old", "select 7")],
    )
    .await;
    world.viewer.pass().await;
    world.start().await;
    world.editor.pass().await;
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.viewer.pass().await;

    world.server.delete_as_user(world.scope(), QUERY, &id(FIRST));
    world.server.delete_as_user(world.scope(), QUERY, &id(SECOND));
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(sql(&world.viewer, world.team, SECOND), None);

    world.editor.pass().await;
    assert_eq!(
        world.open(FIRST).await.1,
        v(2),
        "the device that wrote it sends it back"
    );
}

#[tokio::test]
async fn a_snapshot_that_leaves_items_out_deletes_none_and_only_a_vouched_copy_goes_back() {
    let world = unsealed_world().await;
    publish(
        &world.owner,
        world.team,
        vec![query(FIRST, "Users", "select 1"), query(SECOND, "Old", "select 7")],
    )
    .await;
    world.editor.pass().await;
    world.start().await;
    publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    world.server.lose(world.scope(), QUERY, &id(FIRST));
    world.server.lose(world.scope(), QUERY, &id(SECOND));
    world.server.expire_cursors();
    world.editor.pass().await;
    world.editor.pass().await;

    assert_eq!(world.open(FIRST).await.1, v(2));
    assert!(
        world.server.stored(world.scope(), QUERY, &id(SECOND)).is_none(),
        "an item taken before sealing proves nothing, so no device seals it unasked"
    );
    assert_eq!(sql(&world.editor, world.team, SECOND).as_deref(), Some("select 7"));
    assert_eq!(unsent(&world.editor).await, 0);
}

#[tokio::test]
async fn a_restore_serves_an_older_copy_and_the_device_that_took_the_newer_one_puts_it_back() {
    let world = shared_world().await;
    let backup = world.server.backup();
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.editor.pass().await;

    world.server.restore(&backup);
    world.editor.pass().await;
    world.viewer.pass().await;

    let (_, rv, body) = world.open(FIRST).await;
    assert_eq!(rv, v(3));
    assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == "select 2"));
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
}

#[tokio::test]
async fn a_current_app_never_starts_a_library_unencrypted_and_leaves_an_old_one_as_it_is() {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);

    let error = world
        .owner
        .sync
        .publish_team_saved_queries(world.team, Vec::new(), vec![query(FIRST, "Users", "select 1")])
        .await
        .unwrap_err();
    assert_eq!(error.code(), "sync.team_library.encryption_off");
    assert!(world.server.stored(world.scope(), QUERY, &id(FIRST)).is_none());

    world.plant(FIRST, json!({"name": "Users", "query": "select 1"}));
    world.owner.pass().await;
    let published = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    assert_eq!((published.unsent, published.problem), (0, None));
    assert_eq!(world.body(FIRST)["query"], "select 2");
    assert!(floor(&world.owner, query_key(world.team, FIRST)).await.is_none());
}

#[tokio::test]
async fn only_the_owner_s_first_publish_makes_the_keys_of_a_team_created_encrypted() {
    let server = FakeServer::new();
    server.set_sealed_library(true);
    let (owner_id, editor_id) = (new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(owner_id, Role::Owner), (editor_id, Role::Editor)]);
    server.set_library(team, Some(LibraryState::Sealed));
    let dir = tempfile::tempdir().unwrap();
    let owner = joined(&server, owner_id, "dev_owner", dir.path()).await;
    let editor = joined(&server, editor_id, "dev_editor", dir.path()).await;

    let early = publish(&editor, team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!(early.unsent, 1);
    assert_eq!(early.problem.as_deref(), Some("sync.team_library.no_team_key"));

    let first = publish(&owner, team, vec![query(SECOND, "Orders", "select 2")]).await;
    assert_eq!((first.unsent, first.problem), (0, None));
    editor.pass().await;
    assert_eq!(
        problem(&editor, team).await.as_deref(),
        Some("sync.team_library.not_confirmed")
    );
    assert_eq!(sql(&editor, team, SECOND), None);

    owner.pass().await;
    owner.keys.confirm_member(team, editor_id).await.unwrap();
    editor.pass().await;
    editor.pass().await;
    owner.pass().await;
    assert_eq!(sql(&editor, team, SECOND).as_deref(), Some("select 2"));
    assert_eq!(sql(&owner, team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(problem(&editor, team).await, None);
}

#[tokio::test]
async fn a_device_that_writes_and_finds_no_marker_sends_it_once() {
    let world = sealed_world().await;

    world.viewer.pass().await;
    assert!(world.marker().is_none(), "a viewer writes nothing");
    world.editor.pass().await;
    let marker = world.marker().unwrap();
    world.owner.pass().await;
    world.editor.pass().await;

    assert_eq!(world.marker().unwrap(), marker);
    assert!(floor(&world.owner, marker_key(world.team)).await.is_some());
}

// The server takes a second marker only from the owner, and one that lost the race is no refusal of the person's edit.
#[tokio::test]
async fn two_devices_that_publish_first_at_once_leave_one_marker_and_both_items() {
    let world = sealed_world().await;
    let (reached, release) = world.editor.wire.hold_next_push();

    let edit = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 1")]);
    let (published, ()) = tokio::join!(edit, async {
        reached.notified().await;
        publish(&world.owner, world.team, vec![query(SECOND, "Orders", "select 2")]).await;
        release.notify_one();
    });
    let marker = world.marker().unwrap();
    let after = world.editor.pass().await;
    world.viewer.pass().await;

    assert_eq!((published.unsent, published.problem), (0, None));
    assert!(after.refused.is_empty(), "{:?}", after.refused);
    assert_eq!(world.marker().unwrap(), marker);
    assert!(refusals(&world.editor, world.team).await.is_empty());
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(sql(&world.viewer, world.team, SECOND).as_deref(), Some("select 2"));
}

#[tokio::test]
async fn an_app_with_no_team_library_keeps_the_pin_and_no_item() {
    let world = shared_world().await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let phone = Device::new(&world.server, account, "dev_phone").await;
    phone.genesis().await;
    phone.pass().await;
    world.owner.pass().await;
    world.owner.keys.confirm_member(world.team, account).await.unwrap();
    let before = world.row(QUERY, &id(FIRST));

    phone.pass().await;
    world.server.expire_cursors();
    phone.pass().await;

    assert!(floor(&phone, marker_key(world.team)).await.is_some());
    assert!(floor(&phone, query_key(world.team, FIRST)).await.is_none());
    assert!(held(&phone, world.team).await.is_empty());
    assert_eq!(world.row(QUERY, &id(FIRST)), before);
}

const CONNECTION: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00C1;

fn connection(name: &str, port: u16, secrets: TeamSecrets) -> TeamConnection {
    TeamConnection {
        id: Uuid::from_u128(CONNECTION),
        settings: json!({"name": name, "type": "PostgreSQL", "host": "db.internal", "port": port,
            "database": "shop", "username": "app"}),
        secrets,
    }
}

async fn publish_connection(device: &Device, team: TeamId, connection: TeamConnection) -> TeamPublish {
    device
        .sync
        .publish_team_connections(team, vec![connection])
        .await
        .unwrap()
}

async fn approve_all(device: &Device) {
    for approval in device.sync.approvals().await.unwrap() {
        device
            .sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
}

fn password() -> TeamSecrets {
    TeamSecrets::Set(vec![TeamSecret {
        kind: SecretKind::Password,
        value: SecretString::from("s3cret".to_owned()),
    }])
}

#[tokio::test]
async fn a_connection_s_password_follows_it_sealed_and_goes_with_its_sealed_deletion() {
    let world = sealed_world().await;
    let envelope = format!("library_connection/{}/password", id(CONNECTION));
    let connection = connection("Shop", 5432, password());
    let published = publish_connection(&world.owner, world.team, connection).await;
    assert_eq!((published.unsent, published.problem), (0, None));
    assert_eq!(published.secrets_left_out, None);
    assert!(world.row("secret_envelope", &envelope).deleted.is_none());
    world.viewer.pass().await;
    approve_all(&world.viewer).await;
    let read = world
        .viewer
        .sync
        .team_connection_secrets(world.team, id(CONNECTION))
        .await
        .unwrap();
    assert_eq!(read.len(), 1);

    let item = TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    };
    let removed = world
        .owner
        .sync
        .remove_team_items(world.team, vec![item])
        .await
        .unwrap();

    assert_eq!((removed.unsent, removed.problem), (0, None));
    assert!(world.row("secret_envelope", &envelope).deleted.is_some());
    let row = world.row("library_connection", &id(CONNECTION));
    assert!(row.deleted.is_none());
    assert!(is_sealed(&row.fields.unwrap()));
}

// The store still holds the old port, which is not the person's to send back.
#[tokio::test]
async fn an_edit_beside_a_change_that_waits_for_approval_seals_the_team_s_value_of_it() {
    let world = sealed_world().await;
    publish_connection(&world.owner, world.team, connection("Shop", 5432, TeamSecrets::Keep)).await;
    world.editor.pass().await;
    approve_all(&world.editor).await;
    publish_connection(&world.owner, world.team, connection("Shop", 6432, TeamSecrets::Keep)).await;
    world.editor.pass().await;
    assert!(!world.editor.sync.approvals().await.unwrap().is_empty());

    publish_connection(&world.editor, world.team, connection("Shop 2", 5432, TeamSecrets::Keep)).await;

    let opened = world
        .owner
        .keys
        .open_team_records(
            world.team,
            vec![RecordToOpen {
                kind: tablepro_sync::api::ids::KindName::of(Kind::LibraryConnection),
                wire_id: id(CONNECTION),
                fields: world.row("library_connection", &id(CONNECTION)).fields.unwrap(),
            }],
        )
        .await
        .unwrap()
        .records
        .remove(0)
        .unwrap();
    let RecordBody::Fields(fields) = opened.body else {
        panic!("live");
    };
    assert_eq!((&fields["name"], &fields["port"]), (&json!("Shop 2"), &json!(6432)));
}

#[tokio::test]
async fn a_team_that_is_off_keeps_syncing_plaintext_with_a_proof_on_each_push() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.server.set_sealed_library(true);
    world.editor.pass().await;

    let published = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;
    world.viewer.pass().await;

    assert_eq!((published.unsent, published.problem), (0, None));
    assert_eq!(world.body(FIRST)["query"], "select 2");
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 2"));
    assert!(world.marker().is_none());
}
