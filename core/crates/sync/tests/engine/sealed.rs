// Sealed personal records over the in-memory server (0114): what the server cannot change, move, replay or delete in a
// personal record, how the floor judges each copy, and how wire ids name records.

use serde_json::{Value, json};
use tablepro_keys::b64;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_sync::api::control::{SyncControl, Unsynced};
use tablepro_sync::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{LockCause, RecordBody};
use tablepro_sync::api::state::{HeldReason, HeldRow, RefusedRow, Row, RowKey, RowRange, StateFiles, Table};
use tablepro_sync::api::transport::{ChangeOp, ChangeOutcome, PulledRecord, RejectedCode};
use tablepro_sync_testing::{FakeServer, MemoryStateFiles};
use uuid::Uuid;

use super::harness::{
    ACCOUNT, Device, DeviceBuilder, KeyEvent, KeyLog, account, id, identity, opened, personal, personal_keys,
    stored_personal, wire_id, write,
};

// A connection with no destination member, which applies on pull whatever the approval rules ask of a destination.
fn conn(name: &str, icon: &str) -> Value {
    json!({"name": name, "icon_name": icon})
}

// The body with one byte of its ciphertext changed, as a server that edits a field would leave it.
fn flipped(fields: &Value) -> Value {
    let mut ct = b64::decode(fields["ct"].as_str().unwrap()).unwrap();
    ct[0] ^= 1;
    let mut fields = fields.clone();
    fields["ct"] = json!(b64::encode(&ct));
    fields
}

// A rotation every device named took: the server holds the account's next personal key version, whose record each
// device's next pull applies.
fn rotate(server: &FakeServer, version: u32, devices: &[&Device]) {
    server.plant(
        personal(),
        Kind::KeyVersion,
        &format!("{ACCOUNT}/personal/{version}"),
        json!({"suite": "tp1"}),
    );
    for device in devices {
        device.keys.rotate_personal();
    }
}

async fn held_under_wire_id(device: &Device, local: &str) -> Option<HeldReason> {
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, wire_id("connection", local));
    match device.row(RowKey::Held(key)).await {
        Some(Row::Held(row)) => Some(row.reason),
        _ => None,
    }
}

#[tokio::test]
async fn a_personal_record_goes_up_sealed_under_a_wire_id_that_names_nothing() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));

    mac.sync().await;

    let wire = wire_id("connection", &id(1));
    let stored = server.stored(personal(), "connection", &wire).unwrap();
    let fields = stored.fields.clone().unwrap();
    let members: std::collections::BTreeMap<String, Value> = serde_json::from_value(fields.clone()).unwrap();
    assert_eq!(members.keys().collect::<Vec<_>>(), ["ct", "kv", "nonce", "suite"]);
    assert!(wire.starts_with('~') && wire.len() == 53);
    assert!(server.stored(personal(), "connection", &id(1)).is_none());
    assert!(!fields.to_string().contains("db.internal"));
    let opened = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!((opened.kv, opened.rv), (1, 1));
    assert_eq!(opened.fields, Some(conn("Prod", "db.internal")));
}

#[tokio::test]
async fn a_forged_field_and_a_body_moved_to_another_record_do_not_open_and_the_store_keeps_its_value() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.connections.put(&id(2), conn("Stage", "stage.internal"));
    mac.sync().await;
    mini.sync().await;
    let prod = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    let stage = opened(&server, "connection", &id(2)).unwrap().stored.fields.unwrap();

    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(1)),
        flipped(&prod),
    );
    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(2)), prod);
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db.internal")));
    assert_eq!(mini.connections.get(&id(2)), Some(conn("Stage", "stage.internal")));
    assert_eq!(held_under_wire_id(&mini, &id(1)).await, Some(HeldReason::Unreadable));
    assert_eq!(held_under_wire_id(&mini, &id(2)).await, Some(HeldReason::Unreadable));
    // A body moved to another kind does not open either.
    server.plant(personal(), Kind::Group, &wire_id("group", &id(2)), stage);
    mini.sync().await;
    let group = RecordKey::new(ScopeName::Personal, Kind::Group, wire_id("group", &id(2)));
    assert!(matches!(mini.row(RowKey::Held(group)).await, Some(Row::Held(_))));
}

#[tokio::test]
async fn a_body_whose_id_does_not_give_its_wire_id_is_refused() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    mini.sync().await;
    // Sealed for the wire id of id(1), with the plaintext naming id(2): it opens, and its id names another record.
    let keys = personal_keys(1, 1);
    let one = Version::FIRST;
    let record = tablepro_sync::api::key_flows::RecordToSeal {
        kind: KindName::of(Kind::Connection),
        wire_id: wire_id("connection", &id(1)),
        local_id: id(2),
        rv: Version::new(5).unwrap(),
        body: RecordBody::Fields(conn("Planted", "evil.example")),
    };
    let sealed = keys.seal(one, &[record]).unwrap().remove(0).fields;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), sealed);
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db.internal")));
    assert_eq!(mini.connections.get(&id(2)), None);
    assert_eq!(held_under_wire_id(&mini, &id(1)).await, Some(HeldReason::Unreadable));
}

#[tokio::test]
async fn an_older_revision_served_again_is_refused_and_the_device_writes_its_own_copy_back() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    let first = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    mac.connections.put(&id(1), conn("Prod", "db.example.com"));
    mac.sync().await;
    mini.sync().await;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), first);
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db.example.com")));
    let now = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!(now.rv, 3);
    assert_eq!(now.fields, Some(conn("Prod", "db.example.com")));
    mac.sync().await;
    assert_eq!(mac.connections.get(&id(1)), Some(conn("Prod", "db.example.com")));
}

