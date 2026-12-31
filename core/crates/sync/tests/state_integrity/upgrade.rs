// A file schema 1 wrote, from `fixtures/schema_1.txt`, which that build made (0066, The state file), one schema 2 wrote,
// from `fixtures/schema_2.txt` (0086), one schema 4 wrote, from `fixtures/schema_4.txt` (0152), and one of schema 8 that
// 0.93.1 wrote to since, from `fixtures/schema_8_by_0_93_1.txt` (0163). Each generator builds
// only against its own build, so none is built here: `fixtures/schema_1.rs` is in 98bb0b75ce, `fixtures/schema_2.rs` in
// fb0e1f9e13 and `fixtures/schema_4.rs` and `fixtures/schema_8.rs` beside their texts. Each file opens as the file it was,
// in this schema's rows and sealed again under its anchor; the anchor's format 1 checkpoint reads, and schema 3's
// `zone_deletions` starts empty.

use std::path::Path;
use std::sync::Arc;

use sqlx::AssertSqlSafe;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use tablepro_keys::encoding::Version;
use tablepro_keys::keys::Ed25519Public;
use tablepro_keys::trust::Replaced;
use tablepro_sync::api::device_store::DeviceItem;
use tablepro_sync::api::error::StateError;
use tablepro_sync::api::ids::{Cursor, ScopeName};
use tablepro_sync::api::state::{
    KeyTrust, Opened, Row, RowKey, ScopeRow, StateFiles, StateIdentity, StateStore, StoreRow, SyncTrust, Table,
};
use tablepro_sync::state::{SCHEMA_VERSION, state_name};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::support::{Disk, Items, account, get, icloud, identity, put, table};

const FIXTURE: &str = include_str!("fixtures/schema_1.txt");
const SCHEMA_2: &str = include_str!("fixtures/schema_2.txt");
const SCHEMA_4: &str = include_str!("fixtures/schema_4.txt");
const SCHEMA_8_BY_0_93_1: &str = include_str!("fixtures/schema_8_by_0_93_1.txt");

const SCHEMA_1_MIGRATIONS: [&str; 2] = ["20261126000000_state_tables.sql", "20261126000001_pending_bases.sql"];
const SCHEMA_2_MIGRATIONS: [&str; 6] = [
    "20261126000000_state_tables.sql",
    "20261126000001_pending_bases.sql",
    "20261126000002_refused_and_stores_kinds.sql",
    "20261126000003_moves.sql",
    "20261126000004_left_behind.sql",
    "20261128000000_last_synced.sql",
];

const SCHEMA_4_MIGRATIONS: [&str; 8] = [
    "20261126000000_state_tables.sql",
    "20261126000001_pending_bases.sql",
    "20261126000002_refused_and_stores_kinds.sql",
    "20261126000003_moves.sql",
    "20261126000004_left_behind.sql",
    "20261128000000_last_synced.sql",
    "20261129000000_zone_deletions.sql",
    "20261202000000_sealed_records.sql",
];

const SCHEMA_8_MIGRATIONS: [&str; 4] = [
    "20261227000000_sealed_team_libraries.sql",
    "20261228000000_team_scopes.sql",
    "20261230000000_team_joins.sql",
    "20261231000000_vault_requests.sql",
];

type Stored = Vec<(String, Vec<u8>, Vec<u8>)>;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

// The rows and device items the schema 1 build left for one of its files.
fn fixture(file: &str, identity: &StateIdentity) -> (Stored, Items) {
    fixture_of(FIXTURE, file, identity)
}

