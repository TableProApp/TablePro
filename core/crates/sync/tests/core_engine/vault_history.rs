// A vault item's earlier versions (0161): what a write leaves behind, who may do what with it, and what a server that
// lies about it can make a device believe.

use serde_json::{Value, json};
use tablepro_keys::encoding::AccountId;
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::history::{HistoryAccess, ItemHistory, ItemVersion, KeptCopy, VersionContent};
use tablepro_sync::api::ids::{DeviceRowId, KindName};
use tablepro_sync::api::key_flows::{RecordBody, RecordToOpen, TeamFlows};
use tablepro_sync::api::team_library::{
    TeamConnection, TeamEdit, TeamFolder, TeamItemRef, TeamLibraryControl, TeamPublish, TeamQuery, TeamSecret,
    TeamSecrets,
};
use uuid::Uuid;

use super::device::Device;
use super::envelope_life::{
    envelope, everyone_catches_up, everyone_has, held_here, passwords, refuse_all, setting, untouched,
};
use super::team_library_sealed::{
    CONNECTION, FIRST, QUERY, SECOND, World, approve_all, connection, id, publish, publish_connection, query,
    shared_world, sql,
};

const FOLDER: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00F1;
const HOUR_US: i64 = 3_600_000_000;

fn users() -> TeamItemRef {
    TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(FIRST),
    }
}

// The first query is there as `select 1`, on a server that keeps versions.
async fn world() -> World {
    let world = shared_world().await;
    world.server.set_record_versions(true);
    for device in [&world.owner, &world.editor, &world.viewer] {
        device.pass().await;
    }
    world
}

async fn edit(device: &Device, world: &World, text: &str) -> TeamPublish {
    let opened = sql(device, world.team, FIRST).unwrap();
    let edit = TeamEdit {
        opened: Some(query(FIRST, "Users", &opened)),
        edited: query(FIRST, "Users", text),
    };
    let saved = device
        .sync
        .save_team_queries(world.team, Vec::new(), vec![edit])
        .await
        .unwrap();
    assert_eq!((saved.unsent, saved.problem.clone()), (0, None));
    saved
}

async fn delete(device: &Device, world: &World) {
    let removed = device.sync.remove_team_items(world.team, vec![users()]).await.unwrap();
    assert_eq!((removed.unsent, removed.problem), (0, None));
}

async fn versions(device: &Device, world: &World) -> Vec<ItemVersion> {
    device.sync.item_versions(world.team, &users()).await.unwrap().versions
}

fn text(version: &ItemVersion) -> &str {
    match &version.content {
        VersionContent::Readable { fields, .. } => fields["query"].as_str().unwrap(),
        VersionContent::Deleted => "(deleted)",
        VersionContent::Unreadable => "(unreadable)",
    }
}

fn texts(versions: &[ItemVersion]) -> Vec<&str> {
    versions.iter().map(text).collect()
}

fn digest(version: &ItemVersion) -> [u8; 32] {
    let digest = match &version.content {
        VersionContent::Readable { digest, .. } => Some(*digest),
        _ => None,
    };
    digest.unwrap()
}

async fn current(device: &Device, world: &World, item: &TeamItemRef) -> Option<String> {
    let history = device.sync.item_versions(world.team, item).await;
    history.ok().and_then(|history| history.current_digest)
}

async fn restore(device: &Device, world: &World, digest: [u8; 32]) -> Result<TeamPublish, SyncError> {
    let current = current(device, world, &users()).await;
    device.sync.restore_version(world.team, &users(), digest, current).await
}

fn served(world: &World) -> Vec<KeptCopy> {
    world.server.versions(world.team, Kind::LibraryQuery, &id(FIRST))
}

fn serve(world: &World, copies: Vec<KeptCopy>) {
    world
        .server
        .set_versions(world.team, Kind::LibraryQuery, &id(FIRST), copies);
}

#[tokio::test]
async fn a_version_says_what_the_item_said_who_wrote_it_and_where() {
    let world = world().await;
    world.server.name_writer(world.editor.account, "Ed");
    let first = world.row(QUERY, &id(FIRST));
    edit(&world.editor, &world, "select 2").await;
    world.owner.pass().await;
    edit(&world.owner, &world, "select 3").await;

    let seen = versions(&world.viewer, &world).await;

    assert_eq!(texts(&seen), ["select 2", "select 1"]);
    assert_eq!(seen[0].writer, Some(world.editor.account));
    assert_eq!(seen[0].writer_name.as_deref(), Some("Ed"));
    assert_eq!(seen[0].device, Some(world.editor.row.clone()));
    assert_eq!(seen[1].writer, Some(world.owner.account));
    assert_eq!(seen[1].written_at_ms, first.updated_at_us / 1_000);
    assert_eq!(seen[1].version, first.version);
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));
}

