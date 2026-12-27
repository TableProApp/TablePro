// What a sign-in to another account leaves of the last one's state file: the rows that pin its encrypted teams, which say
// nothing of an item, or no file at all (0152, On the device).

use serde_json::json;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::state::{
    FloorCopy, KeyEnvelopeRow, Row, ScopeRow, SealedFloorRow, SentRecord, StoreRow, Table,
};
use tablepro_sync::service::keep_team_pins;
use uuid::Uuid;

use super::support::{Disk, identity, put, table};

fn floor(scope: ScopeName, kind: Kind, id: &str) -> SealedFloorRow {
    let version = Version::new(2).unwrap();
    SealedFloorRow {
        key: RecordKey::new(scope, kind, id),
        copy: Some(FloorCopy {
            kv: version,
            rv: version,
            wrote: true,
            deleted: false,
            fields: Some(json!({"name": "Users"})),
        }),
        sent: Some(SentRecord {
            kv: version,
            rv: version,
            digest: [7; 32],
        }),
    }
}

fn other_rows() -> Vec<Row> {
    vec![
        Row::Scope(ScopeRow::new(ScopeName::Personal)),
        Row::Store(StoreRow {
            store: "connections".to_owned(),
            generation: Uuid::from_u128(9),
            sequence: 1,
        }),
        Row::KeyEnvelope(KeyEnvelopeRow {
            scope: ScopeName::Personal,
            record_id: "connection/A/password".to_owned(),
            kv: Version::new(1).unwrap(),
        }),
        Row::SealedFloor(floor(ScopeName::Personal, Kind::Connection, "A")),
    ]
}

#[tokio::test]
async fn only_the_rows_that_pin_a_team_stay_of_an_account_the_device_left() {
    let disk = Disk::new();
    let team = ScopeName::Team(TeamId(Uuid::from_u128(5)));
    let item = floor(team, Kind::LibraryQuery, "Q");
    let marker = SealedFloorRow {
        copy: None,
        ..floor(team, Kind::LibraryState, "state")
    };
    let mut rows = other_rows();
    rows.extend([Row::SealedFloor(item.clone()), Row::SealedFloor(marker.clone())]);
    put(&disk.open().await, rows).await;

    keep_team_pins(&disk.files, identity()).await.unwrap();

    let state = disk.open().await;
    let mut left = table(&state, Table::SealedFloors).await;
    left.sort_by_key(|row| matches!(row, Row::SealedFloor(floor) if floor.copy.is_none()));
    let copy = item.copy.map(|copy| FloorCopy {
        wrote: false,
        fields: None,
        ..copy
    });
    let bare = |key, copy| Row::SealedFloor(SealedFloorRow { key, copy, sent: None });
    assert_eq!(left, vec![bare(item.key, copy), bare(marker.key, None)]);
    for other in Table::SYNC.into_iter().chain(Table::KEY) {
        if !matches!(other, Table::Binding | Table::SealedFloors) {
            assert!(table(&state, other).await.is_empty(), "{}", other.name());
        }
    }
}

#[tokio::test]
async fn the_file_of_an_account_with_no_encrypted_team_goes_whole() {
    let disk = Disk::new();
    put(&disk.open().await, other_rows()).await;

    keep_team_pins(&disk.files, identity()).await.unwrap();

    assert!(!disk.path(&identity()).exists());
}

#[tokio::test]
async fn a_file_that_cannot_be_read_now_is_kept_for_a_later_try() {
    let disk = Disk::new();
    put(&disk.open().await, other_rows()).await;

    disk.store.set_unavailable(true);
    let kept = keep_team_pins(&disk.files, identity()).await;
    disk.store.set_unavailable(false);

    assert!(kept.is_err());
    assert!(disk.path(&identity()).exists());
}
