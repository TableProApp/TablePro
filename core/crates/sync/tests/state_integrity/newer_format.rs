// A file a newer build wrote (0105): one whose format only added sync tables opens here and goes back to this build's
// format, keeping what it holds; any other is refused by name and kept as it is. Without a device store the file is
// unsealed, so a test can write it as the newer build would.

use std::sync::Arc;

use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_sync::api::error::StateError;
use tablepro_sync::api::ids::{EpochId, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::ShownAs;
use tablepro_sync::api::state::{
    BindingRow, ComparedNameRow, Opened, Row, RowKey, SealedFloorRow, StateFiles, StateIdentity, StateStore, StoreRow,
    Table, TeamJoinRow, TeamScopeRow, VaultRequestRow,
};
use tablepro_sync::state::{OLDEST_READER, SCHEMA_VERSION, SEALED_TEAM_READER};
use uuid::Uuid;

use super::support::{Disk, account, get, icloud, identity, put, table};

fn store_row() -> Row {
    Row::Store(StoreRow {
        store: "connections.json".to_owned(),
        generation: Uuid::from_u128(7),
        sequence: 3,
    })
}

async fn binding(state: &Arc<dyn StateStore>) -> BindingRow {
    let held = match get(state, RowKey::Binding).await {
        Some(Row::Binding(binding)) => Some(binding),
        _ => None,
    };
    held.unwrap()
}

async fn scalar(disk: &Disk, identity: &StateIdentity, statement: &str) -> i64 {
    disk.files.release(identity).await.unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(disk.path(identity));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let value = sqlx::query_scalar(sqlx::AssertSqlSafe(statement.to_owned()))
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    value
}

// The binding's columns with another format: each value is a 1, its length and its bytes, and the format is the
// integer before the file id.
fn with_format(columns: &[u8], format: u32) -> Vec<u8> {
    let held = [
        &[1, 0, 0, 0, 8][..],
        &u64::from(SCHEMA_VERSION).to_be_bytes(),
        &[1, 0, 0, 0, 16],
    ]
    .concat();
    let at = columns
        .windows(held.len())
        .position(|window| window == held.as_slice())
        .unwrap();
    let mut out = columns.to_vec();
    out[at + 5..at + 13].copy_from_slice(&u64::from(format).to_be_bytes());
    out
}

// This build's file, then what a newer build of `format` that named `oldest_reader` writes into it: a migration this
// build lacks, a table of its own with a row in it, and its format in the binding.
async fn newer_file(format: u32, oldest_reader: u32) -> Disk {
    let disk = Disk::new();
    disk.store.set_absent(true);
    let state = disk.open().await;
    put(&state, vec![store_row()]).await;
    drop(state);
    let columns = disk.raw(&identity(), Table::Binding, &RowKey::Binding).await;
    disk.tamper(
        &identity(),
        "UPDATE binding SET columns = ? WHERE key = ?",
        vec![with_format(&columns, format), RowKey::Binding.encoded()],
    )
    .await;
    for statement in [
        "CREATE TABLE zz_later (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID",
        "INSERT INTO zz_later (key, columns) VALUES (x'01', x'02')",
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (20991231000000, 'later', 1, x'00', 0)",
        &format!("PRAGMA user_version = {oldest_reader}"),
    ] {
        disk.tamper(&identity(), statement, Vec::new()).await;
    }
    disk
}

#[tokio::test]
async fn a_newer_format_that_only_added_tables_opens_in_this_format_and_leaves_its_tables() {
    let disk = newer_file(SCHEMA_VERSION + 1, OLDEST_READER).await;

    let state = disk.open().await;
    let opened = binding(&state).await.schema_version;
    let kept = get(&state, RowKey::Store("connections.json".to_owned())).await;
    drop(state);
    let later = scalar(&disk, &identity(), "SELECT count(*) FROM zz_later").await;
    let again = disk.files.open(identity()).await.map(|_| ());

    assert_eq!(opened, SCHEMA_VERSION);
    assert_eq!(kept, Some(store_row()));
    assert_eq!(later, 1);
    assert_eq!(again, Ok(()));
}

#[tokio::test]
async fn a_newer_format_past_this_build_is_refused_by_name_and_kept_as_it_was() {
    let disk = newer_file(SCHEMA_VERSION + 1, SCHEMA_VERSION + 1).await;

    let refused = disk.files.open(identity()).await.err();
    let later = scalar(&disk, &identity(), "SELECT count(*) FROM zz_later").await;
    let reader = scalar(&disk, &identity(), "PRAGMA user_version").await;

    assert_eq!(refused, Some(StateError::NewerFormat));
    assert_eq!(refused.map(|error| error.code()), Some("sync.state.newer_format"));
    assert_eq!(later, 1);
    assert_eq!(reader, i64::from(SCHEMA_VERSION + 1));
}

// A format past this build may change what its tables look like, so its shape is never asked of it.
#[tokio::test]
async fn a_newer_format_past_this_build_with_another_shape_is_refused_by_name() {
    let disk = newer_file(SCHEMA_VERSION + 1, SCHEMA_VERSION + 1).await;
    disk.tamper(
        &identity(),
        "CREATE INDEX zz_later_columns ON zz_later (columns)",
        Vec::new(),
    )
    .await;

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::NewerFormat));
}