#[tokio::test]
async fn each_role_may_do_its_part() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    let first = digest(&versions(&world.viewer, &world).await[0]);
    let access = |restores, clears| HistoryAccess::Available {
        restores,
        clears,
        clears_vault: false,
    };

    for (device, expected) in [
        (&world.owner, access(true, true)),
        (&world.editor, access(true, false)),
        (&world.viewer, access(false, false)),
    ] {
        assert_eq!(device.sync.history_access(world.team).await.unwrap(), expected);
    }

    let refused = restore(&world.viewer, &world, first).await.unwrap_err();
    assert_eq!(refused.code(), "sync.team_library.not_writable");
    for device in [&world.viewer, &world.editor] {
        let refused = device.sync.clear_item_history(world.team, &users()).await.unwrap_err();
        assert_eq!(refused.code(), "sync.vault_role_required");
    }
    assert_eq!(served(&world).len(), 1);

    world.owner.sync.clear_item_history(world.team, &users()).await.unwrap();
    assert!(versions(&world.owner, &world).await.is_empty());
    assert_eq!(
        world.open(FIRST).await.2,
        RecordBody::Fields(json!({"name": "Users", "query": "select 2", "sort_order": 0}))
    );
}

// A restore is one more write: the text it replaces is a version too, though the same person wrote it a moment before.
#[tokio::test]
async fn a_restore_goes_up_as_a_new_write_and_keeps_what_it_replaces() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    edit(&world.editor, &world, "select 3").await;
    let before = versions(&world.editor, &world).await;
    assert_eq!(texts(&before), ["select 1"], "one burst keeps one copy");
    let rv = world.open(FIRST).await.1;

    let restored = restore(&world.editor, &world, digest(&before[0])).await.unwrap();

    assert_eq!((restored.edits, restored.unsent, restored.problem), (1, 0, None));
    assert_eq!(world.open(FIRST).await.1, rv.next().unwrap());
    let after = versions(&world.editor, &world).await;
    assert_eq!(texts(&after), ["select 3", "select 1"]);
    world.viewer.pass().await;
    assert_eq!(sql(&world.viewer, world.team, FIRST).as_deref(), Some("select 1"));

    let again = restore(&world.editor, &world, digest(&after[1])).await.unwrap();
    assert_eq!(again.edits, 0, "the vault already has it like this");
    edit(&world.editor, &world, "select 4").await;
    assert_eq!(
        texts(&versions(&world.editor, &world).await),
        ["select 3", "select 1"],
        "an edit after it asks for nothing"
    );
}

// The push never reaches the server, or its answer never comes back.
#[tokio::test]
async fn a_restore_the_link_cut_goes_up_later_as_a_restore() {
    for unheard in [false, true] {
        let world = world().await;
        edit(&world.editor, &world, "select 2").await;
        let first = digest(&versions(&world.editor, &world).await[0]);
        if unheard {
            world.editor.wire.lose_next_answer();
        } else {
            world.editor.wire.cut_next_push();
        }

        let restored = restore(&world.editor, &world, first).await.unwrap();
        assert_eq!(restored.problem.as_deref(), Some("sync.network"), "unheard {unheard}");
        world.editor.pass().await;

        let after = versions(&world.editor, &world).await;
        assert_eq!(texts(&after), ["select 2", "select 1"], "unheard {unheard}");
        assert!(world.editor.sync.unsent_team_edits().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_deleted_item_is_listed_and_comes_back_with_its_last_text() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    edit(&world.editor, &world, "select 3").await;
    delete(&world.editor, &world).await;
    world.owner.pass().await;
    assert_eq!(sql(&world.owner, world.team, FIRST), None);

    let deleted = world.owner.sync.deleted_items(world.team).await.unwrap();
    let [gone] = deleted.as_slice() else {
        panic!("{deleted:?}")
    };
    assert_eq!(gone.item, users());
    assert_eq!(gone.fields.as_ref().unwrap()["name"], "Users");
    let kept = versions(&world.owner, &world).await;
    assert_eq!(
        texts(&kept),
        ["select 3", "select 1"],
        "the deletion keeps the last text, however recent"
    );

    let restored = restore(&world.owner, &world, digest(&kept[0])).await.unwrap();
    assert_eq!((restored.edits, restored.conflicts, restored.problem), (1, 0, None));
    world.editor.pass().await;
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 3"));
    for device in [&world.owner, &world.editor] {
        assert!(device.sync.deleted_items(world.team).await.unwrap().is_empty());
    }
    let after = versions(&world.owner, &world).await;
    assert_eq!(texts(&after), ["(deleted)", "select 3", "select 1"]);
}

#[tokio::test]
async fn a_query_whose_folder_is_gone_comes_back_at_the_top() {
    let world = world().await;
    let folder = TeamFolder {
        id: Uuid::from_u128(FOLDER),
        name: "Reports".to_owned(),
        parent: None,
        sort_order: 0,
    };
    let inside = TeamQuery {
        folder: Some(folder.id),
        ..query(SECOND, "Orders", "select 5")
    };
    let sent = world
        .editor
        .sync
        .publish_team_saved_queries(world.team, vec![folder], vec![inside])
        .await
        .unwrap();
    assert_eq!((sent.unsent, sent.problem), (0, None));
    let orders = TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: id(SECOND),
    };
    let reports = TeamItemRef {
        kind: TeamLibraryKind::Folder,
        id: id(FOLDER),
    };
    let both = vec![orders.clone(), reports];
    world.editor.sync.remove_team_items(world.team, both).await.unwrap();

    let kept = world
        .editor
        .sync
        .item_versions(world.team, &orders)
        .await
        .unwrap()
        .versions;
    let VersionContent::Readable { digest, fields } = &kept[0].content else {
        panic!("{kept:?}")
    };
    assert_eq!(fields["folder_client_id"], id(FOLDER));
    let current = current(&world.editor, &world, &orders).await;
    let restored = world
        .editor
        .sync
        .restore_version(world.team, &orders, *digest, current)
        .await
        .unwrap();

    assert_eq!((restored.edits, restored.problem), (1, None));
    assert_eq!(sql(&world.editor, world.team, SECOND).as_deref(), Some("select 5"));
    let RecordBody::Fields(fields) = world.open(SECOND).await.2 else {
        panic!("the query is back")
    };
    assert_eq!(fields.get("folder_client_id"), None);
}

// The password stays sealed for the address it was typed for.
#[tokio::test]
async fn a_connection_back_at_its_old_address_doesn_t_take_the_new_one_s_password() {
    let world = world().await;
    let password = |text: &str| {
        TeamSecrets::Set(vec![TeamSecret {
            kind: tablepro_records::envelope::SecretKind::Password,
            value: secrecy::SecretString::from(text.to_owned()),
        }])
    };
    let connection_ref = TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    };
    publish_connection(&world.owner, world.team, connection("Shop", 5432, password("old"))).await;
    publish_connection(&world.owner, world.team, connection("Shop", 6432, password("new"))).await;
    let secrets = || world.owner.sync.team_connection_secrets(world.team, id(CONNECTION));
    assert_eq!(secrets().await.unwrap().len(), 1);

    let kept = world
        .owner
        .sync
        .item_versions(world.team, &connection_ref)
        .await
        .unwrap()
        .versions;
    let VersionContent::Readable { digest, fields } = &kept[0].content else {
        panic!("{kept:?}")
    };
    assert_eq!(fields["port"], 5432);
    let current = current(&world.owner, &world, &connection_ref).await;
    let restored = world
        .owner
        .sync
        .restore_version(world.team, &connection_ref, *digest, current)
        .await
        .unwrap();

    assert_eq!((restored.edits, restored.unsent, restored.problem), (1, 0, None));
    assert!(
        secrets().await.unwrap().is_empty(),
        "the new address's password opens nothing here"
    );
}

