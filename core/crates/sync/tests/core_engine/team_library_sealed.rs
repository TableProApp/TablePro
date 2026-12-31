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
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{RecordBody, RecordToOpen, RecordToSeal, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{
    FloorCopy, HeldReason, HeldRow, KeyVersionState, Row, RowKey, RowRange, StoppedCause, Table,
};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, TeamConnection, TeamEdit, TeamFolder,
    TeamItemRef, TeamLibraryControl, TeamPublish, TeamQuery, TeamSecret, TeamSecrets,
};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{ScopeOwner, StoredRecord};
use uuid::Uuid;

use super::device::{Call, Device, PersonalLibrary};
use super::harness::new_account;
use super::stores::MemoryAdapter;
use super::team_encryption::key_is;

pub(super) const FIRST: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00A1;
pub(super) const SECOND: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00A2;
pub(super) const QUERY: &str = "library_query";

pub(super) fn id(query: u128) -> String {
    Uuid::from_u128(query).hyphenated().to_string()
}

pub(super) fn query(query: u128, name: &str, sql: &str) -> TeamQuery {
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
pub(super) fn is_sealed(fields: &Value) -> bool {
    tablepro_keys::body::parse_sealed(fields.to_string().as_bytes()).is_ok()
}

pub(super) fn v(version: u32) -> Version {
    Version::new(version).unwrap()
}

pub(super) struct World {
    pub(super) server: Arc<FakeServer>,
    pub(super) team: TeamId,
    pub(super) owner: Device,
    pub(super) editor: Device,
    pub(super) viewer: Device,
    pub(super) dir: tempfile::TempDir,
}

pub(super) async fn joined(server: &Arc<FakeServer>, account: AccountId, row: &str, dir: &std::path::Path) -> Device {
    let device = Device::with_team_library(server, account, row, dir).await;
    device.genesis().await;
    device.pass().await;
    device
}

pub(super) async fn publish(device: &Device, team: TeamId, queries: Vec<TeamQuery>) -> TeamPublish {
    device
        .sync
        .publish_team_saved_queries(team, Vec::new(), queries)
        .await
        .unwrap()
}

// An owner with the team's key, and an editor and a viewer it confirmed, on a server that lists no `sealed_library` yet.
pub(super) async fn unsealed_world() -> World {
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
    owner
        .keys
        .confirm_member(team, editor_id, ShownAs::default())
        .await
        .unwrap();
    owner
        .keys
        .confirm_member(team, viewer_id, ShownAs::default())
        .await
        .unwrap();
    editor.pass().await;
    viewer.pass().await;
    World {
        server,
        team,
        owner,
        editor,
        viewer,
        dir,
    }
}

// The same team created encrypted, with nothing in it.
pub(super) async fn sealed_world() -> World {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);
    world.server.set_library(world.team, Some(LibraryState::Sealed));
    world
}

// An encrypted team whose first query every device holds.
pub(super) async fn shared_world() -> World {
    let world = sealed_world().await;
    let published = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!((published.edits, published.unsent, published.problem), (1, 0, None));
    world.editor.pass().await;
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    world
}

impl World {
    pub(super) fn scope(&self) -> ScopeOwner {
        ScopeOwner::Team(self.team)
    }

    pub(super) fn row(&self, kind: &str, record: &str) -> StoredRecord {
        self.server.stored(self.scope(), kind, record).unwrap()
    }

    pub(super) fn body(&self, record: u128) -> Value {
        self.row(QUERY, &id(record)).fields.unwrap()
    }

    pub(super) fn marker(&self) -> Option<StoredRecord> {
        self.server.stored(self.scope(), "library_state", "state")
    }