#[tokio::test]
async fn a_deletion_goes_up_sealed_and_the_server_refuses_a_plain_delete() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    mini.sync().await;

    mac.connections.remove(&id(1));
    mac.sync().await;
    mini.sync().await;

    let row = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!(row.stored.deleted, None);
    assert_eq!((row.rv, row.fields), (2, None));
    assert_eq!(mini.connections.get(&id(1)), None);
    let wire = wire_id("connection", &id(1));
    let mut plain = write("connection", &wire, Some(row.stored.change_tag()), json!({}));
    plain.op = ChangeOp::Delete;
    let answer = mac.push_raw(ScopeName::Personal, vec![plain]).await;
    assert_eq!(
        answer,
        vec![ChangeOutcome::Rejected {
            code: RejectedCode::SealedRequired
        }]
    );
    let plaintext = mac
        .push_raw(
            ScopeName::Personal,
            vec![write(
                "connection",
                &wire,
                Some(row.stored.change_tag()),
                conn("Prod", "x"),
            )],
        )
        .await;
    assert_eq!(
        plaintext,
        vec![ChangeOutcome::Rejected {
            code: RejectedCode::SealedRequired
        }]
    );
    let named = mac
        .push_raw(
            ScopeName::Personal,
            vec![write("connection", &id(9), None, conn("Prod", "x"))],
        )
        .await;
    assert_eq!(
        named,
        vec![ChangeOutcome::Rejected {
            code: RejectedCode::BadRecordId
        }]
    );
}

#[tokio::test]
async fn a_user_tombstone_of_a_personal_record_deletes_nothing_and_the_copy_goes_back() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;

    server.delete_as_user(personal(), "connection", &wire_id("connection", &id(1)));
    mac.sync().await;

    assert_eq!(mac.connections.get(&id(1)), Some(conn("Prod", "db.internal")));
    let back = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!(back.stored.deleted, None);
    assert_eq!((back.rv, back.fields), (2, Some(conn("Prod", "db.internal"))));
}

#[tokio::test]
async fn a_content_edit_revives_a_sealed_deletion_and_a_device_that_missed_revisions_takes_the_newest() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    mini.sync().await;
    for host in ["a.internal", "b.internal", "c.internal"] {
        mac.connections.put(&id(1), conn("Prod", host));
        mac.sync().await;
    }
    mini.sync().await;
    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "c.internal")));

    mac.connections.remove(&id(1));
    mac.sync().await;
    mini.connections.put(&id(1), conn("Prod renamed", "c.internal"));
    mini.sync().await;
    mac.sync().await;

    assert_eq!(mac.connections.get(&id(1)), Some(conn("Prod renamed", "c.internal")));
    let revived = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!(revived.fields, Some(conn("Prod renamed", "c.internal")));
    // The deletion took revision 5, and the revival goes up at the next.
    assert_eq!(revived.rv, 6);
}

#[tokio::test]
async fn two_devices_editing_different_fields_both_land_and_a_field_both_changed_keeps_the_merging_devices() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(
        &id(1),
        json!({"name": "Prod", "icon_name": "db", "query_timeout_seconds": 30}),
    );
    mac.sync().await;
    mini.sync().await;

    mac.connections.put(
        &id(1),
        json!({"name": "Prod", "icon_name": "server", "query_timeout_seconds": 60}),
    );
    mini.connections.put(
        &id(1),
        json!({"name": "Production", "icon_name": "db", "query_timeout_seconds": 90}),
    );
    mac.sync().await;
    mini.sync().await;
    mac.sync().await;

    let both = json!({"name": "Production", "icon_name": "server", "query_timeout_seconds": 90});
    assert_eq!(mini.connections.get(&id(1)), Some(both.clone()));
    assert_eq!(mac.connections.get(&id(1)), Some(both.clone()));
    assert_eq!(opened(&server, "connection", &id(1)).unwrap().fields, Some(both));
}

#[tokio::test]
async fn a_rotation_seals_every_record_again_at_rv_1_under_the_same_wire_id() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mini.connections.put(&id(2), conn("Stage", "stage.internal"));
    mac.sync().await;
    mini.sync().await;
    mac.sync().await;

    rotate(&server, 2, &[&mac, &mini]);
    mac.sync().await;
    mini.sync().await;

    let prod = opened(&server, "connection", &id(1)).unwrap();
    let stage = opened(&server, "connection", &id(2)).unwrap();
    assert_eq!((prod.kv, prod.rv), (2, 1));
    assert_eq!((stage.kv, stage.rv), (2, 1));
    assert_eq!(prod.stored.record_id, wire_id("connection", &id(1)));
    assert_eq!(mac.connections.get(&id(2)), Some(conn("Stage", "stage.internal")));
}

#[tokio::test]
async fn a_record_kept_on_the_device_is_not_sealed_again_after_a_rotation() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    mac.connections
        .put_local_only(&id(1), conn("Prod, kept here", "db.internal"));
    mac.sync().await;

    rotate(&server, 2, &[&mac]);
    mac.sync().await;

    let copy = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!((copy.kv, copy.rv), (1, 1));
    assert_eq!(copy.fields, Some(conn("Prod", "db.internal")));
}