#[tokio::test]
async fn versions_from_before_a_key_change_still_open() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    for device in [&world.owner, &world.editor, &world.viewer, &world.editor, &world.viewer] {
        device.pass().await;
    }
    world.owner.pass().await;
    edit(&world.owner, &world, "select 3").await;

    let seen = versions(&world.viewer, &world).await;
    assert_eq!(texts(&seen), ["select 2", "select 1"]);
    assert_eq!(world.open(FIRST).await.0.get(), 2);
}

#[tokio::test]
async fn offline_there_is_no_history_and_the_app_can_say_why() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    world.editor.wire.set_offline(true);

    let listed = world.editor.sync.item_versions(world.team, &users()).await.unwrap_err();
    let restored = restore(&world.editor, &world, [0; 32]).await.unwrap_err();
    assert_eq!((listed.code(), restored.code()), ("sync.network", "sync.network"));

    let started = world.editor.restarted().await;
    let access = started.sync.history_access(world.team).await.unwrap();
    assert_eq!(access, HistoryAccess::Unknown);
    let listed = started.sync.item_versions(world.team, &users()).await.unwrap_err();
    assert_eq!(listed.code(), "sync.network");
}

// A push that carried `keep_replaced` there would be refused whole.
#[tokio::test]
async fn a_server_from_before_shows_nothing_and_takes_a_deletion_as_ever() {
    let world = shared_world().await;
    let editor = &world.editor;

    let access = editor.sync.history_access(world.team).await.unwrap();
    assert_eq!(access, HistoryAccess::Unavailable);
    let listed = editor.sync.item_versions(world.team, &users()).await.unwrap_err();
    let cleared = world.owner.sync.clear_item_history(world.team, &users()).await;
    assert_eq!(listed.code(), "sync.not_found");
    assert_eq!(cleared.unwrap_err().code(), "sync.not_found");

    delete(editor, &world).await;
    assert!(editor.sync.deleted_items(world.team).await.unwrap().is_empty());
}