    pub(super) async fn seal(
        &self,
        by: &Device,
        kind: Kind,
        record: &str,
        kv: u32,
        rv: u32,
        body: RecordBody,
    ) -> Value {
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

    pub(super) async fn sealed_query(&self, by: &Device, record: u128, kv: u32, rv: u32, sql: &str) -> Value {
        let fields = json!({"name": "Users", "query": sql});
        self.seal(by, Kind::LibraryQuery, &id(record), kv, rv, RecordBody::Fields(fields))
            .await
    }

    pub(super) async fn open(&self, record: u128) -> (Version, Version, RecordBody) {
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

    pub(super) fn plant(&self, record: u128, body: Value) {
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
    pub(super) fn assert_sealed(&self) {
        for record in self.server.records(self.scope()) {
            if record.kind.as_str().starts_with("library_") {
                assert!(is_sealed(&record.fields.unwrap()), "{}", record.kind.as_str());
            }
        }
    }
}

pub(super) fn fields(device: &Device, team: TeamId, query: u128) -> Option<Value> {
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

pub(super) fn sql(device: &Device, team: TeamId, query: u128) -> Option<String> {
    fields(device, team, query).map(|fields| fields["query"].as_str().unwrap().to_owned())
}

pub(super) async fn held(device: &Device, team: TeamId) -> Vec<HeldRow> {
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

pub(super) async fn holds(device: &Device, team: TeamId, query: u128) -> Option<HeldReason> {
    held(device, team)
        .await
        .into_iter()
        .find(|row| row.key.record_id == id(query))
        .map(|row| row.reason)
}

pub(super) async fn floor(device: &Device, key: RecordKey) -> Option<FloorCopy> {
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

pub(super) fn query_key(team: TeamId, query: u128) -> RecordKey {
    RecordKey::new(ScopeName::Team(team), Kind::LibraryQuery, id(query))
}

pub(super) fn marker_key(team: TeamId) -> RecordKey {
    RecordKey::new(ScopeName::Team(team), Kind::LibraryState, "state")
}

pub(super) async fn problem(device: &Device, team: TeamId) -> Option<String> {
    device
        .sync
        .team_scope_status()
        .await
        .unwrap()
        .into_iter()
        .find(|status| status.team == team)
        .and_then(|status| status.problem)
}

pub(super) async fn unsent(device: &Device) -> usize {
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

// A device that lags at the start waits for the owner to seal what it missed, in a delta as in a snapshot.
#[tokio::test]
async fn once_the_team_is_being_encrypted_an_unsealed_item_is_one_the_device_had_or_none() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.editor.pass().await;

    world.start().await;
    world.plant(SECOND, json!({"name": "Late", "query": "drop table users"}));
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(sql(&world.editor, world.team, SECOND), None);
    assert_eq!(
        holds(&world.editor, world.team, SECOND).await,
        Some(HeldReason::Unreadable)
    );

    for _ in 0..2 {
        world.viewer.pass().await;
        assert_eq!(sql(&world.viewer, world.team, FIRST), None);
        assert_eq!(sql(&world.viewer, world.team, SECOND), None);
        assert_eq!(held(&world.viewer, world.team).await.len(), 2);
        world.server.expire_cursors();
    }
    assert_eq!(world.server.library(world.team), Some(LibraryState::Sealing));

    world.owner.pass().await;
    world.owner.sync.resume_team_conversion(world.team).await.unwrap();
    world.owner.pass().await;
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
    assert_eq!(sql(&world.viewer, world.team, SECOND), None);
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
    world.server.keep_rotation_due(world.team);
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

// The refusal is of the team's state and not of the edit, so it never stands once a holder rotated.
#[tokio::test]
async fn an_edit_a_rotation_falls_due_under_waits_and_goes_up_after_it() {
    let world = shared_world().await;
    let (reached, release) = world.editor.wire.hold_next_push();

    let edit = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]);
    let (published, ()) = tokio::join!(edit, async {
        reached.notified().await;
        world.server.keep_rotation_due(world.team);
        release.notify_one();
    });
    assert_eq!(published.unsent, 1);
    assert_eq!(published.problem.as_deref(), Some("sync.team_library.rotation_due"));
    assert!(refusals(&world.editor, world.team).await.is_empty());

    world.server.set_rotation_due(world.team, false);
    world.editor.pass().await;
    world.owner.pass().await;
    assert!(matches!(world.open(FIRST).await.2, RecordBody::Fields(fields) if fields["query"] == "select 2"));
}

// The server cannot see that a sealed write is a deletion, so only the order keeps a query out of a folder that goes.
#[tokio::test]
async fn sealed_deletions_go_up_after_the_writes_and_a_folder_after_its_queries() {
    const FOLDER: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00F1;
    let world = sealed_world().await;
    let inside = |record, name| TeamQuery {
        folder: Some(Uuid::from_u128(FOLDER)),
        ..query(record, name, "select 1")
    };
    let folder = TeamFolder {
        id: Uuid::from_u128(FOLDER),
        name: "Reports".to_owned(),
        parent: None,
        sort_order: 0,
    };
    let queries = vec![inside(FIRST, "Users"), inside(SECOND, "People")];
    let published = world
        .owner
        .sync
        .publish_team_saved_queries(world.team, vec![folder], queries)
        .await
        .unwrap();
    assert_eq!((published.edits, published.unsent), (3, 0));

    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;

    let moved = world.row(QUERY, &id(FIRST)).revision;
    let deleted = world.row(QUERY, &id(SECOND)).revision;
    let folder = world.row("library_folder", &id(FOLDER)).revision;
    assert!(moved < deleted && deleted < folder, "{moved} {deleted} {folder}");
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
    world.editor.pass().await;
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
async fn the_first_edits_of_a_team_created_encrypted_wait_for_the_owner_to_make_its_keys() {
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
    assert_eq!(first.unsent, 1);
    assert_eq!(first.problem.as_deref(), Some("sync.team_library.no_team_key"));
    assert!(server.stored(ScopeOwner::Team(team), QUERY, &id(SECOND)).is_none());

    owner.keys.create_team_keys(team).await.unwrap();
    owner.pass().await;
    assert_eq!(unsent(&owner).await, 0);
    editor.pass().await;
    assert_eq!(
        problem(&editor, team).await.as_deref(),
        Some("sync.team_library.not_confirmed")
    );
    assert_eq!(sql(&editor, team, SECOND), None);

    owner.pass().await;
    owner
        .keys
        .confirm_member(team, editor_id, ShownAs::default())
        .await
        .unwrap();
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
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    let before = world.row(QUERY, &id(FIRST));

    phone.pass().await;
    world.server.expire_cursors();
    phone.pass().await;

    assert!(floor(&phone, marker_key(world.team)).await.is_some());
    assert!(floor(&phone, query_key(world.team, FIRST)).await.is_none());
    assert!(held(&phone, world.team).await.is_empty());
    assert_eq!(world.row(QUERY, &id(FIRST)), before);
}

pub(super) const CONNECTION: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00C1;

pub(super) fn connection(name: &str, port: u16, secrets: TeamSecrets) -> TeamConnection {
    TeamConnection {
        id: Uuid::from_u128(CONNECTION),
        settings: json!({"name": name, "type": "PostgreSQL", "host": "db.internal", "port": port,
            "database": "shop", "username": "app"}),
        secrets,
    }
}

pub(super) async fn publish_connection(device: &Device, team: TeamId, connection: TeamConnection) -> TeamPublish {
    device
        .sync
        .publish_team_connections(team, vec![connection])
        .await
        .unwrap()
}

pub(super) async fn approve_all(device: &Device) {
    for approval in device.sync.approvals().await.unwrap() {
        device
            .sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
}

pub(super) fn password() -> TeamSecrets {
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

// Nothing of the team's library on the server is readable there.
fn assert_nothing_in_the_clear(world: &World, kind: &str, record: u128) {
    let stored = world.server.stored(world.scope(), kind, &id(record));
    let fields = stored.and_then(|row| row.fields);
    assert!(fields.as_ref().is_none_or(is_sealed), "{fields:?}");
}

// The server as it would be before encryption, with what it held of the library gone.
fn forget_sealing(world: &World) {
    world.server.lose(world.scope(), "library_state", "state");
    world.server.lose(world.scope(), QUERY, &id(FIRST));
    world.server.set_sealed_library(false);
    world.server.set_library(world.team, None);
}

// Runs a pass until the store has taken the query as `want`, and drops it there, as a crash after that write would.
async fn cut_once_stored(device: &Device, team: TeamId, want: &str) {
    let written = device.cut.after_write_of(id(FIRST));
    tokio::select! {
        ended = device.try_pass() => panic!("the pass ended before the store took the item: {ended:?}"),
        () = written.notified() => {}
    }
    assert_eq!(sql(device, team, FIRST).as_deref(), Some(want));
}

#[tokio::test]
async fn a_crash_after_the_store_took_opened_items_leaves_the_device_pinned() {
    let joins = shared_world().await;
    joins.editor.sync.delete_team_library_data().await.unwrap();
    // As a device new to the team, whose state file holds nothing of it.
    let scope = ScopeName::Team(joins.team);
    let mut txn = joins.editor.state.begin().await.unwrap();
    for row in txn.scan(&RowRange::Scope(Table::SealedFloors, scope)).await.unwrap() {
        txn.delete(&row.key()).await.unwrap();
    }
    txn.delete(&RowKey::Scope(scope)).await.unwrap();
    txn.commit().await.unwrap();

    let follows = unsealed_world().await;
    publish(&follows.owner, follows.team, vec![query(FIRST, "Users", "select 0")]).await;
    follows.editor.pass().await;
    follows.start().await;
    publish(&follows.owner, follows.team, vec![query(FIRST, "Users", "select 1")]).await;

    for world in [joins, follows] {
        cut_once_stored(&world.editor, world.team, "select 1").await;
        assert!(floor(&world.editor, marker_key(world.team)).await.is_some());

        forget_sealing(&world);
        world.editor.pass().await;
        world.editor.pass().await;

        assert_nothing_in_the_clear(&world, QUERY, FIRST);
    }
}

// The pin is there before the store has the item, whoever kept the marker back.
#[tokio::test]
async fn a_crash_after_the_store_took_a_sealed_item_with_no_marker_leaves_the_device_pinned() {
    let world = unsealed_world().await;
    world.server.set_sealed_library(true);
    world.server.set_library(world.team, Some(LibraryState::Sealing));
    let body = world.sealed_query(&world.owner, FIRST, 1, 1, "select 1").await;
    world.plant(FIRST, body);

    cut_once_stored(&world.editor, world.team, "select 1").await;
    let range = RowRange::Scope(Table::SealedFloors, ScopeName::Team(world.team));
    let pins = world.editor.state.begin().await.unwrap().scan(&range).await.unwrap();
    assert!(!pins.is_empty());

    forget_sealing(&world);
    world.editor.pass().await;
    world.editor.pass().await;
    assert_nothing_in_the_clear(&world, QUERY, FIRST);
}

// A deletion of theirs met by a teammate's edit, and the team is encrypted before anyone confirms them.
#[tokio::test]
async fn the_unsent_list_names_no_teammate_s_item_to_a_member_not_confirmed() {
    let world = unsealed_world().await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let late = joined(&world.server, account, "dev_late", world.dir.path()).await;
    publish(&late, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    late.wire.cut_next_push();
    publish(&late, world.team, Vec::new()).await;
    world.plant(FIRST, json!({"name": "Teammate name", "query": "select 'theirs'"}));
    late.pass().await;
    let shown = late.sync.unsent_team_edits().await.unwrap();
    assert_eq!(shown[0].name.as_deref(), Some("Teammate name"));

    world.start().await;
    late.pass().await;

    let edits = late.sync.unsent_team_edits().await.unwrap();
    assert_eq!(edits.len(), 1, "the person still learns that an edit waits");
    assert_eq!(edits[0].name, None);
}

#[tokio::test]
async fn a_marker_whose_answer_never_came_pins_the_device_that_wrote_it() {
    for leaves in [false, true] {
        let world = sealed_world().await;
        // The publish's first pass sends the marker alone, so the lost answer is the one to both.
        world.owner.wire.cut_next_push();
        world.owner.wire.lose_next_answer();
        publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
        assert!(world.marker().is_some());
        assert!(floor(&world.owner, marker_key(world.team)).await.is_none());
        if leaves {
            world.server.set_listed(world.team, false);
            world.owner.pass().await;
            world.server.set_listed(world.team, true);
        }

        forget_sealing(&world);
        let published = publish(&world.owner, world.team, vec![query(SECOND, "New", "select 2")]).await;

        assert_eq!(published.problem.as_deref(), Some("sync.server_too_old"));
        assert_nothing_in_the_clear(&world, QUERY, FIRST);
        assert_nothing_in_the_clear(&world, QUERY, SECOND);
    }
}

#[tokio::test]
async fn a_marker_the_server_refused_pins_the_device_that_wrote_it() {
    let world = sealed_world().await;
    world.owner.wire.refuse_markers();
    world.owner.pass().await;
    assert!(world.marker().is_none());

    world.server.set_sealed_library(false);
    world.server.set_library(world.team, None);
    let published = publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;

    assert_eq!(published.problem.as_deref(), Some("sync.server_too_old"));
    assert_nothing_in_the_clear(&world, QUERY, FIRST);
}

#[tokio::test]
async fn a_sealed_item_pins_a_device_that_was_never_served_the_marker() {
    for writes in [false, true] {
        let world = unsealed_world().await;
        publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 0")]).await;
        world.editor.pass().await;
        world.server.set_sealed_library(true);
        world.server.set_library(world.team, Some(LibraryState::Sealing));
        if writes {
            publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 1")]).await;
        } else {
            let body = world.sealed_query(&world.owner, FIRST, 1, 1, "select 1").await;
            world.plant(FIRST, body);
            world.editor.pass().await;
        }
        assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));

        world.server.set_library(world.team, Some(LibraryState::Off));
        let edited = publish(&world.editor, world.team, vec![query(FIRST, "Users", "select 2")]).await;

        assert_eq!(edited.problem.as_deref(), Some("sync.team_library.sealing_undone"));
        assert_nothing_in_the_clear(&world, QUERY, FIRST);
    }
}

#[tokio::test]
async fn a_snapshot_from_a_server_without_encryption_changes_nothing_a_pinned_device_holds() {
    let world = shared_world().await;
    world.server.set_sealed_library(false);
    world.server.set_library(world.team, None);

    world.server.delete_as_user(world.scope(), QUERY, &id(FIRST));
    world.server.expire_cursors();
    for device in [&world.viewer, &world.owner] {
        device.pass().await;
        assert_eq!(sql(device, world.team, FIRST).as_deref(), Some("select 1"));
        assert!(held(device, world.team).await.is_empty());
    }

    world.plant(FIRST, json!({"name": "Users", "query": "drop table users"}));
    world.server.expire_cursors();
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn an_edit_for_an_empty_team_that_is_not_encrypted_waits_for_encryption() {
    let server = FakeServer::new();
    server.set_sealed_library(true);
    let (owner, editor) = (new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(team, &[(owner, Role::Owner), (editor, Role::Editor)]);
    server.set_library(team, Some(LibraryState::Sealed));
    let dir = tempfile::tempdir().unwrap();
    let editor = joined(&server, editor, "dev_editor", dir.path()).await;
    publish(&editor, team, vec![query(FIRST, "Users", "select 1")]).await;

    server.set_library(team, Some(LibraryState::Off));
    editor.pass().await;

    assert_eq!(
        problem(&editor, team).await.as_deref(),
        Some("sync.team_library.encryption_off")
    );
    assert!(server.stored(ScopeOwner::Team(team), QUERY, &id(FIRST)).is_none());
    assert_eq!(unsent(&editor).await, 1);
}

pub(super) const LIBRARY_CONNECTION: &str = "library_connection";

pub(super) fn port(device: &Device, team: TeamId) -> Option<Value> {
    let held = device.store.as_ref().unwrap();
    let team = held.team_blocking(&ScopeName::Team(team).wire()).unwrap()?;
    let item = team.items.into_iter().find(|item| item.id == id(CONNECTION))?;
    Some(item.fields["port"].clone())
}

impl World {
    fn plant_connection(&self, body: Value) {
        self.server
            .plant(self.scope(), Kind::LibraryConnection, &id(CONNECTION), body);
    }

    // The viewer approved port 5432 and has 6432 waiting. The body is the approved copy as the server first stored it.
    async fn port_waiting(&self) -> Value {
        publish_connection(&self.owner, self.team, connection("Shop", 5432, TeamSecrets::Keep)).await;
        let first = self.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();
        self.viewer.pass().await;
        approve_all(&self.viewer).await;
        self.viewer.pass().await;
        first
    }

    async fn change_port(&self) {
        publish_connection(&self.owner, self.team, connection("Shop", 6432, TeamSecrets::Keep)).await;
        self.viewer.pass().await;
        assert_eq!(port(&self.viewer, self.team), Some(json!(5432)));
        assert_eq!(self.viewer.sync.approvals().await.unwrap().len(), 1);
    }
}

// The store never got the connection, so nothing served over it may turn its absence into a deletion for the team.
#[tokio::test]
async fn a_connection_that_waits_for_approval_is_never_deleted_for_the_team() {
    for served in ["older", "unreadable", "a key not here", "unsealed"] {
        let world = sealed_world().await;
        publish_connection(&world.owner, world.team, connection("Shop", 5432, TeamSecrets::Keep)).await;
        let first = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();
        publish_connection(&world.owner, world.team, connection("Shop 2", 5432, TeamSecrets::Keep)).await;
        let current = world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap();
        world.editor.pass().await;
        assert_eq!(world.editor.sync.approvals().await.unwrap().len(), 1);

        let mut later_key = current.clone();
        later_key["kv"] = json!(9);
        let body = match served {
            "older" => first,
            "unreadable" => world.sealed_query(&world.owner, SECOND, 1, 9, "select 2").await,
            "a key not here" => later_key,
            _ => json!({"name": "Shop", "type": "PostgreSQL", "host": "elsewhere", "port": 1}),
        };
        world.plant_connection(body);
        world.editor.pass().await;
        world.editor.pass().await;
        world.plant_connection(current.clone());
        world.editor.pass().await;
        world.editor.pass().await;

        assert_eq!(
            world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap(),
            current,
            "{served}"
        );
        assert_eq!(world.editor.sync.approvals().await.unwrap().len(), 1, "{served}");
        approve_all(&world.editor).await;
        world.editor.pass().await;
        assert_eq!(port(&world.editor, world.team), Some(json!(5432)), "{served}");
        assert_eq!(
            world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap(),
            current,
            "{served}"
        );
    }
}

#[tokio::test]
async fn a_store_that_refills_takes_no_destination_that_waits_for_approval() {
    for served in ["current", "older", "unreadable", "lost", "deleted"] {
        let world = sealed_world().await;
        let first = world.port_waiting().await;
        world.change_port().await;

        // The state file no longer vouches for the store.
        let mut txn = world.viewer.state.begin().await.unwrap();
        for row in txn.scan(&RowRange::Table(Table::Stores)).await.unwrap() {
            txn.delete(&row.key()).await.unwrap();
        }
        txn.commit().await.unwrap();
        match served {
            "older" => world.plant_connection(first),
            "unreadable" => {
                world.plant_connection(world.sealed_query(&world.owner, SECOND, 1, 9, "select 2").await);
            }
            "lost" => world.server.lose(world.scope(), LIBRARY_CONNECTION, &id(CONNECTION)),
            "deleted" => world
                .server
                .delete_as_user(world.scope(), LIBRARY_CONNECTION, &id(CONNECTION)),
            _ => {}
        }
        world.viewer.pass().await;

        assert_eq!(port(&world.viewer, world.team), Some(json!(5432)), "{served}");
        assert_eq!(world.viewer.sync.approvals().await.unwrap().len(), 1, "{served}");
        approve_all(&world.viewer).await;
        assert_eq!(port(&world.viewer, world.team), Some(json!(6432)), "{served}");
    }
}

#[tokio::test]
async fn a_library_file_put_back_from_a_backup_takes_no_destination_that_waits_for_approval() {
    let world = sealed_world().await;
    let first = world.port_waiting().await;
    let folder = world.dir.path().join("dev_viewer");
    let backup = tempfile::tempdir().unwrap();
    copy_files(&folder, backup.path());
    world.change_port().await;

    copy_files(backup.path(), &folder);
    world.plant_connection(first);
    world.viewer.pass().await;

    assert_eq!(port(&world.viewer, world.team), Some(json!(5432)));
    assert_eq!(world.viewer.sync.approvals().await.unwrap().len(), 1);
}

fn copy_files(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_files(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

async fn shown(device: &Device, team: TeamId) -> usize {
    let teams = device.sync.team_library().await.unwrap();
    teams.iter().find(|held| held.team == team).unwrap().items.len()
}

// What it took before the team was encrypted is kept, with the person's own edit, and shows again once a holder
// confirms the account.
#[tokio::test]
async fn a_member_not_confirmed_is_shown_no_item_until_a_holder_confirms() {
    let world = unsealed_world().await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let dir = tempfile::tempdir().unwrap();
    let late = joined(&world.server, account, "dev_late", dir.path()).await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    publish_connection(&world.owner, world.team, connection("Shop", 5432, TeamSecrets::Keep)).await;
    late.pass().await;
    assert_eq!(shown(&late, world.team).await, 1);
    assert_eq!(late.sync.approvals().await.unwrap().len(), 1);

    world.start().await;
    publish(&late, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    assert_eq!(shown(&late, world.team).await, 0);
    assert!(late.sync.approvals().await.unwrap().is_empty());
    assert_eq!(late.sync.status().waiting_approvals, 0);
    let secrets = late.sync.team_connection_secrets(world.team, id(CONNECTION)).await;
    assert!(secrets.unwrap().is_empty());
    assert_eq!(
        problem(&late, world.team).await.as_deref(),
        Some("sync.team_library.not_confirmed")
    );
    assert_eq!(sql(&late, world.team, FIRST).as_deref(), Some("select 2"));
    assert_eq!(unsent(&late).await, 1);

    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    late.pass().await;
    late.pass().await;
    assert_eq!(shown(&late, world.team).await, 1);
    assert_eq!(late.sync.approvals().await.unwrap().len(), 1);
    assert_eq!(problem(&late, world.team).await, None);
    assert!(is_sealed(&world.body(FIRST)));
}

#[tokio::test]
async fn an_item_the_server_adds_to_an_encrypted_team_is_not_shown_to_a_member_not_confirmed() {
    let world = shared_world().await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Member));
    world.plant(SECOND, json!({"name": "New", "query": "drop table users"}));
    let dir = tempfile::tempdir().unwrap();
    let new = joined(&world.server, account, "dev_new", dir.path()).await;
    new.pass().await;

    assert_eq!(shown(&new, world.team).await, 0);
    assert_eq!(
        problem(&new, world.team).await.as_deref(),
        Some("sync.team_library.not_confirmed")
    );
}

// Two spellings of one id are both kept out of the store, which is no deletion once one of them goes.
#[tokio::test]
async fn an_item_whose_id_collided_is_not_deleted_for_the_team_once_the_other_spelling_goes() {
    let world = unsealed_world().await;
    let other = id(FIRST).to_uppercase();
    world.plant(FIRST, json!({"name": "Users", "query": "select 1"}));
    world.server.plant(
        world.scope(),
        Kind::LibraryQuery,
        &other,
        json!({"name": "Other", "query": "select 2"}),
    );
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, FIRST), None);

    world.server.lose(world.scope(), QUERY, &other);
    world.server.expire_cursors();
    world.editor.pass().await;
    world.server.expire_cursors();
    world.editor.pass().await;

    assert_eq!(world.body(FIRST)["query"], "select 1");
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 1"));
}

// A sealed write replaces the whole record, so what this build does not know has to go back up with it.
#[tokio::test]
async fn members_this_build_does_not_know_come_back_with_a_deleted_item() {
    for edits_first in [true, false] {
        let world = shared_world().await;
        let newer = json!({"name": "Users", "query": "select 1", "from_a_newer_build": {"deep": [1, 2]}});
        let body = RecordBody::Fields(newer);
        let sealed = world
            .seal(&world.owner, Kind::LibraryQuery, &id(FIRST), 1, 2, body)
            .await;
        world.plant(FIRST, sealed);
        world.editor.pass().await;
        world.owner.pass().await;

        let edit = || vec![query(FIRST, "Users", "select 2")];
        if edits_first {
            world.editor.wire.cut_next_push();
            publish(&world.editor, world.team, edit()).await;
        }
        publish(&world.owner, world.team, Vec::new()).await;
        world.editor.pass().await;
        if !edits_first {
            publish(&world.editor, world.team, edit()).await;
        }
        for conflict in world.editor.sync.conflicts().await.unwrap() {
            world
                .editor
                .sync
                .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
                .await
                .unwrap();
        }
        world.editor.pass().await;

        let (_, rv, body) = world.open(FIRST).await;
        let RecordBody::Fields(fields) = body else {
            panic!("live");
        };
        assert_eq!(fields["query"], "select 2");
        assert_eq!(fields["from_a_newer_build"], json!({"deep": [1, 2]}));
        assert_eq!(world.editor.pass().await.pushed, 0);
        assert_eq!(world.open(FIRST).await.1, rv);
    }
}

#[tokio::test]
async fn an_edit_a_team_takes_only_sealed_goes_up_once_a_pass_and_says_why_it_waits() {
    let world = unsealed_world().await;
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 1")]).await;
    world.server.set_sealed_library(true);
    world.server.require_sealed(world.team);
    publish(&world.owner, world.team, vec![query(FIRST, "Users", "select 2")]).await;

    let before = world.owner.wire.calls().len();
    world.owner.pass().await;
    let calls = world.owner.wire.calls().split_off(before);

    let pushes = calls
        .iter()
        .filter(|call| **call == Call::Push(ScopeName::Team(world.team)));
    assert_eq!(pushes.count(), 1);
    assert_eq!(
        problem(&world.owner, world.team).await.as_deref(),
        Some("sync.team_library.encryption_off")
    );
    assert_eq!(unsent(&world.owner).await, 1);
}

#[tokio::test]
async fn an_edit_of_an_editor_made_a_viewer_waits_for_the_role() {
    let world = unsealed_world().await;
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let dir = tempfile::tempdir().unwrap();
    let editor = joined(&world.server, account, "dev_late", dir.path()).await;
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    world.start().await;
    editor.pass().await;
    editor.wire.cut_next_push();
    publish(&editor, world.team, vec![query(FIRST, "Users", "select 1")]).await;

    world.server.set_role(world.team, account, Some(Role::Member));
    editor.pass().await;
    assert_eq!(
        problem(&editor, world.team).await.as_deref(),
        Some("sync.team_library.not_writable")
    );

    world.server.set_role(world.team, account, Some(Role::Editor));
    editor.pass().await;
    assert!(is_sealed(&world.body(FIRST)));
    assert_eq!(problem(&editor, world.team).await, None);
}

// An editor of the team with `SECOND` in its own My Queries.
pub(super) async fn mover(world: &World) -> (Device, Arc<MemoryAdapter>) {
    let account = new_account();
    world.server.set_role(world.team, account, Some(Role::Editor));
    let library = PersonalLibrary::with_saved_queries();
    let queries = Arc::clone(&library.saved_queries[0]);
    let editor =
        Device::with_team_library_over(&world.server, account, "dev_mover", world.dir.path(), Some(library)).await;
    editor.genesis().await;
    editor.pass().await;
    world.owner.pass().await;
    world
        .owner
        .keys
        .confirm_member(world.team, account, ShownAs::default())
        .await
        .unwrap();
    queries.put(
        &id(SECOND).to_uppercase(),
        json!({"name": "Revenue", "query": "select 2", "sort_order": 0}),
    );
    editor.pass().await;
    (editor, queries)
}

pub(super) fn moving(from: LibraryPlace, to: LibraryPlace, query: u128) -> QueryMove {
    QueryMove {
        from,
        to,
        folder: None,
        items: vec![TeamItemRef {
            kind: TeamLibraryKind::Query,
            id: id(query),
        }],
    }
}

// Moved in it is only ciphertext to the server, and moved out the team's copy is a sealed deletion (0157).
#[tokio::test]
async fn a_query_moves_in_and_out_of_an_encrypted_team_sealed() {
    let world = shared_world().await;
    let (editor, queries) = mover(&world).await;
    let mine = id(SECOND).to_uppercase();
    let request = |from, to| moving(from, to, SECOND);
    let (personal, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));

    let into = editor.sync.move_queries(request(personal, team)).await.unwrap();
    let sealed = is_sealed(&world.body(SECOND));
    world.viewer.pass().await;
    let shown = sql(&world.viewer, world.team, SECOND);
    let left = queries.get(&mine);
    let out = editor.sync.move_queries(request(team, personal)).await.unwrap();
    editor.pass().await;
    world.viewer.pass().await;

    assert_eq!((into.moved, into.waiting, into.refused), (1, 0, Vec::new()));
    assert!(sealed);
    assert_eq!(shown.as_deref(), Some("select 2"));
    assert_eq!(left, None);
    assert_eq!((out.moved, out.waiting, out.refused), (1, 0, Vec::new()));
    assert_eq!(sql(&world.viewer, world.team, SECOND), None);
    assert_eq!(queries.get(&mine).unwrap()["query"], json!("select 2"));
}

async fn save_first(device: &Device, team: TeamId, sql: &str) -> Result<TeamPublish, SyncError> {
    let edit = TeamEdit {
        opened: Some(query(FIRST, "Users", "select 1")),
        edited: query(FIRST, "Users", sql),
    };
    device.sync.save_team_queries(team, Vec::new(), vec![edit]).await
}

// The device that moved it has the query in My Queries. The owner sees only a sealed deletion.
#[tokio::test]
async fn a_save_of_a_query_that_left_an_encrypted_team_is_refused_or_asks() {
    let world = shared_world().await;
    let (editor, queries) = mover(&world).await;
    let out = moving(LibraryPlace::Team(world.team), LibraryPlace::Personal, FIRST);
    editor.sync.move_queries(out).await.unwrap();
    editor.pass().await;

    let refused = save_first(&editor, world.team, "select 'mover'").await;
    let gone = world.open(FIRST).await.2;
    let asked = save_first(&world.owner, world.team, "select 'owner'").await.unwrap();
    let conflict = world.owner.sync.conflicts().await.unwrap().remove(0);
    world
        .owner
        .sync
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
        .await
        .unwrap();
    world.owner.pass().await;

    assert_eq!(refused.unwrap_err().code(), "sync.team_library.item_gone");
    assert_eq!(gone, RecordBody::Deleted);
    assert_eq!(asked.conflicts, 1);
    assert_eq!(sql(&world.owner, world.team, FIRST).as_deref(), Some("select 'owner'"));
    assert_eq!(
        queries.get(&id(FIRST).to_uppercase()).unwrap()["query"],
        json!("select 1")
    );
    world.assert_sealed();
}

#[tokio::test]
async fn keep_mine_over_a_query_that_left_an_encrypted_team_goes_up_sealed_under_a_new_id() {
    let world = shared_world().await;
    let (editor, queries) = mover(&world).await;
    editor.wire.cut_next_push();
    save_first(&editor, world.team, "select 'edited'").await.unwrap();
    // As another device of this account moved it.
    queries.put(
        &id(FIRST).to_uppercase(),
        json!({"name": "Users", "query": "select 1", "sort_order": 0}),
    );
    publish(&world.owner, world.team, Vec::new()).await;
    editor.pass().await;

    let conflict = editor.sync.conflicts().await.unwrap().remove(0);
    editor
        .sync
        .resolve_conflict(conflict.key, conflict.digest, ConflictChoice::KeepMine)
        .await
        .unwrap();
    editor.pass().await;
    world.viewer.pass().await;

    assert_eq!(world.open(FIRST).await.2, RecordBody::Deleted);
    let team = ScopeName::Team(world.team).wire();
    let held = world
        .viewer
        .store
        .as_ref()
        .unwrap()
        .team_blocking(&team)
        .unwrap()
        .unwrap();
    let texts: Vec<&str> = held
        .items
        .iter()
        .filter_map(|item| item.fields["query"].as_str())
        .collect();
    assert_eq!(texts, ["select 'edited'"]);
    assert_ne!(held.items[0].id, id(FIRST));
    world.assert_sealed();
}

// The team's copy is hidden without the key, so a move that only waited would show the query nowhere.
#[tokio::test]
async fn a_move_into_a_team_whose_key_this_device_lost_is_blocked_and_can_be_taken_back() {
    let world = shared_world().await;
    let (editor, queries) = mover(&world).await;
    let mine = id(SECOND).to_uppercase();
    let request = |from, to| moving(from, to, SECOND);
    let (personal, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));
    editor.wire.set_offline(true);
    let into = editor.sync.move_queries(request(personal, team)).await.unwrap();
    let editor = editor.without_its_keys().await;
    editor.wire.set_offline(false);
    editor.try_pass().await.ok();

    let shown = editor.sync.query_moves().await.unwrap();
    let undone = editor.sync.move_queries(request(team, personal)).await.unwrap();

    assert_eq!((into.moved, into.waiting), (0, 1));
    let code = "sync.team_library.not_confirmed".to_owned();
    assert_eq!(shown[0].state, QueryMoveState::Blocked { code });
    assert_eq!((undone.moved, undone.refused), (1, Vec::new()));
    assert!(editor.sync.query_moves().await.unwrap().is_empty());
    assert_eq!(queries.get(&mine).unwrap()["query"], json!("select 2"));
    assert_eq!(sql(&editor, world.team, SECOND), None);
}

#[tokio::test]
async fn a_move_out_of_a_team_the_account_left_without_its_key_finds_the_item_gone() {
    let world = shared_world().await;
    let editor = &world.editor;
    let left_out = vec![editor.account];
    world.owner.keys.rotate_team(world.team, left_out).await.unwrap();
    editor.pass().await;
    world.server.set_role(world.team, editor.account, None);
    editor.pass().await;

    let out = moving(LibraryPlace::Team(world.team), LibraryPlace::Personal, FIRST);
    let done = editor.sync.move_queries(out).await.unwrap();

    assert_eq!(done.refused.len(), 1);
    assert_eq!(done.refused[0].1, "sync.team_library.item_gone");
}

// The team's copy is hidden now, so the one in My Queries is the only one the person can read.
#[tokio::test]
async fn a_move_out_of_a_team_whose_key_this_device_lost_keeps_both_when_taken_back() {
    for answered in [true, false] {
        let world = shared_world().await;
        let (editor, queries) = mover(&world).await;
        let (personal, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));
        editor.wire.cut_next_push();
        let out = editor.sync.move_queries(moving(team, personal, FIRST)).await.unwrap();
        let editor = editor.without_its_keys().await;
        editor.try_pass().await.ok();

        let both = if answered {
            let answer = QueryMoveAnswer {
                item: TeamItemRef {
                    kind: TeamLibraryKind::Query,
                    id: id(FIRST),
                },
                from: team,
                to: personal,
                seen: None,
                keep: QueryMoveKeep::Source,
            };
            editor.sync.answer_query_move(answer).await.unwrap()
        } else {
            let undone = editor.sync.move_queries(moving(personal, team, FIRST)).await.unwrap();
            undone.kept_both.len() == 1
        };

        assert_eq!((out.moved, out.waiting), (0, 1));
        assert!(both, "answered: {answered}");
        assert_eq!(
            queries.get(&id(FIRST).to_uppercase()).unwrap()["query"],
            json!("select 1")
        );
    }
}

#[tokio::test]
async fn a_move_into_a_team_whose_key_needs_someone_names_what_it_waits_for() {
    let rotation = |world: &World| world.server.keep_rotation_due(world.team);
    let cases = [
        ("rotation_due", None),
        (
            "key_stopped",
            Some((KeyVersionState::Stopped, Some(StoppedCause::CatchUp))),
        ),
        ("key_ended", Some((KeyVersionState::Ended, None))),
    ];
    for (name, key) in cases {
        let world = shared_world().await;
        let (editor, _queries) = mover(&world).await;
        match key {
            Some((state, cause)) => key_is(&editor, &world, state, cause).await,
            None => rotation(&world),
        }
        let (personal, team) = (LibraryPlace::Personal, LibraryPlace::Team(world.team));

        let into = editor.sync.move_queries(moving(personal, team, SECOND)).await.unwrap();
        let shown = editor.sync.query_moves().await.unwrap();
        let editor = editor.restarted().await;
        let after_a_restart = editor.sync.query_moves().await.unwrap();

        let code = format!("sync.team_library.{name}");
        assert_eq!((into.waiting, into.problem.as_ref()), (1, Some(&code)));
        assert_eq!(shown[0].state, QueryMoveState::Blocked { code: code.clone() });
        if key.is_some() {
            assert_eq!(after_a_restart[0].state, QueryMoveState::Blocked { code });
        }
    }
}