// What this build may read holds plain tables only, as its own do.
#[tokio::test]
async fn a_newer_format_this_build_may_read_with_more_than_plain_tables_is_refused() {
    let disk = newer_file(SCHEMA_VERSION + 1, OLDEST_READER).await;
    disk.tamper(
        &identity(),
        "CREATE INDEX zz_later_columns ON zz_later (columns)",
        Vec::new(),
    )
    .await;

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::Integrity));
}

#[tokio::test]
async fn a_newer_build_s_file_that_names_no_oldest_reader_is_refused_by_name() {
    let disk = newer_file(SCHEMA_VERSION + 1, 0).await;

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::NewerFormat));
}

// A table no migration this build or a newer one ran made is a local writer's.
#[tokio::test]
async fn a_table_of_no_newer_build_is_refused() {
    let disk = Disk::new();
    disk.store.set_absent(true);
    drop(disk.open().await);
    disk.tamper(
        &identity(),
        "CREATE TABLE zz_later (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID",
        Vec::new(),
    )
    .await;

    assert_eq!(disk.files.open(identity()).await.err(), Some(StateError::Integrity));
}

fn team() -> ScopeName {
    ScopeName::Team(TeamId(Uuid::from_u128(5)))
}

fn floor(scope: ScopeName, kind: Kind) -> Row {
    Row::SealedFloor(SealedFloorRow {
        key: RecordKey::new(scope, kind, "state"),
        copy: None,
        sent: None,
    })
}

async fn reader_of(disk: &Disk, identity: &StateIdentity) -> i64 {
    scalar(disk, identity, "PRAGMA user_version").await
}

// 0152: every release before sealed team libraries is format 4. It asks who may read a file only when the file lists a
// migration it does not have, and its last is 20261202000000; then it opens one that names a reader of 1 to 4 and
// refuses any other by name. So the file names 4 until there is a pin for that build to lose.
#[tokio::test]
async fn a_build_before_sealed_team_libraries_opens_the_file_until_it_holds_a_team_s_floor() {
    assert_eq!((SCHEMA_VERSION, OLDEST_READER, SEALED_TEAM_READER), (9, 4, 5));
    for held in [
        floor(team(), Kind::LibraryState),
        floor(team(), Kind::LibraryConnection),
    ] {
        let disk = Disk::new();
        let state = disk.open().await;
        put(&state, vec![store_row(), floor(ScopeName::Personal, Kind::Connection)]).await;
        drop(state);
        assert!(scalar(&disk, &identity(), "SELECT max(version) FROM _sqlx_migrations").await > 20_261_202_000_000);
        assert_eq!(reader_of(&disk, &identity()).await, 4);

        let state = disk.open().await;
        let mut dropped = state.begin().await.unwrap();
        dropped.put(held.clone()).await.unwrap();
        drop(dropped);
        drop(state);
        assert_eq!(reader_of(&disk, &identity()).await, 4);

        let state = disk.open().await;
        put(&state, vec![held.clone()]).await;
        drop(state);
        assert_eq!(reader_of(&disk, &identity()).await, 5);

        let state = disk.open().await;
        let mut txn = state.begin().await.unwrap();
        txn.delete(&held.key()).await.unwrap();
        txn.commit().await.unwrap();
        state.purge().await.unwrap();
        drop(state);
        drop(disk.open().await);
        assert_eq!(reader_of(&disk, &identity()).await, 5);
    }
}