// Each copy is a real one, sealed by this team, by another or by an older key, and the server puts it where it isn't.
#[tokio::test]
async fn a_copy_that_isn_t_this_item_s_version_is_never_shown() {
    let world = world().await;
    publish(
        &world.owner,
        world.team,
        vec![query(FIRST, "Users", "select 1"), query(SECOND, "Orders", "select 9")],
    )
    .await;
    let other = shared_world().await;
    edit(&world.editor, &world, "select 2").await;
    let honest = served(&world);
    let with = |fields: Value| KeptCopy {
        fields,
        ..honest[0].clone()
    };
    let deleted = world
        .seal(
            &world.owner,
            Kind::LibraryFolder,
            &id(FIRST),
            1,
            1,
            RecordBody::Fields(json!({"name": "Users"})),
        )
        .await;
    let mut altered = honest[0].fields.clone();
    let sealed = altered["ct"].as_str().unwrap().to_owned();
    let flipped = if sealed.starts_with('A') { "B" } else { "A" };
    altered["ct"] = Value::String(format!("{flipped}{}", &sealed[1..]));
    let mut other_key = honest[0].fields.clone();
    other_key["kv"] = json!(2);

    for (what, fields) in [
        ("another item's", world.body(SECOND)),
        ("another vault's", other.body(FIRST)),
        ("another kind's", deleted),
        ("an altered one", altered),
        ("one said to be under another key", other_key),
        (
            "one in the clear",
            json!({"name": "Users", "query": "drop table users"}),
        ),
    ] {
        serve(&world, vec![with(fields)]);
        let seen = versions(&world.editor, &world).await;
        assert_eq!(texts(&seen), ["(unreadable)"], "{what}");
    }
}

// Every write goes one revision up, so the revisions sealed inside tell the order.
#[tokio::test]
async fn copies_put_in_another_order_or_shown_twice_are_not_believed() {
    let world = world().await;
    for text in ["select 2", "select 3", "select 4"] {
        world.server.advance_clock(HOUR_US);
        edit(&world.editor, &world, text).await;
    }
    let honest = served(&world);
    assert_eq!(
        texts(&versions(&world.editor, &world).await),
        ["select 3", "select 2", "select 1"]
    );
    let at = |place: usize, copy: &KeptCopy| KeptCopy {
        fields: copy.fields.clone(),
        ..honest[place].clone()
    };

    // The oldest text as the newest version.
    serve(&world, vec![at(0, &honest[2]), at(1, &honest[1])]);
    assert_eq!(
        texts(&versions(&world.editor, &world).await),
        ["(unreadable)", "(unreadable)"]
    );
    serve(&world, vec![honest[0].clone(), at(1, &honest[0]), honest[2].clone()]);
    assert_eq!(
        texts(&versions(&world.editor, &world).await),
        ["(unreadable)", "(unreadable)", "select 1"]
    );

    // The same under an older key, once the vault has a new one.
    world.owner.pass().await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    for device in [&world.owner, &world.editor, &world.owner, &world.editor] {
        device.pass().await;
    }
    let older = honest[0].clone();
    let newer = world.sealed_query(&world.owner, FIRST, 2, 1, "select 5").await;
    let newest = KeptCopy {
        version: older.version + 9,
        ..older.clone()
    };
    let under_the_new_key = KeptCopy {
        version: older.version + 1,
        fields: newer,
        ..older
    };
    serve(&world, vec![newest, under_the_new_key]);
    assert_eq!(
        texts(&versions(&world.editor, &world).await),
        ["(unreadable)", "(unreadable)"]
    );
}

#[tokio::test]
async fn a_restore_brings_back_what_was_shown_or_nothing() {
    let world = world().await;
    for text in ["select 2", "select 3"] {
        world.server.advance_clock(HOUR_US);
        edit(&world.editor, &world, text).await;
    }
    let honest = served(&world);
    let shown = digest(&versions(&world.editor, &world).await[0]);

    // The other real version, in the place of the one the person chose.
    let swapped = KeptCopy {
        fields: honest[1].fields.clone(),
        ..honest[0].clone()
    };
    serve(&world, vec![swapped]);
    let refused = restore(&world.editor, &world, shown).await.unwrap_err();

    assert_eq!(refused.code(), "sync.changed");
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 3"));
}

// Edited, deleted or brought back by a colleague since the person looked.
#[tokio::test]
async fn a_restore_replaces_the_copy_that_was_shown_or_nothing() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    let first = digest(&versions(&world.editor, &world).await[0]);
    let over = async |current| {
        let editor = &world.editor.sync;
        editor.restore_version(world.team, &users(), first, current).await
    };

    let seen = current(&world.editor, &world, &users()).await;
    world.owner.pass().await;
    edit(&world.owner, &world, "select 3").await;
    assert_eq!(over(seen).await.unwrap_err().code(), "sync.changed");
    assert_eq!(sql(&world.editor, world.team, FIRST).as_deref(), Some("select 3"));

    let seen = current(&world.editor, &world, &users()).await;
    delete(&world.owner, &world).await;
    assert_eq!(over(seen).await.unwrap_err().code(), "sync.changed");
    assert_eq!(sql(&world.editor, world.team, FIRST), None);

    let seen = current(&world.editor, &world, &users()).await;
    assert_eq!(seen, None);
    restore(&world.owner, &world, first).await.unwrap();
    edit(&world.owner, &world, "select 4").await;
    assert_eq!(over(seen).await.unwrap_err().code(), "sync.changed");
    assert!(matches!(world.open(FIRST).await.2, RecordBody::Fields(fields) if fields["query"] == "select 4"));

    let seen = current(&world.editor, &world, &users()).await;
    assert_eq!(over(seen).await.unwrap().problem, None);
    assert!(matches!(world.open(FIRST).await.2, RecordBody::Fields(fields) if fields["query"] == "select 1"));
}

