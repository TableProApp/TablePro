// The generator of `schema_8_by_0_93_1.txt`, built by no target here: a file this format wrote, which 0.93.1 (format 4)
// opened, read, wrote to and opened again. It goes in as `#[path = "fixtures/schema_8.rs"] mod schema_8_fixture;` in
// `tests/state_integrity/main.rs`, and runs twice with the same directory in SCHEMA_8:
//
//   cargo test -p tablepro-sync --test state_integrity schema_8_fixture::newer -- --ignored     on format 8
//   cargo test -p tablepro-sync --test state_integrity schema_8_fixture::stable -- --ignored    on the tag v0.93.1,
//                                                                                                without `newer`
//
// The second run writes the fixture there, in the lines `schema_1.rs` writes.

use std::path::PathBuf;

use tablepro_keys::encoding::Version;
use tablepro_keys::keys::Ed25519Public;
use tablepro_keys::trust::PinHow;
use tablepro_sync::api::device_store::DeviceItem;
use tablepro_sync::api::ids::{Cursor, ScopeName};
use tablepro_sync::api::state::{KeyPinRow, Opened, Row, RowKey, ScopeRow, StoreRow};
use tablepro_sync::state::state_name;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::support::{Disk, Items, account, get, identity, put};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("SCHEMA_8").unwrap())
}

fn kept() -> Vec<Row> {
    vec![
        Row::Scope(ScopeRow {
            cursor: Some(Cursor::Service("cursor-1".to_owned())),
            caught_up: true,
            ..ScopeRow::new(ScopeName::Personal)
        }),
        Row::KeyPin(KeyPinRow {
            account: account(),
            ik: Ed25519Public([7; 32]),
            av: Version::new(3).unwrap(),
            how: PinHow::Compared,
            alert: false,
            replaced: Vec::new(),
        }),
    ]
}

fn store_row(sequence: u64) -> Row {
    Row::Store(StoreRow {
        store: "connections.json".to_owned(),
        generation: Uuid::from_u128(7),
        sequence,
    })
}

fn item_lines(disk: &Disk) -> Vec<String> {
    let mut lines: Vec<String> = disk
        .store
        .items()
        .into_iter()
        .map(|(item, value)| match item {
            DeviceItem::StateMacKey { .. } => format!("service item mac_key {}", hex(&value)),
            DeviceItem::AnchorRoot { .. } => format!("service item root {}", hex(&value)),
            DeviceItem::AnchorCheckpoint { checkpoint, part, .. } => {
                format!("service item checkpoint {} {part} {}", hex(&checkpoint), hex(&value))
            }
            other => panic!("a state file wrote {other:?}"),
        })
        .collect();
    lines.sort();
    lines
}

fn items_of(text: &str) -> Items {
    let state = state_name(&identity());
    text.lines()
        .map(|line| {
            let parts: Vec<&str> = line.split(' ').collect();
            match parts[2..] {
                ["mac_key", value] => (DeviceItem::StateMacKey { state: state.clone() }, value),
                ["root", value] => (DeviceItem::AnchorRoot { state: state.clone() }, value),
                ["checkpoint", digest, part, value] => (
                    DeviceItem::AnchorCheckpoint {
                        state: state.clone(),
                        checkpoint: unhex(digest).try_into().unwrap(),
                        part: part.parse().unwrap(),
                    },
                    value,
                ),
                _ => panic!("an item line this does not read: {line}"),
            }
        })
        .map(|(item, value)| (item, Zeroizing::new(unhex(value))))
        .collect()
}

#[tokio::test]
#[ignore = "writes a format 8 file for the old stable"]
async fn newer() {
    use tablepro_keys::encoding::TeamId;
    use tablepro_sync::api::ids::EpochId;
    use tablepro_sync::api::state::{Holder, TeamJoinRow, TeamScopeRow, VaultRequestRow};

    let vault = TeamId(Uuid::from_u128(6));
    let disk = Disk::new();
    let state = disk.open().await;
    let mut rows = kept();
    rows.extend([
        store_row(3),
        Row::TeamScope(TeamScopeRow {
            scope: ScopeName::Team(vault),
            team: Some(TeamId(Uuid::from_u128(5))),
            name: Some("Finance".to_owned()),
        }),
        Row::TeamJoin(TeamJoinRow {
            team: vault,
            version: Version::FIRST,
            unproven: vec![Holder {
                account: account(),
                ik: Ed25519Public([7; 32]),
            }],
        }),
        Row::VaultRequest(VaultRequestRow {
            vault,
            epoch: EpochId(Uuid::from_u128(3)),
        }),
    ]);
    put(&state, rows).await;
    drop(state);
    std::fs::write(dir().join("file.sqlite"), disk.copy(&identity()).await).unwrap();
    std::fs::write(dir().join("items.txt"), item_lines(&disk).join("\n")).unwrap();
}

#[tokio::test]
#[ignore = "opens the format 8 file with the old stable"]
async fn stable() {
    let disk = Disk::new();
    let copy = std::fs::read(dir().join("file.sqlite")).unwrap();
    std::fs::create_dir_all(disk.path(&identity()).parent().unwrap()).unwrap();
    disk.restore(&identity(), &copy).await;
    disk.store
        .set_items(items_of(&std::fs::read_to_string(dir().join("items.txt")).unwrap()));

    for sequence in [3, 4] {
        let state = disk.open().await;
        assert_eq!(state.opened(), &Opened::FRESH);
        for row in kept().into_iter().chain([store_row(sequence)]) {
            assert_eq!(get(&state, row.key()).await, Some(row));
        }
        put(&state, vec![store_row(sequence + 1)]).await;
        assert_eq!(
            get(&state, RowKey::Store("connections.json".to_owned())).await,
            Some(store_row(sequence + 1))
        );
        drop(state);
    }

    disk.files.release(&identity()).await.unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(disk.path(&identity()));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('_sqlx_migrations', 'last_synced') \
         ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut lines = vec!["# Written by format 8, then by tablepro-sync at v0.93.1, through fixtures/schema_8.rs.".to_owned()];
    for table in tables {
        let statement = format!("SELECT key, columns FROM {table} ORDER BY key");
        let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(statement))
            .fetch_all(&pool)
            .await
            .unwrap();
        for (key, columns) in rows {
            lines.push(format!("service row {table} {} {}", hex(&key), hex(&columns)));
        }
    }
    pool.close().await;
    lines.extend(item_lines(&disk));
    std::fs::write(dir().join("schema_8_by_0_93_1.txt"), lines.join("\n") + "\n").unwrap();
}