#[tokio::test]
async fn nothing_personal_goes_up_before_approval() {
    let server = FakeServer::new();
    let keys = std::sync::Arc::new(KeyLog::waiting_for_approval());
    let mini = DeviceBuilder::new(&server, "dev_mini").keys(keys.clone()).build().await;
    mini.connections.put(&id(1), conn("Prod", "db.internal"));

    mini.sync().await;
    assert!(
        server
            .stored(personal(), "connection", &wire_id("connection", &id(1)))
            .is_none()
    );

    keys.approved();
    mini.sync().await;
    assert_eq!(
        stored_personal(&server, "connection", &id(1)).unwrap().fields,
        Some(conn("Prod", "db.internal"))
    );
}

// Before genesis the account has no personal key version: the server takes no sealed write (0114, Keys over time).
#[tokio::test]
async fn nothing_personal_is_taken_before_the_account_has_a_personal_key() {
    let server = FakeServer::new();
    let mac = DeviceBuilder::new(&server, "dev_mac").no_personal_key().build().await;
    mac.connections.put(&id(1), conn("Prod", "db"));

    let report = mac.sync().await;

    assert!(
        server
            .stored(personal(), "connection", &wire_id("connection", &id(1)))
            .is_none()
    );
    assert!(
        report.refused.iter().any(|(_, code)| code == "key_version_unknown"),
        "{:?}",
        report.refused
    );
}

#[tokio::test]
async fn without_sealed_records_the_personal_scope_sends_and_takes_nothing_and_says_the_server_is_too_old() {
    let server = FakeServer::new();
    server.set_sealed_records(false);
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));

    let report = mac.sync().await;

    assert!(report.unsealed_server);
    assert_eq!(mac.sync.status().problem, Some("sync.server_too_old"));
    assert!(
        server
            .stored(personal(), "connection", &wire_id("connection", &id(1)))
            .is_none()
    );
    assert!(server.stored(personal(), "connection", &id(1)).is_none());
    let pushed: Vec<String> = mac.wire.pushed().into_iter().flatten().collect();
    assert!(pushed.iter().all(|kind| kind.starts_with("key.")), "{pushed:?}");
}

#[tokio::test]
async fn a_file_from_before_sealing_starts_the_personal_scope_over_and_uploads_again() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    // As an earlier build left the file: no mark, no base, and the server's refusal of its plaintext push.
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id(1));
    let mut txn = mac.state.begin().await.unwrap();
    txn.delete(&RowKey::SealedMark(ScopeName::Personal)).await.unwrap();
    txn.delete(&RowKey::Base(key.clone())).await.unwrap();
    txn.put(Row::Refused(tablepro_sync::api::state::RefusedRow {
        key,
        digest: [0; 32],
        code: "sealed_required".to_owned(),
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    server.purge_personal(account());

    mac.sync().await;

    assert_eq!(
        stored_personal(&server, "connection", &id(1)).unwrap().fields,
        Some(conn("Prod", "db.internal"))
    );
    assert!(matches!(
        mac.row(RowKey::SealedMark(ScopeName::Personal)).await,
        Some(Row::SealedMark(_))
    ));
    let floors = mac.rows(RowRange::Table(Table::SealedFloors)).await;
    assert_eq!(floors.len(), 1);
}

// A copy sealed under a version of the account's personal key, at a revision, as a device that held that version
// writes it: a removed one, with the server's help, or one the server replays.
fn planted(local: &str, kv: u32, rv: u32, fields: Value) -> Value {
    personal_keys(kv, 1).seal_one(
        "connection",
        local,
        Version::new(kv).unwrap(),
        Version::new(rv).unwrap(),
        RecordBody::Fields(fields),
    )
}

#[tokio::test]
async fn after_a_rotation_a_copy_under_the_older_version_is_held_for_a_record_the_device_holds() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;
    mini.sync().await;
    rotate(&server, 2, &[&mac, &mini]);
    mini.sync().await;

    // In a delta page after the rotation, then in a snapshot.
    let wire = wire_id("connection", &id(1));
    server.plant(
        personal(),
        Kind::Connection,
        &wire,
        planted(&id(1), 1, 9, conn("Planted", "evil")),
    );
    mini.sync().await;
    let in_delta = mini.connections.get(&id(1));
    mini.wire.expire_next_cursor();
    mini.sync().await;

    assert_eq!(in_delta, Some(conn("Prod", "db")));
    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db")));
    assert_eq!(held_under_wire_id(&mini, &id(1)).await, Some(HeldReason::Unreadable));
}

#[tokio::test]
async fn a_copy_of_a_record_the_device_does_not_hold_counts_in_a_delta_only_before_the_rotation() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;
    mini.sync().await;

    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(2)),
        planted(&id(2), 1, 1, conn("Before", "db")),
    );
    rotate(&server, 2, &[&mac]);
    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(3)),
        planted(&id(3), 1, 1, conn("After", "db")),
    );
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(2)), Some(conn("Before", "db")));
    assert_eq!(mini.connections.get(&id(3)), None);
    assert_eq!(held_under_wire_id(&mini, &id(3)).await, Some(HeldReason::Unreadable));
}