// The rows and device items an older build left for one of its files, as its fixture text holds them.
fn fixture_of(text: &str, file: &str, identity: &StateIdentity) -> (Stored, Items) {
    let state = state_name(identity);
    let mut rows = Stored::new();
    let mut items = Items::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let parts: Vec<&str> = line.split(' ').collect();
        if parts[0] != file {
            continue;
        }
        let read = match parts[1..] {
            ["row", table, key, columns] => {
                rows.push((table.to_owned(), unhex(key), unhex(columns)));
                true
            }
            ["item", "mac_key", value] => {
                items.insert(
                    DeviceItem::StateMacKey { state: state.clone() },
                    Zeroizing::new(unhex(value)),
                );
                true
            }
            ["item", "root", value] => {
                items.insert(
                    DeviceItem::AnchorRoot { state: state.clone() },
                    Zeroizing::new(unhex(value)),
                );
                true
            }
            ["item", "checkpoint", digest, part, value] => {
                let item = DeviceItem::AnchorCheckpoint {
                    state: state.clone(),
                    checkpoint: unhex(digest).try_into().unwrap(),
                    part: part.parse().unwrap(),
                };
                items.insert(item, Zeroizing::new(unhex(value)));
                true
            }
            _ => false,
        };
        assert!(read, "a fixture line this test does not read: {line}");
    }
    assert!(!rows.is_empty() && !items.is_empty(), "no {file} file in the fixture");
    (rows, items)
}

// The file on disk as schema 1 left it: that schema's two migrations, then its rows as they were stored.
async fn write_file(disk: &Disk, identity: &StateIdentity, rows: &Stored) {
    write_file_at(disk, identity, rows, &SCHEMA_1_MIGRATIONS).await;
}

// The file on disk as an older schema left it: that schema's migrations, then its rows as they were stored.
async fn write_file_at(disk: &Disk, identity: &StateIdentity, rows: &Stored, schema: &[&str]) {
    let path = disk.path(identity);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let migrations = tempfile::tempdir().unwrap();
    for name in schema {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations/state")
            .join(name);
        std::fs::copy(source, migrations.path().join(name)).unwrap();
    }
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    sqlx::migrate::Migrator::new(migrations.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    for (table, key, columns) in rows {
        sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO {table} (key, columns) VALUES (?, ?)"
        )))
        .bind(key)
        .bind(columns)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
}

async fn schema_1_disk(file: &str, identity: &StateIdentity) -> Disk {
    let disk = Disk::new();
    let (rows, items) = fixture(file, identity);
    write_file(&disk, identity, &rows).await;
    disk.store.set_items(items);
    disk
}

async fn schema_2_disk(file: &str, identity: &StateIdentity, rows: impl FnOnce(&mut Stored)) -> Disk {
    let disk = Disk::new();
    let (mut stored, items) = fixture_of(SCHEMA_2, file, identity);
    rows(&mut stored);
    write_file_at(&disk, identity, &stored, &SCHEMA_2_MIGRATIONS).await;
    disk.store.set_items(items);
    disk
}

async fn schema_4_disk(file: &str, identity: &StateIdentity, rows: impl FnOnce(&mut Stored)) -> Disk {
    let disk = Disk::new();
    let (mut stored, items) = fixture_of(SCHEMA_4, file, identity);
    rows(&mut stored);
    write_file_at(&disk, identity, &stored, &SCHEMA_4_MIGRATIONS).await;
    disk.store.set_items(items);
    disk
}

fn v(value: u32) -> Version {
    Version::new(value).unwrap()
}

// Schema 1 kept no replace point, so each replaced IK verifies nothing under it as history.
fn schema_1_replaced() -> Vec<Replaced> {
    [1, 2]
        .map(|byte| Replaced {
            ik: Ed25519Public([byte; 32]),
            av: v(1),
        })
        .to_vec()
}

async fn binding_of(state: &Arc<dyn StateStore>) -> (u32, u64) {
    let binding = match get(state, RowKey::Binding).await {
        Some(Row::Binding(binding)) => Some(binding),
        _ => None,
    };
    let binding = binding.unwrap();
    (binding.schema_version, binding.counter)
}

fn checkpoint_formats(disk: &Disk) -> Vec<u8> {
    disk.store
        .items()
        .into_iter()
        .filter(|(item, _)| matches!(item, DeviceItem::AnchorCheckpoint { part: 0, .. }))
        .map(|(_, value)| value[0])
        .collect()
}

