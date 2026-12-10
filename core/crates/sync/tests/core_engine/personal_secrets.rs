// A connection's password as a personal envelope, end to end with the device's own keys: an envelope's floor moves
// when the server takes this device's copy, not when the device seals one (0056, Rollback, Per envelope; 0114).

use secrecy::ExposeSecret;
use serde_json::{Value, json};
use tablepro_keys::envelope::{EnvelopeId, ParentKind, SecretKind as SealedKind};
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::key_flows::AccountFlows;
use tablepro_sync::api::state::{Row, RowKey};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::device::{Device, PersonalLibrary};
use super::harness::new_account;

fn pointing_at(host: &str) -> Value {
    json!({"name": "Prod", "type": "PostgreSQL", "host": host, "port": 5432, "username": "app"})
}

fn password_destination(host: &str) -> Value {
    destination(Kind::Connection, &SecretKind::Password, &pointing_at(host))
}

fn envelope_of(record: &str) -> EnvelopeId {
    EnvelopeId::new(ParentKind::Connection, record, SealedKind::Password).unwrap()
}

// The password, its destination and the key version of the envelope the server holds, as this device opens it.
async fn sealed_on_server(device: &Device, record: &str) -> Option<(String, Value, u32)> {
    let envelope = envelope_of(record);
    let stored = device.server.stored(
        ScopeOwner::Personal(device.keys.account()),
        "secret_envelope",
        &envelope.to_wire(),
    )?;
    let opened = device
        .keys
        .open_personal_envelope(envelope, stored.fields?, None)
        .await
        .ok()?;
    Some((opened.secret.expose_secret().to_owned(), opened.dest, opened.kv.get()))
}

#[tokio::test]
async fn a_re_seal_that_never_went_up_leaves_a_restored_record_free_to_take_the_synced_copy() {
    let server = FakeServer::new();
    let library = PersonalLibrary::new();
    let mini = Device::with_library(&server, new_account(), "dev_mini", library.clone()).await;
    let recovery = mini.genesis().await;
    let record = Uuid::from_u128(0xC3);
    let id = tablepro_records::record_id::uuid_id(record);
    library.connections.put(&id, pointing_at("db.old"));
    library.vault.set(record, "old password");
    mini.pass().await;
    library.connections.put(&id, pointing_at("db.new"));
    library.vault.set(record, "new password");
    mini.pass().await;
    // The rotation seals the password again under version 2, and the push that carries it never reaches the server.
    mini.replace(recovery).await;
    mini.wire.cut_next_push();
    assert!(mini.try_pass().await.is_err());
    let mini = mini.restarted().await;
    // The library comes back from a backup taken before the move to `db.new`, and its store cannot take the synced
    // copy back yet.
    library.connections.put(&id, pointing_at("db.old"));
    library.file.restored();
    library.connections.refuse_value(&id, true);

    mini.pass().await;
    mini.pass().await;
    library.connections.refuse_value(&id, false);
    mini.pass().await;

    assert_eq!(library.connections.get(&id), Some(pointing_at("db.new")));
    assert_eq!(library.vault.password(record).as_deref(), Some("new password"));
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id.clone());
    assert!(
        mini.state
            .begin()
            .await
            .unwrap()
            .get(&RowKey::Held(key))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sealed_on_server(&mini, &id).await,
        Some(("new password".to_owned(), password_destination("db.new"), 2))
    );
}

#[tokio::test]
async fn a_sealed_copy_moves_the_envelope_s_floor_only_once_the_server_takes_it() {
    let server = FakeServer::new();
    let library = PersonalLibrary::new();
    let mini = Device::with_library(&server, new_account(), "dev_mini", library.clone()).await;
    let recovery = mini.genesis().await;
    let record = Uuid::from_u128(0xC4);
    let id = tablepro_records::record_id::uuid_id(record);
    library.connections.put(&id, pointing_at("db.internal"));
    library.vault.set(record, "hunter2");
    mini.pass().await;
    let floor = async |device: &Device| match device
        .state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::KeyEnvelope(ScopeName::Personal, envelope_of(&id).to_wire()))
        .await
        .unwrap()
    {
        Some(Row::KeyEnvelope(row)) => Some(row.kv.get()),
        _ => None,
    };
    let first = floor(&mini).await;
    mini.replace(recovery).await;

    mini.wire.cut_next_push();
    assert!(mini.try_pass().await.is_err());
    let sealed_only = floor(&mini).await;
    mini.pass().await;

    assert_eq!(first, Some(1));
    assert_eq!(sealed_only, Some(1));
    assert_eq!(floor(&mini).await, Some(2));
}

#[tokio::test]
async fn a_write_the_server_took_without_a_change_tag_still_moves_the_envelope_s_floor() {
    let server = FakeServer::new();
    let library = PersonalLibrary::new();
    let mini = Device::with_library(&server, new_account(), "dev_mini", library.clone()).await;
    let recovery = mini.genesis().await;
    let record = Uuid::from_u128(0xC5);
    let id = tablepro_records::record_id::uuid_id(record);
    library.connections.put(&id, pointing_at("db.internal"));
    library.vault.set(record, "hunter2");
    mini.pass().await;
    mini.replace(recovery).await;

    mini.wire.untag_next_answer();
    mini.pass().await;

    let floor = mini
        .state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::KeyEnvelope(ScopeName::Personal, envelope_of(&id).to_wire()))
        .await
        .unwrap();
    assert!(matches!(floor, Some(Row::KeyEnvelope(row)) if row.kv.get() == 2));
}