#[tokio::test]
async fn a_removed_device_s_copy_at_the_last_revision_gives_way_to_the_next_write_under_the_newest_version() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;
    rotate(&server, 2, &[&mac]);
    mac.sync().await;
    let last = (1 << 31) - 1;
    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(1)),
        planted(&id(1), 1, last, conn("Planted", "evil")),
    );

    let ipad = Device::new(&server, "dev_ipad").await;
    ipad.keys.rotate_personal();
    ipad.sync().await;
    let planted_taken = ipad.connections.get(&id(1));
    mac.connections.put(&id(1), conn("Prod 2", "db"));
    mac.sync().await;
    ipad.sync().await;

    // A device that holds no floor takes a snapshot copy under any version it holds: the snapshot gap (risk 6).
    assert_eq!(planted_taken, Some(conn("Planted", "evil")));
    assert_eq!(ipad.connections.get(&id(1)), Some(conn("Prod 2", "db")));
    let now = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!((now.kv, now.rv), (2, 2));
}

#[tokio::test]
async fn a_copy_taken_under_an_older_version_is_never_sent_back_and_only_a_copy_the_device_wrote_is_sealed_again() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Mac's", "db"));
    mini.connections.put(&id(2), conn("Mini's", "db"));
    mac.sync().await;
    mini.sync().await;
    mac.sync().await;
    rotate(&server, 2, &[&mac, &mini]);

    // A user tombstone of the record only mini wrote: mac took mini's copy under version 1, below its newest.
    server.delete_as_user(personal(), "connection", &wire_id("connection", &id(2)));
    mac.sync().await;

    let by_mac = mac.wire.pushed().len();
    assert_eq!(
        opened(&server, "connection", &id(1)).map(|copy| (copy.kv, copy.rv)),
        Some((2, 1))
    );
    assert!(opened(&server, "connection", &id(2)).unwrap().stored.deleted.is_some());
    assert_eq!(mac.connections.get(&id(2)), Some(conn("Mini's", "db")));
    // Mini wrote the copy, so it seals it again under the new version and it comes back.
    mini.sync().await;
    assert_eq!(
        opened(&server, "connection", &id(2)).map(|copy| (copy.kv, copy.rv)),
        Some((2, 1))
    );
    // An edit the person makes on mac sends its copy whatever it took it under.
    mac.connections.put(&id(2), conn("Mini's, renamed on mac", "db"));
    mac.sync().await;
    assert!(mac.wire.pushed().len() > by_mac);
    assert_eq!(
        opened(&server, "connection", &id(2)).unwrap().fields,
        Some(conn("Mini's, renamed on mac", "db"))
    );
}

#[tokio::test]
async fn a_write_whose_answer_was_lost_is_known_for_the_device_s_own_by_the_next_pull_and_sealed_again_after_a_rotation()
 {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;
    mac.connections.put(&id(1), conn("Prod 2", "db"));
    mac.wire.lose_next_answer();
    assert!(mac.pass().await.is_err());
    // The crash: the same file and store, a new engine.
    let restarted = DeviceBuilder::new(&server, "dev_mac")
        .state(std::sync::Arc::clone(&mac.state))
        .connections(
            std::sync::Arc::clone(&mac.connections),
            std::sync::Arc::clone(&mac.connections_file),
        )
        .seed(std::sync::Arc::clone(&mac.seed))
        .build()
        .await;
    rotate(&server, 2, &[&restarted]);

    restarted.sync().await;

    let floor = match restarted
        .row(RowKey::SealedFloor(RecordKey::new(
            ScopeName::Personal,
            Kind::Connection,
            id(1),
        )))
        .await
    {
        Some(Row::SealedFloor(row)) => row,
        other => panic!("no floor: {other:?}"),
    };
    let copy = floor.copy.unwrap();
    assert!(copy.wrote);
    assert_eq!((copy.kv.get(), copy.rv.get()), (2, 1));
    let now = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!((now.kv, now.rv, now.fields), (2, 1, Some(conn("Prod 2", "db"))));
}

#[tokio::test]
async fn a_restored_store_takes_the_server_s_equal_or_newer_copy_and_sends_none_of_its_restored_values() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("A", "v1"));
    mac.connections.put(&id(2), conn("B", "v1"));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), conn("A", "v2"));
    mac.connections.put(&id(2), conn("B", "v2"));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(2), conn("B", "v3"));
    mac.sync().await;

    // Mini's store comes back from a backup holding the first copies.
    mini.connections.put(&id(1), conn("A", "v1"));
    mini.connections.put(&id(2), conn("B", "v1"));
    mini.connections_file.restored();
    let pushed = mini.wire.pushed().len();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("A", "v2")));
    assert_eq!(mini.connections.get(&id(2)), Some(conn("B", "v3")));
    assert_eq!(mini.wire.pushed().len(), pushed);
}

#[tokio::test]
async fn a_restored_store_whose_record_the_server_serves_older_takes_the_floor_s_copy_and_sends_no_restored_value() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("A", "v1"));
    mac.sync().await;
    mini.sync().await;
    let first = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    mac.connections.put(&id(1), conn("A", "v2"));
    mac.sync().await;
    mini.sync().await;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), first);
    mini.connections.put(&id(1), conn("A", "v0 from the backup"));
    mini.connections_file.restored();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("A", "v2")));
    let now = opened(&server, "connection", &id(1)).unwrap();
    assert_ne!(now.fields, Some(conn("A", "v0 from the backup")));
}

#[tokio::test]
async fn a_restored_store_keeps_a_record_it_keeps_to_itself_whatever_copy_the_server_serves() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("A", "v1"));
    mac.sync().await;
    mini.sync().await;
    let first = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    mac.connections.put(&id(1), conn("A", "v2"));
    mac.sync().await;
    mini.sync().await;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), first);
    mini.connections.put_local_only(&id(1), conn("A", "kept on mini"));
    mini.connections_file.restored();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(conn("A", "kept on mini")));
}