#[tokio::test]
async fn a_schema_1_file_opens_fresh_in_this_schema_and_sealed_again() {
    let disk = schema_1_disk("service", &identity()).await;
    assert_eq!(checkpoint_formats(&disk), [1]);

    let state = disk.open().await;

    assert_eq!(state.opened(), &Opened::FRESH);
    // The open's own commit, two more, then the upgrade's.
    assert_eq!(binding_of(&state).await, (SCHEMA_VERSION, 4));
    match get(&state, RowKey::KeyPin(account())).await {
        Some(Row::KeyPin(pin)) => assert_eq!(pin.replaced, schema_1_replaced()),
        other => panic!("no pin: {other:?}"),
    }
    match get(&state, RowKey::Scope(ScopeName::Personal)).await {
        Some(Row::Scope(scope)) => {
            assert_eq!(scope.push_wait, None);
            assert_eq!(scope.cursor, Some(Cursor::Service("cursor-1".to_owned())));
        }
        other => panic!("no scope: {other:?}"),
    }
    let objects = table(&state, Table::KeyObjects).await;
    assert_eq!(objects.len(), 2);
    assert!(
        objects
            .iter()
            .all(|row| matches!(row, Row::KeyObject(object) if object.served.is_none()))
    );
    assert_eq!(table(&state, Table::Bases).await.len(), 1);
    assert_eq!(checkpoint_formats(&disk), [2]);
    drop(state);

    let state = disk.open().await;
    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(binding_of(&state).await, (SCHEMA_VERSION, 4));
}

#[tokio::test]
async fn a_changed_schema_1_file_is_refused() {
    let disk = Disk::new();
    let (mut rows, items) = fixture("service", &identity());
    let columns = rows
        .iter_mut()
        .filter(|(table, ..)| table == "scopes")
        .map(|(_, _, columns)| columns)
        .find(|columns| columns.windows(8).any(|bytes| bytes == b"cursor-1"))
        .unwrap();
    let at = columns.windows(8).position(|bytes| bytes == b"cursor-1").unwrap();
    columns[at + 7] = b'2';
    write_file(&disk, &identity(), &rows).await;
    disk.store.set_items(items);

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::Integrity));
}

#[tokio::test]
async fn a_schema_1_anchor_without_its_file_rebuilds_on_its_format_1_checkpoint() {
    let disk = Disk::new();
    let (_, items) = fixture("service", &identity());
    disk.store.set_items(items);

    let state = disk.open().await;

    let KeyTrust::Rebuild { checkpoint } = &state.opened().key_tables else {
        panic!("not a rebuild: {:?}", state.opened());
    };
    let pin = checkpoint.pins.iter().find(|pin| pin.account == account()).unwrap();
    assert_eq!(pin.replaced, schema_1_replaced());
    assert_eq!(checkpoint.pins.len(), 2);
    assert_eq!(checkpoint.versions.len(), 1);
    assert_eq!(checkpoint.envelopes.len(), 1);
    match get(&state, RowKey::KeyPin(account())).await {
        Some(Row::KeyPin(installed)) => assert_eq!(installed.replaced, schema_1_replaced()),
        other => panic!("no pin: {other:?}"),
    }
}

#[tokio::test]
async fn a_schema_1_copy_restored_after_the_upgrade_opens_stale_in_this_schema() {
    let disk = schema_1_disk("service", &identity()).await;
    let copy = std::fs::read(disk.path(&identity())).unwrap();
    let state = disk.open().await;
    put(
        &state,
        vec![Row::Store(StoreRow {
            store: "connections.json".to_owned(),
            generation: Uuid::from_u128(9),
            sequence: 5,
        })],
    )
    .await;
    drop(state);

    disk.restore(&identity(), &copy).await;
    let state = disk.open().await;

    assert_eq!(state.opened().sync_tables, SyncTrust::Refill);
    assert!(matches!(state.opened().key_tables, KeyTrust::Rebuild { .. }));
    assert_eq!(binding_of(&state).await.0, SCHEMA_VERSION);
    match get(&state, RowKey::KeyPin(account())).await {
        Some(Row::KeyPin(pin)) => assert_eq!(pin.replaced, schema_1_replaced()),
        other => panic!("no pin: {other:?}"),
    }
}

// The upgrade writes nothing while the anchor cannot be read, and runs once it can.
#[tokio::test]
async fn a_schema_1_file_waits_for_its_device_store_before_it_upgrades() {
    let disk = schema_1_disk("service", &identity()).await;
    disk.store.set_unavailable(true);

    assert_eq!(
        disk.files.open(identity()).await.err(),
        Some(StateError::AnchorUnsettled)
    );
    assert_eq!(checkpoint_formats(&disk), [1]);

    disk.store.set_unavailable(false);
    let state = disk.open().await;
    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(binding_of(&state).await, (SCHEMA_VERSION, 4));
}