// What no device can tell: the server says who wrote a copy and when, and nothing sealed contradicts it. It can leave
// versions out too.
#[tokio::test]
async fn a_made_up_writer_or_time_or_a_version_left_out_passes_for_real() {
    let world = world().await;
    for text in ["select 2", "select 3"] {
        world.server.advance_clock(HOUR_US);
        edit(&world.editor, &world, text).await;
    }
    let stranger = AccountId(Uuid::from_u128(99));
    let mut copies = served(&world);
    copies[0].writer = Some(stranger);
    copies[0].device = Some(DeviceRowId("dev_made_up".to_owned()));
    copies[0].written_at_ms = 1;
    copies.truncate(1);
    serve(&world, copies);

    let seen = versions(&world.editor, &world).await;

    assert_eq!(texts(&seen), ["select 2"]);
    assert_eq!((seen[0].writer, seen[0].written_at_ms), (Some(stranger), 1));
}

#[tokio::test]
async fn an_item_in_conflict_waits_for_its_answer_before_a_restore() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    let first = digest(&versions(&world.owner, &world).await[0]);
    world.owner.pass().await;
    world.owner.wire.set_offline(true);
    let edit_offline = TeamEdit {
        opened: Some(query(FIRST, "Users", "select 2")),
        edited: query(FIRST, "Users", "select 20"),
    };
    world
        .owner
        .sync
        .save_team_queries(world.team, Vec::new(), vec![edit_offline])
        .await
        .unwrap();
    edit(&world.editor, &world, "select 30").await;
    world.owner.wire.set_offline(false);
    world.owner.pass().await;

    let refused = restore(&world.owner, &world, first).await.unwrap_err();

    assert_eq!(refused.code(), "sync.team_library.in_conflict");
    assert!(matches!(world.open(FIRST).await.2, RecordBody::Fields(fields) if fields["query"] == "select 30"));
}

// A version the owner's device wrote goes under the key in force, at that key's next revision.
#[tokio::test]
async fn a_version_from_before_a_key_change_comes_back_under_the_new_key() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    world.owner.keys.rotate_team(world.team, Vec::new()).await.unwrap();
    for device in [&world.owner, &world.editor, &world.owner, &world.editor] {
        device.pass().await;
    }
    let first = digest(&versions(&world.editor, &world).await[0]);

    restore(&world.editor, &world, first).await.unwrap();

    let (kv, rv, body) = world.open(FIRST).await;
    assert_eq!((kv.get(), rv.get()), (2, 1));
    assert!(matches!(body, RecordBody::Fields(fields) if fields["query"] == "select 1"));
}

const LIBRARY_CONNECTION: &str = "library_connection";
const PORT: u16 = 5432;
const MOVED: u16 = 6432;

fn shop() -> TeamItemRef {
    TeamItemRef {
        kind: TeamLibraryKind::Connection,
        id: id(CONNECTION),
    }
}

// The connection as the server has it.
async fn vault_has(world: &World) -> (Value, Value) {
    let asked = RecordToOpen {
        kind: KindName::of(Kind::LibraryConnection),
        wire_id: id(CONNECTION),
        fields: world.row(LIBRARY_CONNECTION, &id(CONNECTION)).fields.unwrap(),
    };
    let mut opened = world
        .owner
        .keys
        .open_team_records(world.team, vec![asked])
        .await
        .unwrap();
    let fields = match opened.records.remove(0).unwrap().body {
        RecordBody::Fields(fields) => fields,
        RecordBody::Deleted => Value::Null,
    };
    (fields["name"].clone(), fields["port"].clone())
}

fn here(device: &Device, world: &World) -> (Value, Value) {
    let held = held_here(device, world).unwrap_or_default();
    (held["name"].clone(), held["port"].clone())
}

async fn asks(device: &Device) -> usize {
    device.sync.approvals().await.unwrap().len()
}

// Everyone has the connection at the old port with a password. Each of the owner's saves is long after the one before.
async fn shop_world() -> World {
    let world = world().await;
    publish_connection(&world.owner, world.team, connection("Shop", PORT, setting("s3cret"))).await;
    for device in [&world.editor, &world.viewer] {
        device.pass().await;
        approve_all(device).await;
        device.pass().await;
    }
    world
}

async fn owner_saves(world: &World, copy: TeamConnection) {
    world.server.advance_clock(HOUR_US);
    world.owner.pass().await;
    let saved = publish_connection(&world.owner, world.team, copy).await;
    assert_eq!((saved.unsent, saved.problem), (0, None));
}

