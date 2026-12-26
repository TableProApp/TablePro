// The generator of `schema_4.txt`, built by no target here: it compiles against tablepro-sync at 6ba9d9f136, a schema 4
// build. There it went in as `#[path = "fixtures/schema_4.rs"] mod schema_4_fixture;` in
// `tests/state_integrity/main.rs` and ran as
//
//   SCHEMA_4_FIXTURE=<out> cargo test -p tablepro-sync --test state_integrity schema_4_fixture -- --ignored
//
// It writes the same lines `schema_1.rs` does, for a service file and an iCloud file that hold rows of the tables schemas
// 3 and 4 added.

use tablepro_keys::encoding::Version;
use tablepro_records::Kind;
use tablepro_sync::api::device_store::DeviceItem;
use tablepro_sync::api::ids::{ChangeTag, Cursor, EpochId, KindName, RecordKey, ScopeName};
use tablepro_sync::api::state::{
    BaseRow, FloorCopy, LeftBehindRow, MovePhase, MoveRow, Provider, Row, ScopeRow, SealedFloorRow, SealedIdRow,
    SealedMarkRow, SentRecord, StateIdentity, StoreRow, Table, ZoneDeletionRow,
};
use uuid::Uuid;

use super::support::{Disk, icloud, identity, put};

fn version(value: u32) -> Version {
    Version::new(value).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn base(key: RecordKey, tag: ChangeTag) -> Row {
    Row::Base(BaseRow {
        key,
        tag,
        version: None,
        revision: None,
        epoch: None,
        deleted: None,
        fields: Some(serde_json::json!({"name": "Prod"})),
        created_ms: Some(1_700_000_000_000),
    })
}

fn service_commits() -> Vec<Vec<Row>> {
    vec![vec![
        Row::Scope(ScopeRow {
            cursor: Some(Cursor::Service("cursor-1".to_owned())),
            caught_up: true,
            ..ScopeRow::new(ScopeName::Personal)
        }),
        Row::Move(MoveRow {
            from: Some(Provider::ICloud),
            target: Provider::Service,
            phase: MovePhase::Done,
        }),
        Row::SealedFloor(SealedFloorRow {
            key: RecordKey::new(ScopeName::Personal, Kind::Connection, "A"),
            copy: Some(FloorCopy {
                kv: version(2),
                rv: version(7),
                wrote: true,
                deleted: false,
                fields: Some(serde_json::json!({"name": "Prod"})),
            }),
            sent: Some(SentRecord {
                kv: version(2),
                rv: version(8),
                digest: [0x2d; 32],
            }),
        }),
        Row::SealedId(SealedIdRow {
            wire_id: "wire-A".to_owned(),
            kind: KindName::of(Kind::Connection),
            local_id: "A".to_owned(),
            root: version(1),
        }),
        Row::SealedMark(SealedMarkRow {
            scope: ScopeName::Personal,
            epoch: EpochId(Uuid::from_u128(3)),
        }),
    ]]
}

// A file a move to TablePro Sync marked, with a settings copy Start empty left behind.
fn icloud_commits() -> Vec<Vec<Row>> {
    let connection = RecordKey::new(ScopeName::Personal, Kind::Connection, "A");
    vec![vec![
        Row::Scope(ScopeRow {
            cursor: Some(Cursor::CloudKit(vec![0xc1, 0xc2])),
            caught_up: true,
            ..ScopeRow::new(ScopeName::Personal)
        }),
        Row::Store(StoreRow {
            store: "connections.json/connection".to_owned(),
            generation: Uuid::from_u128(9),
            sequence: 4,
        }),
        base(connection, ChangeTag::CloudKit(vec![0x5f; 4])),
        Row::Move(MoveRow {
            from: Some(Provider::ICloud),
            target: Provider::Service,
            phase: MovePhase::Open,
        }),
        Row::LeftBehind(LeftBehindRow {
            key: RecordKey::new(ScopeName::Personal, Kind::MacosSettings, "editor"),
            digest: [0x1e; 32],
        }),
        Row::ZoneDeletion(ZoneDeletionRow {
            key: RecordKey::new(ScopeName::Personal, Kind::Connection, "B"),
        }),
    ]]
}

async fn dump(name: &str, identity: &StateIdentity, commits: Vec<Vec<Row>>) -> Vec<String> {
    let disk = Disk::new();
    let state = disk.open_as(identity).await;
    for rows in commits {
        put(&state, rows).await;
    }
    drop(state);
    disk.files.release(identity).await.unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(disk.path(identity));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let mut lines = Vec::new();
    for table in Table::SYNC.into_iter().chain(Table::KEY) {
        let statement = format!("SELECT key, columns FROM {} ORDER BY key", table.name());
        let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(statement))
            .fetch_all(&pool)
            .await
            .unwrap();
        for (key, columns) in rows {
            lines.push(format!("{name} row {} {} {}", table.name(), hex(&key), hex(&columns)));
        }
    }
    pool.close().await;
    let mut items: Vec<String> = disk
        .store
        .items()
        .into_iter()
        .map(|(item, value)| match item {
            DeviceItem::StateMacKey { .. } => format!("{name} item mac_key {}", hex(&value)),
            DeviceItem::AnchorRoot { .. } => format!("{name} item root {}", hex(&value)),
            DeviceItem::AnchorCheckpoint { checkpoint, part, .. } => {
                format!("{name} item checkpoint {} {part} {}", hex(&checkpoint), hex(&value))
            }
            other => panic!("a state file wrote {other:?}"),
        })
        .collect();
    items.sort();
    lines.extend(items);
    lines
}

#[tokio::test]
#[ignore = "writes the schema 4 fixture from the schema 4 build"]
async fn schema_4_fixture() {
    let mut lines = vec!["# Written by tablepro-sync at 6ba9d9f136 through fixtures/schema_4.rs.".to_owned()];
    lines.extend(dump("service", &identity(), service_commits()).await);
    lines.extend(dump("icloud", &icloud(), icloud_commits()).await);
    let out = std::env::var("SCHEMA_4_FIXTURE").unwrap();
    std::fs::write(out, lines.join("\n") + "\n").unwrap();
}