// The iCloud file's rows that only the engine can judge, its `stores` row per kind, stay for the engine's next fetch.
#[tokio::test]
async fn a_schema_1_icloud_file_opens_fresh_with_its_kind_rows_kept() {
    let disk = schema_1_disk("icloud", &icloud()).await;

    let state = disk.open_as(&icloud()).await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(binding_of(&state).await.0, SCHEMA_VERSION);
    let stores: Vec<String> = table(&state, Table::Stores)
        .await
        .into_iter()
        .filter_map(|row| match row {
            Row::Store(row) => Some(row.store),
            _ => None,
        })
        .collect();
    assert_eq!(stores, ["connections.json/connection", "connections.json/ssh_profile"]);
    match get(&state, RowKey::Scope(ScopeName::Personal)).await {
        Some(Row::Scope(ScopeRow { cursor, push_wait, .. })) => {
            assert_eq!(cursor, Some(Cursor::CloudKit(vec![0xc1, 0xc2])));
            assert_eq!(push_wait, None);
        }
        other => panic!("no scope: {other:?}"),
    }
}

// A newer build's file is refused, and stays as it was rather than starting over.
#[tokio::test]
async fn a_file_of_a_newer_schema_is_refused_and_kept() {
    let disk = Disk::new();
    drop(disk.open().await);
    let columns = disk.raw(&identity(), Table::Binding, &RowKey::Binding).await;
    let schema = [&[1, 0, 0, 0, 8][..], &u64::from(SCHEMA_VERSION).to_be_bytes()].concat();
    let at = columns.windows(schema.len()).position(|bytes| bytes == schema).unwrap();
    let mut newer = columns.clone();
    newer[at + schema.len() - 1] += 1;
    disk.tamper(
        &identity(),
        "UPDATE binding SET columns = ? WHERE key = ?",
        vec![newer.clone(), RowKey::Binding.encoded()],
    )
    .await;

    for _ in 0..2 {
        assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::Integrity));
    }
    assert_eq!(disk.raw(&identity(), Table::Binding, &RowKey::Binding).await, newer);
}

// A beta build's file: it opens fresh in this schema, sealed again under its anchor, its own tables' rows kept, no
// deletion of the zone's read into it and no floor or mark, so its personal scope starts over (0114).
#[tokio::test]
async fn a_schema_2_file_opens_fresh_in_this_schema_with_its_rows() {
    for (file, identity) in [("service", identity()), ("icloud", icloud())] {
        let disk = schema_2_disk(file, &identity, |_| {}).await;

        let state = disk.open_as(&identity).await;

        assert_eq!(state.opened(), &Opened::FRESH, "{file}");
        assert_eq!(binding_of(&state).await.0, SCHEMA_VERSION, "{file}");
        assert!(get(&state, RowKey::Move).await.is_some(), "{file}");
        assert!(table(&state, Table::ZoneDeletions).await.is_empty(), "{file}");
        for sealed in [Table::SealedFloors, Table::SealedIds, Table::SealedMarks] {
            assert!(table(&state, sealed).await.is_empty(), "{file}");
        }
        drop(state);
        let state = disk.open_as(&identity).await;
        assert_eq!(state.opened(), &Opened::FRESH, "{file}");
    }
    let disk = schema_2_disk("icloud", &icloud(), |_| {}).await;
    let state = disk.open_as(&icloud()).await;
    assert_eq!(table(&state, Table::LeftBehind).await.len(), 1);
    assert_eq!(table(&state, Table::Bases).await.len(), 1);
}

// Its MAC still covers every row it wrote: the iCloud file's open move, changed to a done one this build reads, is
// refused.
#[tokio::test]
async fn a_changed_schema_2_file_is_refused() {
    let disk = schema_2_disk("icloud", &icloud(), |rows| {
        let (_, _, columns) = rows.iter_mut().find(|(table, ..)| table == "moves").unwrap();
        let phase = columns.len() - b"open".len();
        columns[phase..].copy_from_slice(b"done");
    })
    .await;

    assert_eq!(disk.files.open(icloud()).await.err(), Some(StateError::Integrity));
}