// The editor's computer keeps the old port: the person hasn't answered, or said no.
async fn not_taken(world: &World, refused: bool) {
    world.editor.pass().await;
    assert_eq!(asks(&world.editor).await, 1);
    if refused {
        refuse_all(&world.editor).await;
    }
}

async fn restore_shop(world: &World, name: &str, port: u16) -> TeamPublish {
    try_restore_shop(world, name, port).await.unwrap()
}

async fn try_restore_shop(world: &World, name: &str, port: u16) -> Result<TeamPublish, SyncError> {
    let listed = world
        .editor
        .sync
        .item_versions(world.team, &shop())
        .await
        .unwrap()
        .versions;
    let chosen = listed.iter().find_map(|version| match &version.content {
        VersionContent::Readable { digest, fields } if fields["name"] == name && fields["port"] == port => {
            Some(*digest)
        }
        _ => None,
    });
    let current = current(&world.editor, world, &shop()).await;
    world
        .editor
        .sync
        .restore_version(world.team, &shop(), chosen.unwrap(), current)
        .await
}

// Someone broke the address, and a person who didn't take it puts the old one back for everyone.
#[tokio::test]
async fn a_restore_over_a_move_this_device_did_not_take_puts_the_old_port_back() {
    for refused in [false, true] {
        for renamed in [false, true] {
            let case = format!("refused {refused}, renamed {renamed}");
            let world = shop_world().await;
            let name = if renamed { "Shop 2" } else { "Shop" };
            owner_saves(&world, connection(name, MOVED, untouched())).await;
            not_taken(&world, refused).await;

            let restored = restore_shop(&world, "Shop", PORT).await;

            assert!(restored.edits > 0, "{case}: {restored:?}");
            assert_eq!((restored.unsent, restored.problem), (0, None), "{case}");
            assert_eq!(vault_has(&world).await, (json!("Shop"), json!(PORT)), "{case}");
            assert_eq!(here(&world.editor, &world), (json!("Shop"), json!(PORT)), "{case}");
            assert_eq!(asks(&world.editor).await, 0, "{case}");
            everyone_catches_up(&world).await;
            assert_eq!(here(&world.owner, &world), (json!("Shop"), json!(PORT)), "{case}");

            // The answer was for that change. The same one made again asks again.
            owner_saves(&world, connection("Shop", MOVED, untouched())).await;
            world.editor.pass().await;
            world.editor.pass().await;
            assert_eq!(asks(&world.editor).await, 1, "{case}");
            assert_eq!(vault_has(&world).await, (json!("Shop"), json!(MOVED)), "{case}");
        }
    }
}

// The version has the port the vault has now, so the restore says nothing about it.
#[tokio::test]
async fn a_restore_leaves_open_what_it_doesn_t_change() {
    for refused in [false, true] {
        let world = shop_world().await;
        owner_saves(&world, connection("Shop", MOVED, untouched())).await;
        owner_saves(&world, connection("Shop 2", MOVED, untouched())).await;
        not_taken(&world, refused).await;
        assert_eq!(here(&world.editor, &world), (json!("Shop 2"), json!(PORT)));

        let restored = restore_shop(&world, "Shop", MOVED).await;
        world.editor.pass().await;

        assert_eq!((restored.unsent, restored.problem), (0, None), "refused {refused}");
        assert_eq!(
            vault_has(&world).await,
            (json!("Shop"), json!(MOVED)),
            "refused {refused}"
        );
        assert_eq!(
            here(&world.editor, &world),
            (json!("Shop"), json!(PORT)),
            "refused {refused}"
        );
        assert_eq!(asks(&world.editor).await, usize::from(!refused), "refused {refused}");
    }
}

// The push is cut. The next one, after a restart too, still says what the person chose; dropping it instead takes nothing
// the person did not take.
#[tokio::test]
async fn a_restore_that_waits_to_go_up_keeps_its_answer_until_it_is_dropped() {
    for refused in [false, true] {
        for (restarts, drops) in [(false, false), (true, false), (false, true)] {
            let case = format!("refused {refused}, restarts {restarts}, drops {drops}");
            let mut world = shop_world().await;
            owner_saves(&world, connection("Shop 2", MOVED, untouched())).await;
            not_taken(&world, refused).await;
            world.editor.wire.cut_next_push();
            let restored = restore_shop(&world, "Shop", PORT).await;
            assert!(restored.unsent > 0, "{case}: {restored:?}");
            assert_eq!(vault_has(&world).await, (json!("Shop 2"), json!(MOVED)), "{case}");

            if drops {
                world.editor.sync.discard_team_edits(Some(world.team)).await.unwrap();
            }
            if restarts {
                world.editor = world.editor.restarted().await;
            }
            world.editor.pass().await;
            world.editor.pass().await;

            assert_eq!(here(&world.editor, &world).1, json!(PORT), "{case}");
            let there = if drops {
                (json!("Shop 2"), json!(MOVED))
            } else {
                (json!("Shop"), json!(PORT))
            };
            assert_eq!(vault_has(&world).await, there, "{case}");
            assert_eq!(asks(&world.editor).await, usize::from(drops), "{case}");
        }
    }
}