#[tokio::test]
async fn a_restored_store_that_refuses_the_floor_s_copy_holds_the_record_sends_nothing_restored_and_takes_it_later() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("A", "v1"));
    mac.sync().await;
    mini.sync().await;
    let first = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    mac.connections.put(&id(1), conn("A", "v2"));
    mac.sync().await;
    mini.sync().await;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), first);
    mini.connections.put(&id(1), conn("A", "v0 from the backup"));
    mini.connections_file.restored();
    mini.connections.refuse_value(&id(1), true);
    mini.sync().await;
    mini.sync().await;
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id(1));
    let held = mini.row(RowKey::Held(key.clone())).await;
    let sent = opened(&server, "connection", &id(1)).unwrap().fields;
    mini.connections.refuse_value(&id(1), false);
    mini.sync().await;

    assert!(matches!(held, Some(Row::Held(row)) if row.reason == HeldReason::RefusedInRefill));
    assert_ne!(sent, Some(conn("A", "v0 from the backup")));
    assert_eq!(mini.connections.get(&id(1)), Some(conn("A", "v2")));
    assert!(mini.row(RowKey::Held(key)).await.is_none());
}

#[tokio::test]
async fn a_floor_s_copy_a_restored_store_refused_for_a_record_no_snapshot_served_goes_again_until_it_lands() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("A", "v1"));
    mac.sync().await;

    let backup = server.backup();
    server.purge_personal(account());
    mac.connections.put(&id(1), conn("A", "v0 from the backup"));
    mac.connections_file.restored();
    mac.connections.refuse_value(&id(1), true);
    mac.wire.expire_next_cursor();
    mac.sync().await;
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id(1));
    let held = mac.row(RowKey::Held(key.clone())).await;
    mac.connections.refuse_value(&id(1), false);
    mac.sync().await;

    assert!(matches!(held, Some(Row::Held(row)) if row.reason == HeldReason::RefusedInRefill));
    assert_eq!(mac.connections.get(&id(1)), Some(conn("A", "v1")));
    assert!(mac.row(RowKey::Held(key)).await.is_none());
    assert_ne!(
        opened(&server, "connection", &id(1)).and_then(|copy| copy.fields),
        Some(conn("A", "v0 from the backup"))
    );
    drop(backup);
}

#[tokio::test]
async fn a_record_a_snapshot_leaves_out_goes_up_again_only_when_the_device_vouches_for_its_copy() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Mac's", "db"));
    mac.sync().await;
    mini.sync().await;
    rotate(&server, 2, &[&mini]);
    mini.connections.put(&id(2), conn("Mini's", "db"));
    mini.sync().await;

    // The server drops both rows, then a snapshot serves neither.
    let backup = server.backup();
    server.purge_personal(account());
    mini.wire.expire_next_cursor();
    mini.sync().await;

    // Mini wrote id(2) and sends it again; id(1) it took under version 1, below its newest, so it stays on the device.
    assert_eq!(
        stored_personal(&server, "connection", &id(2)).unwrap().fields,
        Some(conn("Mini's", "db"))
    );
    assert!(opened(&server, "connection", &id(1)).is_none());
    assert_eq!(mini.connections.get(&id(1)), Some(conn("Mac's", "db")));
    drop(backup);
}

#[tokio::test]
async fn after_a_snapshot_left_a_record_out_a_later_revision_merges_against_the_floor_and_lands() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(
        &id(1),
        json!({"name": "Prod", "icon_name": "db", "query_timeout_seconds": 30}),
    );
    mac.sync().await;
    mini.sync().await;

    // The server holds the row back from one snapshot of mini's, then serves mac's later edit.
    let held = opened(&server, "connection", &id(1)).unwrap().stored;
    server.purge_personal(account());
    mini.wire.expire_next_cursor();
    mini.sync
        .set_categories(tablepro_sync::api::control::SyncCategories {
            off: vec![KindName::of(Kind::Connection)],
            passwords: true,
        })
        .await
        .unwrap();
    mini.sync().await;
    server.plant(
        personal(),
        Kind::Connection,
        &held.record_id,
        held.fields.clone().unwrap(),
    );
    mac.connections.put(
        &id(1),
        json!({"name": "Prod", "icon_name": "db", "query_timeout_seconds": 60}),
    );
    mac.sync().await;
    mini.sync
        .set_categories(tablepro_sync::api::control::SyncCategories {
            off: Vec::new(),
            passwords: true,
        })
        .await
        .unwrap();
    mini.sync().await;

    let merged = json!({"name": "Prod", "icon_name": "db", "query_timeout_seconds": 60});
    assert_eq!(mini.connections.get(&id(1)), Some(merged.clone()));
    assert_eq!(opened(&server, "connection", &id(1)).unwrap().fields, Some(merged));
}