#[tokio::test]
async fn an_icloud_file_stays_open_to_the_build_before() {
    let disk = Disk::new();
    let state = disk.open_as(&icloud()).await;
    put(&state, vec![floor(ScopeName::Personal, Kind::Connection)]).await;
    drop(state);
    drop(disk.open_as(&icloud()).await);

    assert_eq!(reader_of(&disk, &icloud()).await, 4);
}

// A build between the two formats named 5 on every open. Nothing says what such a file held, so it stays.
#[tokio::test]
async fn a_file_that_names_a_later_reader_keeps_it() {
    let disk = Disk::new();
    drop(disk.open().await);
    disk.tamper(&identity(), "PRAGMA user_version = 5", Vec::new()).await;
    let state = disk.open().await;
    put(&state, vec![store_row()]).await;
    drop(state);

    assert_eq!(reader_of(&disk, &identity()).await, 5);
}

// Formats 6 to 9 only add `team_scopes`, `team_joins`, `vault_requests` and `compared_names`, so the stable before them opens a file that holds one.
#[tokio::test]
async fn a_table_a_later_format_adds_keeps_the_file_open_to_the_build_before_it() {
    for row in [
        Row::TeamScope(TeamScopeRow {
            scope: team(),
            team: Some(TeamId(Uuid::from_u128(6))),
            name: Some("Finance".to_owned()),
        }),
        Row::TeamJoin(TeamJoinRow {
            team: TeamId(Uuid::from_u128(6)),
            version: tablepro_keys::encoding::Version::FIRST,
            unproven: Vec::new(),
        }),
        Row::VaultRequest(VaultRequestRow {
            vault: TeamId(Uuid::from_u128(6)),
            epoch: EpochId(Uuid::from_u128(3)),
        }),
        Row::ComparedName(ComparedNameRow {
            account: account(),
            shown: ShownAs {
                name: Some("Ana".to_owned()),
                email: None,
            },
        }),
    ] {
        let disk = Disk::new();
        let state = disk.open().await;
        put(&state, vec![row.clone()]).await;
        drop(state);

        assert_eq!(reader_of(&disk, &identity()).await, i64::from(OLDEST_READER));
        let state = disk.open().await;
        assert_eq!(get(&state, row.key()).await, Some(row));
    }
}

#[tokio::test]
async fn a_copy_put_back_names_the_reader_it_was_taken_with() {
    let disk = Disk::new();
    drop(disk.open().await);
    let before = disk.copy(&identity()).await;
    let state = disk.open().await;
    put(&state, vec![floor(team(), Kind::LibraryState)]).await;
    drop(state);
    let after = disk.copy(&identity()).await;

    for (copy, reader, floors) in [(before, 4, 0), (after, 5, 1)] {
        disk.restore(&identity(), &copy).await;
        let state = disk.open().await;
        assert_eq!(table(&state, Table::SealedFloors).await.len(), floors);
        drop(state);
        assert_eq!(reader_of(&disk, &identity()).await, reader);
    }
}

// The reader is outside the MAC, so whatever another build or program wrote there costs the file nothing it holds.
#[tokio::test]
async fn a_file_whose_oldest_reader_was_put_back_keeps_a_team_s_pin_and_names_it_again() {
    let disk = Disk::new();
    let pin = floor(team(), Kind::LibraryState);
    let state = disk.open().await;
    put(&state, vec![pin.clone()]).await;
    drop(state);
    disk.tamper(&identity(), "PRAGMA user_version = 4", Vec::new()).await;

    let state = disk.open().await;
    let opened = state.opened().clone();
    let kept = get(&state, pin.key()).await;
    drop(state);
    let reader = scalar(&disk, &identity(), "PRAGMA user_version").await;

    assert_eq!(opened, Opened::FRESH);
    assert_eq!(kept, Some(pin));
    assert_eq!(reader, i64::from(SEALED_TEAM_READER));
}