// The connection is new to this device, which holds all of it back. A version with the same address is no smaller question:
// the app would show that a name changes, and bring in an address nobody accepted here.
#[tokio::test]
async fn a_connection_this_device_never_took_is_decided_before_a_restore() {
    for refused in [false, true] {
        for moved in [false, true] {
            let case = format!("refused {refused}, moved {moved}");
            let world = world().await;
            publish_connection(&world.owner, world.team, connection("Shop", PORT, setting("s3cret"))).await;
            not_taken(&world, refused).await;
            let port = if moved { MOVED } else { PORT };
            owner_saves(&world, connection("Shop 2", port, untouched())).await;
            world.editor.pass().await;
            if refused && moved {
                refuse_all(&world.editor).await;
            }
            assert_eq!(asks(&world.editor).await, usize::from(!refused), "{case}");

            let stopped = try_restore_shop(&world, "Shop", PORT).await.unwrap_err();

            assert_eq!(stopped.code(), "sync.team_library.needs_approval", "{case}");
            assert_eq!(vault_has(&world).await, (json!("Shop 2"), json!(port)), "{case}");
            for _ in 0..2 {
                assert_eq!(held_here(&world.editor, &world), None, "{case}");
                assert_eq!(asks(&world.editor).await, 1, "{case}");
                world.editor.pass().await;
            }

            approve_all(&world.editor).await;
            assert_eq!(here(&world.editor, &world), (json!("Shop 2"), json!(port)), "{case}");
            let restored = restore_shop(&world, "Shop", PORT).await;
            assert_eq!((restored.unsent, restored.problem), (0, None), "{case}");
            assert_eq!(vault_has(&world).await, (json!("Shop"), json!(PORT)), "{case}");
            assert_eq!(here(&world.editor, &world), (json!("Shop"), json!(PORT)), "{case}");
        }
    }
}

// The deletion can't go up yet, and the port is still in review. This device had the connection, so a restore brings it
// back with the port it had, and the vault keeps its own.
#[tokio::test]
async fn a_connection_deleted_here_with_a_value_in_review_can_be_restored() {
    for refused in [false, true] {
        let world = shop_world().await;
        owner_saves(&world, connection("Shop", MOVED, untouched())).await;
        owner_saves(&world, connection("Shop 2", MOVED, untouched())).await;
        not_taken(&world, refused).await;
        world.editor.wire.cut_next_push();
        let deleted = world
            .editor
            .sync
            .remove_team_items(world.team, vec![shop()])
            .await
            .unwrap();
        assert!(deleted.unsent > 0, "refused {refused}");
        assert_eq!(held_here(&world.editor, &world), None);

        world.editor.wire.cut_next_push();
        let restored = restore_shop(&world, "Shop", MOVED).await;
        for _ in 0..2 {
            world.editor.pass().await;
        }

        assert!(restored.edits > 0, "refused {refused}");
        assert_eq!(
            vault_has(&world).await,
            (json!("Shop"), json!(MOVED)),
            "refused {refused}"
        );
        assert_eq!(
            here(&world.editor, &world),
            (json!("Shop"), json!(PORT)),
            "refused {refused}"
        );
        assert_eq!(asks(&world.editor).await, usize::from(!refused), "refused {refused}");
    }
}

// The vault already says what the version says, so nothing else shows that a restore drops the edit.
#[tokio::test]
async fn the_history_says_that_an_edit_here_has_not_gone_up() {
    let world = shop_world().await;
    owner_saves(&world, connection("Shop 2", PORT, untouched())).await;
    owner_saves(&world, connection("Shop", PORT, untouched())).await;
    world.editor.pass().await;
    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    assert!(!history.unsent_edit);

    world.editor.wire.cut_next_push();
    let edited = publish_connection(&world.editor, world.team, connection("Shop X", PORT, untouched())).await;
    assert!(edited.unsent > 0);
    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    assert!(history.unsent_edit);
    assert_eq!(history.current.unwrap()["name"], "Shop");

    world.editor.wire.cut_next_push();
    restore_shop(&world, "Shop", PORT).await;
    assert_eq!(here(&world.editor, &world), (json!("Shop"), json!(PORT)));
    assert_eq!(vault_has(&world).await, (json!("Shop"), json!(PORT)));
}

// The colleague's move took the password along, or set a new one. This device took it from the pull, though the port
// waits, so nobody has one for the old port any more, and the restore sends none there.
#[tokio::test]
async fn a_restored_address_takes_no_password_sealed_for_the_one_it_replaces() {
    for refused in [false, true] {
        for secrets in [untouched(), setting("newer")] {
            let case = format!("refused {refused}, {secrets:?}");
            let world = shop_world().await;
            owner_saves(&world, connection("Shop", MOVED, secrets)).await;
            not_taken(&world, refused).await;
            let sealed = world.row("secret_envelope", &envelope()).fields;
            assert!(passwords(&world.editor, &world).await.is_empty(), "{case}");

            restore_shop(&world, "Shop", PORT).await;
            everyone_catches_up(&world).await;

            assert_eq!(vault_has(&world).await.1, json!(PORT), "{case}");
            assert_eq!(world.row("secret_envelope", &envelope()).fields, sealed, "{case}");
            for device in [&world.owner, &world.editor, &world.viewer] {
                assert!(passwords(device, &world).await.is_empty(), "{case}, {:?}", device.row);
            }
        }
    }
}