// The file of every released build before sealed team libraries: the floors, ids and mark of its personal records stay,
// or each would start over.
#[tokio::test]
async fn a_schema_4_file_opens_fresh_in_this_schema_with_every_row() {
    for (file, identity) in [("service", identity()), ("icloud", icloud())] {
        let disk = schema_4_disk(file, &identity, |_| {}).await;
        let (stored, _) = fixture_of(SCHEMA_4, file, &identity);

        let state = disk.open_as(&identity).await;
        assert_eq!(state.opened(), &Opened::FRESH, "{file}");
        assert_eq!(binding_of(&state).await.0, SCHEMA_VERSION, "{file}");
        for kind in Table::SYNC
            .into_iter()
            .chain(Table::KEY)
            .filter(|kind| *kind != Table::Binding)
        {
            let wrote = stored.iter().filter(|(name, ..)| name == kind.name()).count();
            assert_eq!(table(&state, kind).await.len(), wrote, "{file} {}", kind.name());
        }
        drop(state);

        let state = disk.open_as(&identity).await;
        assert_eq!(state.opened(), &Opened::FRESH, "{file}");
    }
    let disk = schema_4_disk("service", &identity(), |_| {}).await;
    let state = disk.open().await;
    let floors = table(&state, Table::SealedFloors).await;
    let [Row::SealedFloor(floor)] = floors.as_slice() else {
        panic!("not one floor: {floors:?}");
    };
    let copy = floor.copy.as_ref().unwrap();
    assert_eq!((copy.kv, copy.rv, copy.wrote), (v(2), v(7), true));
    assert_eq!(copy.fields, Some(serde_json::json!({"name": "Prod"})));
    assert_eq!(floor.sent.map(|sent| sent.rv), Some(v(8)));
    assert_eq!(table(&state, Table::SealedIds).await.len(), 1);
    assert_eq!(table(&state, Table::SealedMarks).await.len(), 1);
}

#[tokio::test]
async fn a_changed_schema_4_file_is_refused() {
    let disk = schema_4_disk("service", &identity(), |rows| {
        let (_, _, columns) = rows.iter_mut().find(|(table, ..)| table == "sealed_floors").unwrap();
        let at = columns.windows(4).position(|bytes| bytes == b"Prod").unwrap();
        columns[at..at + 4].copy_from_slice(b"Test");
    })
    .await;

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::Integrity));
}

// The person went back to 0.93.1 and on again. That build keeps `vault_requests` as it is and changes the rows it speaks
// of, so this one takes nothing from it: it must not start the key of a vault that has got one meanwhile (0163).
#[tokio::test]
async fn a_schema_8_file_the_old_stable_wrote_to_opens_fresh_and_asks_for_no_vault() {
    let disk = Disk::new();
    let (stored, items) = fixture_of(SCHEMA_8_BY_0_93_1, "service", &identity());
    for left in ["vault_requests", "team_joins", "team_scopes"] {
        assert_eq!(stored.iter().filter(|(name, ..)| name == left).count(), 1, "{left}");
    }
    let schema = [&SCHEMA_4_MIGRATIONS[..], &SCHEMA_8_MIGRATIONS].concat();
    write_file_at(&disk, &identity(), &stored, &schema).await;
    disk.store.set_items(items);

    let state = disk.open().await;

    assert_eq!(state.opened(), &Opened::FRESH);
    assert_eq!(binding_of(&state).await.0, SCHEMA_VERSION);
    for cleared in [Table::VaultRequests, Table::TeamJoins, Table::TeamScopes] {
        assert!(table(&state, cleared).await.is_empty(), "{}", cleared.name());
    }
    assert!(get(&state, RowKey::KeyPin(account())).await.is_some());
    assert!(get(&state, RowKey::Scope(ScopeName::Personal)).await.is_some());
    match get(&state, RowKey::Store("connections.json".to_owned())).await {
        Some(Row::Store(StoreRow { sequence, .. })) => assert_eq!(sequence, 5),
        other => panic!("no store: {other:?}"),
    }
}