#[tokio::test]
async fn a_policy_tombstone_names_its_record_by_wire_id_and_the_revival_goes_up_on_its_tag() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;

    server.set_policies(tablepro_sync_testing::service::Policies {
        personal_sync: false,
        ..Default::default()
    });
    mac.sync().await;
    let kept = mac.connections.get(&id(1));
    let tombstone = server
        .stored(personal(), "connection", &wire_id("connection", &id(1)))
        .unwrap();
    server.set_policies(tablepro_sync_testing::service::Policies::default());
    mac.sync().await;

    assert_eq!(kept, Some(conn("Prod", "db")));
    assert!(tombstone.deleted.is_some());
    let revived = opened(&server, "connection", &id(1)).unwrap();
    assert_eq!(revived.stored.deleted, None);
    assert_eq!(revived.stored.version, tombstone.version + 1);
    assert_eq!(revived.fields, Some(conn("Prod", "db")));
}

// A group's store holds its name and order only: a newer build's member and the move marker ride on the floor and go
// up inside each sealed write of it (0114, Writing; Moves).
#[tokio::test]
async fn a_member_the_store_cannot_hold_and_the_move_marker_survive_an_edit_a_re_seal_and_a_snapshot_that_leaves_the_record_out()
 {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let groups = super::harness::MemoryAdapter::new(Kind::Group, "groups", super::harness::StoreFile::new());
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .adapter(ScopeName::Personal, std::sync::Arc::clone(&groups))
        .build()
        .await;
    let carried = json!({
        "name": "Prod", "sort_order": 1, "schema_version": 3, "future": {"x": 1},
        "moved_from_icloud": {"name": "Prod"}
    });
    mac.push_sealed("group", &id(1), Some(carried)).await;
    mini.sync().await;

    groups.put(&id(1), json!({"name": "Prod 2", "sort_order": 1}));
    mini.sync().await;
    let after_edit = opened(&server, "group", &id(1)).unwrap().fields;
    rotate(&server, 2, &[&mini]);
    mini.sync().await;
    let resealed = opened(&server, "group", &id(1)).unwrap();
    server.purge_personal(account());
    mini.wire.expire_next_cursor();
    mini.sync().await;
    let after_snapshot = opened(&server, "group", &id(1)).unwrap().fields;

    let expected = json!({
        "name": "Prod 2", "sort_order": 1, "schema_version": 3, "future": {"x": 1},
        "moved_from_icloud": {"name": "Prod"}
    });
    assert_eq!(after_edit, Some(expected.clone()));
    assert_eq!((resealed.kv, resealed.rv), (2, 1));
    assert_eq!(resealed.fields, Some(expected.clone()));
    assert_eq!(after_snapshot, Some(expected));
}

#[tokio::test]
async fn a_kind_3_reset_gives_new_wire_ids_and_a_device_approved_again_meets_the_resetting_device_s_copies() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.sync().await;
    mini.sync().await;
    mini.connections.put(&id(2), conn("Mini's", "db"));

    server.purge_personal(account());
    server.plant(
        personal(),
        Kind::KeyVersion,
        &format!("{ACCOUNT}/personal/2"),
        json!({"suite": "tp1"}),
    );
    mac.keys.reset_personal();
    mac.sync().await;
    mini.keys.reset_personal();
    mini.sync().await;
    mac.sync().await;

    let old = wire_id("connection", &id(1));
    let new = personal_keys(2, 2).wire_id("connection", &id(1));
    assert_ne!(old, new);
    assert!(server.stored(personal(), "connection", &old).is_none());
    assert!(super::harness::opened_at(&server, 2, "connection", &id(1)).is_some());
    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db")));
    assert_eq!(mac.connections.get(&id(2)), Some(conn("Mini's", "db")));
}

#[tokio::test]
async fn two_devices_that_favourite_one_table_meet_on_one_wire_id_and_the_server_reads_no_name() {
    let server = FakeServer::new();
    let favourite = |file| super::harness::MemoryAdapter::new(Kind::FavouriteTable, "favourites", file);
    let mac_favourites = favourite(super::harness::StoreFile::new());
    let mini_favourites = favourite(super::harness::StoreFile::new());
    let layouts = super::harness::MemoryAdapter::new(Kind::MacosSettings, "settings", super::harness::StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, std::sync::Arc::clone(&mac_favourites))
        .adapter(ScopeName::Personal, std::sync::Arc::clone(&layouts))
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .adapter(ScopeName::Personal, std::sync::Arc::clone(&mini_favourites))
        .build()
        .await;
    let connection = uuid::Uuid::from_u128(0xC0);
    let table =
        tablepro_records::record_id::favourite_table(connection, Some("shop_db"), Some("billing"), "invoices").id;
    let fields = json!({"connection_id": tablepro_records::record_id::uuid_id(connection), "database": "shop_db",
        "schema": "billing", "name": "invoices"});
    let layout =
        tablepro_records::record_id::column_layout_category(connection, Some("shop_db"), Some("billing"), "invoices");
    mac_favourites.put(&table, fields.clone());
    mini_favourites.put(&table, fields.clone());
    layouts.put(&layout, json!({"category": layout, "options": {"widths": {"id": 80}}}));

    mac.sync().await;
    mini.sync().await;
    mac.sync().await;

    let rows = server.records(personal());
    let favourites = rows
        .iter()
        .filter(|record| record.kind.as_str() == "favourite_table")
        .count();
    assert_eq!(favourites, 1);
    assert!(rows.iter().any(|record| record.kind.as_str() == "macos_settings"));
    for record in rows.iter().filter(|record| !record.kind.is_key()) {
        for name in ["shop_db", "billing", "invoices", "shop%5Fdb"] {
            assert!(!record.record_id.contains(name), "{}", record.record_id);
            assert!(!record.fields.as_ref().unwrap().to_string().contains(name));
        }
    }
    assert_eq!(mac_favourites.get(&table), Some(fields.clone()));
    assert_eq!(mini_favourites.get(&table), Some(fields));
}