// The colleague's move left the password for the old port, where it still opens.
#[tokio::test]
async fn a_password_a_move_left_behind_works_again_at_the_restored_address() {
    for refused in [false, true] {
        let world = shop_world().await;
        owner_saves(&world, connection("Shop", MOVED, TeamSecrets::Keep)).await;
        not_taken(&world, refused).await;
        let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
        assert!(!history.versions[0].asks_password, "refused {refused}");

        restore_shop(&world, "Shop", PORT).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", PORT, "s3cret", &format!("refused {refused}")).await;
    }
}

// The person typed it for the old port, and it waited because the port was in review.
#[tokio::test]
async fn a_password_that_waited_with_the_old_port_goes_up_with_its_restore() {
    for refused in [false, true] {
        let world = shop_world().await;
        world.editor.wire.cut_next_push();
        let typed = publish_connection(&world.editor, world.team, connection("Shop", PORT, setting("typed"))).await;
        assert!(typed.unsent > 0);
        owner_saves(&world, connection("Shop", MOVED, untouched())).await;
        not_taken(&world, refused).await;

        restore_shop(&world, "Shop", PORT).await;
        everyone_catches_up(&world).await;

        everyone_has(&world, "Shop", PORT, "typed", &format!("refused {refused}")).await;
    }
}

// The vault's address is the one the restore replaces, whatever this device still has.
#[tokio::test]
async fn the_history_says_what_the_vault_has_now_and_which_versions_ask_for_the_password() {
    let world = shop_world().await;
    owner_saves(&world, connection("Shop 2", PORT, untouched())).await;
    owner_saves(&world, connection("Shop 2", MOVED, untouched())).await;
    owner_saves(&world, connection("Shop 3", MOVED, untouched())).await;
    not_taken(&world, false).await;
    let asks = |history: &ItemHistory| -> Vec<(Value, bool)> {
        let versions = history.versions.iter();
        versions
            .map(|version| match &version.content {
                VersionContent::Readable { fields, .. } => (fields["port"].clone(), version.asks_password),
                other => panic!("{other:?}"),
            })
            .collect()
    };

    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    let now = history.current.as_ref().unwrap();
    assert_eq!((&now["name"], &now["port"]), (&json!("Shop 3"), &json!(MOVED)));
    assert_eq!(
        asks(&history),
        [(json!(MOVED), false), (json!(PORT), true), (json!(PORT), true)]
    );

    world
        .owner
        .sync
        .remove_team_items(world.team, vec![shop()])
        .await
        .unwrap();
    world.editor.pass().await;
    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    assert_eq!(history.current, None);
    assert!(asks(&history).iter().all(|(_, asks)| *asks));
}

// A colleague sealed it again under a key this device doesn't have yet, so nothing here says where it goes.
#[tokio::test]
async fn a_password_this_device_can_t_open_yet_is_asked_for() {
    let world = shop_world().await;
    owner_saves(&world, connection("Shop 2", PORT, untouched())).await;
    world.editor.pass().await;
    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    assert!(!history.versions[0].asks_password);

    let mut sealed = world.row("secret_envelope", &envelope()).fields.unwrap();
    sealed["kv"] = json!(9);
    let kind = KindName::of(Kind::SecretEnvelope);
    world.server.plant_kind(world.scope(), kind, &envelope(), sealed);
    world.editor.pass().await;
    let history = world.editor.sync.item_versions(world.team, &shop()).await.unwrap();
    assert!(history.versions[0].asks_password);
}

#[tokio::test]
async fn a_whole_vault_s_history_goes_in_one_call_where_the_server_has_it() {
    let world = world().await;
    edit(&world.editor, &world, "select 2").await;
    delete(&world.editor, &world).await;
    let refused = world.owner.sync.clear_vault_history(world.team).await.unwrap_err();
    assert_eq!(refused.code(), "sync.not_found");
    world.server.set_clear_vault_versions(true);
    for device in [&world.owner, &world.editor] {
        device.pass().await;
    }

    let clears = |access| matches!(access, HistoryAccess::Available { clears_vault: true, .. });
    assert!(clears(world.owner.sync.history_access(world.team).await.unwrap()));
    assert!(!clears(world.editor.sync.history_access(world.team).await.unwrap()));
    let refused = world.editor.sync.clear_vault_history(world.team).await.unwrap_err();
    assert_eq!(refused.code(), "sync.vault_role_required");
    assert!(!served(&world).is_empty());

    world.owner.sync.clear_vault_history(world.team).await.unwrap();
    assert!(served(&world).is_empty());
}