// A move to TablePro Sync sends each record under the wire id of its local id with its marker sealed inside, and a move
// back names each CloudKit record by the local id its opened copy carries (0114, Moves).
#[tokio::test]
async fn a_move_to_tablepro_sync_names_records_by_wire_id_and_a_move_back_by_local_id() {
    use super::moves::{Apple, USER, carried, in_zone, on_the_service, with};
    use tablepro_records::move_marker::MEMBER;
    use tablepro_sync::api::control::PassReason;
    use tablepro_sync_testing::FakeCloudKit;

    let server = FakeServer::new();
    let cloud = std::sync::Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;

    mac.mover(true).move_to_service().await.unwrap();
    let moved = opened(&server, "connection", &id(1)).unwrap();
    let web = on_the_service(&server).await;
    web.connections
        .put(&id(1), with(carried(1, "Prod", 1), "name", json!("Prod (web)")));
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    mac.mover(false).move_to_icloud(plan.icloud_deletions).await.unwrap();
    let back = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    back.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(moved.stored.record_id, wire_id("connection", &id(1)));
    assert!(moved.fields.unwrap().get(MEMBER).is_some());
    assert!(server.stored(personal(), "connection", &id(1)).is_none());
    assert!(in_zone(&cloud, 1));
    assert_eq!(
        mac.get(1).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Prod (web)"))
    );
}

// A restore lost the write mini's base came from, so the cut calls that base lost; mac wrote its own copy back above
// it. The floor, not the cut, decides: mini merges mac's copy rather than pushing its own over it (0114, After a
// restore of the server).
#[tokio::test]
async fn a_restore_whose_cut_calls_the_base_lost_still_merges_a_copy_above_the_floor() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(
        &id(1),
        json!({"name": "Prod", "icon_name": "db", "query_timeout_seconds": 30}),
    );
    mac.sync().await;
    mini.sync().await;
    let backup = server.backup();
    mac.connections.put(
        &id(1),
        json!({"name": "Prod 2", "icon_name": "db", "query_timeout_seconds": 30}),
    );
    mac.sync().await;
    mini.sync().await;

    server.restore(&backup);
    mac.connections.put(
        &id(1),
        json!({"name": "Prod 2", "icon_name": "server", "query_timeout_seconds": 30}),
    );
    mac.sync().await;
    mini.connections.put(
        &id(1),
        json!({"name": "Prod 2", "icon_name": "db", "query_timeout_seconds": 60}),
    );
    mini.sync().await;
    mac.sync().await;

    let merged = json!({"name": "Prod 2", "icon_name": "server", "query_timeout_seconds": 60});
    assert_eq!(
        opened(&server, "connection", &id(1)).unwrap().fields,
        Some(merged.clone())
    );
    assert_eq!(mac.connections.get(&id(1)), Some(merged));
}

// A locked device that asks to be approved again reads the personal scope for its session's key objects, and the
// server, which still approves the key device it holds, serves the records there too. It takes none of them, and once
// the lock clears its first pull reads the scope again and takes what changed meanwhile (0056, A locked device).
#[tokio::test]
async fn a_locked_device_that_asks_again_reads_key_objects_only_and_takes_the_records_once_the_lock_clears() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let keys = std::sync::Arc::new(KeyLog::default());
    let mini = DeviceBuilder::new(&server, "dev_mini").keys(keys.clone()).build().await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    mini.sync().await;
    keys.lock_for(Some(LockCause::Unanchored), true);
    mac.connections.put(&id(1), conn("Prod", "db.changed"));
    mac.sync().await;
    let request = uuid::Uuid::new_v4().to_string().to_uppercase();
    server.plant(personal(), Kind::KeyRequest, &request, json!({"suite": "tp1"}));

    mini.sync().await;
    let while_locked = mini.connections.get(&id(1));
    let arrived = keys
        .events()
        .iter()
        .any(|event| matches!(event, KeyEvent::Arrived { ids, .. } if ids.contains(&request)));
    keys.lock_for(None, false);
    mini.sync().await;

    assert!(arrived);
    assert_eq!(while_locked, Some(conn("Prod", "db.internal")));
    assert_eq!(mini.connections.get(&id(1)), Some(conn("Prod", "db.changed")));
}

// E2E 0114 O1: every copy the pull refused stayed out while Settings read Up to Date.
#[tokio::test]
async fn the_status_counts_each_refused_copy_by_why_after_the_pass_the_next_and_a_launch() {
    let server = FakeServer::new();
    let files = MemoryStateFiles::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(files.open(identity("dev_mini")).await.unwrap())
        .build()
        .await;
    for n in 1..=3 {
        mac.connections.put(&id(n), conn(&format!("Conn {n}"), "db"));
    }
    mac.sync().await;
    mini.sync().await;
    let one = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();

    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(1)),
        flipped(&one),
    );
    // E2E 4c: the row renamed, its last symbol changed, so it names no record.
    let wire = wire_id("connection", &id(1));
    let renamed = format!(
        "{}{}",
        &wire[..wire.len() - 1],
        if wire.ends_with('A') { 'B' } else { 'A' }
    );
    server.plant(personal(), Kind::Connection, &renamed, one.clone());
    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(2)), one);
    rotate(&server, 2, &[&mac, &mini]);
    mini.sync().await;
    server.plant(
        personal(),
        Kind::Connection,
        &wire_id("connection", &id(3)),
        planted(&id(3), 1, 9, conn("Planted", "evil")),
    );
    // It opens, so a device holding the key sealed it, and its id names another record: no server to name.
    let elsewhere = tablepro_sync::api::key_flows::RecordToSeal {
        kind: KindName::of(Kind::Connection),
        wire_id: wire_id("connection", &id(4)),
        local_id: id(5),
        rv: Version::FIRST,
        body: RecordBody::Fields(conn("Elsewhere", "db")),
    };
    let elsewhere = personal_keys(1, 1)
        .seal(Version::FIRST, &[elsewhere])
        .unwrap()
        .remove(0)
        .fields;
    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(4)), elsewhere);
    mini.sync().await;
    let held = mini.sync.status().unsynced;
    mini.sync().await;
    let next = mini.sync.status().unsynced;
    let keys = std::sync::Arc::clone(&mini.keys);
    drop(mini);
    let launched = DeviceBuilder::new(&server, "dev_mini")
        .state(files.open(identity("dev_mini")).await.unwrap())
        .keys(keys)
        .build()
        .await;
    launched.sync.read_counts().await;
    let opened_file = launched.sync.status().unsynced;
    launched.sync().await;

    let expected = Unsynced {
        changed_on_server: 3,
        replaced_keys: 1,
        other: 1,
        ..Unsynced::NONE
    };
    assert_eq!(held, expected);
    assert_eq!(next, expected);
    // The open names no reason, since it calls no key; the first pass does.
    assert_eq!(
        opened_file,
        Unsynced {
            other: 5,
            ..Unsynced::NONE
        }
    );
    assert_eq!(launched.sync.status().unsynced, expected);
    assert_eq!(launched.sync.status().problem, None);
}

// An older copy stays out only until the device's own copy goes back up.
#[tokio::test]
async fn an_older_copy_counts_until_the_write_back_lands_and_a_store_refusal_counts_as_unreadable() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections.put(&id(1), conn("Prod", "db.internal"));
    mac.sync().await;
    let first = opened(&server, "connection", &id(1)).unwrap().stored.fields.unwrap();
    mac.connections.put(&id(1), conn("Prod", "db.example.com"));
    mac.connections.put(&id(2), conn("Stage", "db"));
    mini.connections.refuse_value(&id(2), true);
    mac.sync().await;
    mini.sync().await;

    server.plant(personal(), Kind::Connection, &wire_id("connection", &id(1)), first);
    mini.wire.drop_next_push();
    let _ = mini.pass().await;
    let refused = mini.sync.status().unsynced;
    mini.sync().await;

    assert_eq!(
        refused,
        Unsynced {
            older_copy: 1,
            unreadable: 1,
            ..Unsynced::NONE
        }
    );
    assert_eq!(
        mini.sync.status().unsynced,
        Unsynced {
            unreadable: 1,
            ..Unsynced::NONE
        }
    );
}

// Team Library words its own rows, and a wait or a refusal the next pass clears is no problem.
#[tokio::test]
async fn a_change_over_the_record_limit_counts_and_waits_team_rows_and_passing_refusals_do_not() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), conn("Prod", "db"));
    mac.connections
        .put(&id(2), json!({"name": "Huge", "icon_name": "x".repeat(1 << 20)}));
    mac.sync().await;
    let team = ScopeName::Team(TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00B4)));
    let held = |key: RecordKey, reason: HeldReason| {
        Row::Held(HeldRow {
            record: PulledRecord {
                kind: key.kind.clone(),
                record_id: key.record_id.clone(),
                tag: ChangeTag::Service("tag".to_owned()),
                fields: Some(json!({"name": "x"})),
                fields_json: None,
                deleted: None,
                service: None,
            },
            key,
            reason,
        })
    };
    let refused = |key: RecordKey, code: &str| {
        Row::Refused(RefusedRow {
            key,
            digest: [0; 32],
            code: code.to_owned(),
        })
    };
    let mut txn = mac.state.begin().await.unwrap();
    for row in [
        held(
            RecordKey::new(ScopeName::Personal, Kind::Connection, id(3)),
            HeldReason::AwaitingDeviceApproval,
        ),
        held(
            RecordKey::new(ScopeName::Personal, KindName::parse("future_kind").unwrap(), id(4)),
            HeldReason::UnknownKind,
        ),
        held(
            RecordKey::new(team, Kind::LibraryConnection, id(5)),
            HeldReason::Unreadable,
        ),
        held(
            RecordKey::new(team, Kind::LibraryConnection, id(6)),
            HeldReason::Collides,
        ),
        held(
            RecordKey::new(
                ScopeName::Personal,
                Kind::SecretEnvelope,
                format!("connection/{}/password", id(7)),
            ),
            HeldReason::Unreadable,
        ),
        refused(RecordKey::new(team, Kind::LibraryConnection, id(8)), "role"),
        refused(
            RecordKey::new(ScopeName::Personal, Kind::Connection, id(9)),
            "key_version_stale",
        ),
    ] {
        txn.put(row).await.unwrap();
    }
    txn.commit().await.unwrap();
    mac.sync.read_counts().await;

    assert_eq!(mac.sync.status().held, 5);
    assert_eq!(
        mac.sync.status().unsynced,
        Unsynced {
            other: 1,
            too_large: 1,
            ..Unsynced::NONE
        }
    );
}
