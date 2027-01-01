// A pulled destination does not take a stored secret (0114): a pull that moves a record's destination takes its synced
// secrets out of the store before the record lands, the envelope stays held back rather than deleted, a move back lands
// it again once the record points there, a move the store refuses gets its secrets back, and a store that cannot let
// go of a secret holds the record with every secret it had.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tablepro_core::TlsMode;
use tablepro_keys::encoding::Version;
use tablepro_keys::envelope::EnvelopeId;
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_storage::{ConnectionStore, EngineNames, SavedConnection, StoragePaths};
use tablepro_sync::adapters::envelopes::EnvelopeAdapter;
use tablepro_sync::adapters::library::{DriverNames, Provider, adapters};
use tablepro_sync::api::adapter::{LocalChange, LocalRecords, RecordAdapter, StoreStamp};
use tablepro_sync::api::control::{PassReason, SyncCategories, SyncControl};
use tablepro_sync::api::error::{AdapterError, SyncError};
use tablepro_sync::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, KeyFlows, OpenedEnvelope, ResetFlows, RestoreFlows, StopFlows, TeamFlows,
};
use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};
use tablepro_sync::api::state::{BaseRow, HeldReason, HeldRow, Row, RowKey, RowRange, StateFiles, StateStore, Table};
use tablepro_sync::api::transport::PulledRecord;
use tablepro_sync::engine::JournalEntry;
use tablepro_sync_testing::service::Policies;
use tablepro_sync_testing::{FakeServer, MemoryStateFiles};
use uuid::Uuid;

use super::harness::{Device, DeviceBuilder, MemoryAdapter, StoreFile, id, identity, personal, stored_personal};

// Seals an envelope's secret and destination in the clear, which only this test reads.
struct Sealer;

fn fake_sealed(secret: &str, dest: &Value) -> Value {
    json!({"suite": "tp1", "kv": 1, "nonce": "n", "ct": json!({"secret": secret, "dest": dest}).to_string()})
}

#[async_trait]
impl AccountFlows for Sealer {
    async fn seal_personal_envelope(
        &self,
        _envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
    ) -> Result<Value, SyncError> {
        Ok(fake_sealed(secret.expose_secret(), &dest))
    }

    async fn open_personal_envelope(
        &self,
        _envelope: EnvelopeId,
        fields: Value,
        _in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        let plain: Value = serde_json::from_str(fields["ct"].as_str().unwrap_or_default())
            .map_err(|_| SyncError::Malformed { what: "test envelope" })?;
        Ok(OpenedEnvelope {
            secret: SecretString::from(plain["secret"].as_str().unwrap_or_default().to_owned()),
            dest: plain["dest"].clone(),
            kv: Version::FIRST,
            since: Version::FIRST,
        })
    }

    async fn personal_envelope_version(&self) -> Result<Option<Version>, SyncError> {
        Ok(Some(Version::FIRST))
    }
}

impl ApprovalFlows for Sealer {}
impl DeviceFlows for Sealer {}
impl ResetFlows for Sealer {}
impl TeamFlows for Sealer {}
impl RestoreFlows for Sealer {}
impl StopFlows for Sealer {}

// The device's secret store: each secret by its record, the count of each one's writes, a switch that makes every
// removal fail, and one that makes the SSL key passphrase's removal fail.
#[derive(Default)]
struct Vault {
    held: Mutex<HashMap<SecretRef, String>>,
    writes: Mutex<HashMap<SecretRef, u64>>,
    refuse_removal: AtomicBool,
    refuse_passphrase_removal: AtomicBool,
}

impl Vault {
    fn password(&self, record: Uuid) -> Option<String> {
        self.held.lock().unwrap().get(&reference(record)).cloned()
    }

    fn passphrase(&self, record: Uuid) -> Option<String> {
        self.held.lock().unwrap().get(&passphrase(record)).cloned()
    }

    // The person saves the password, which the store counts as it counts its own writes.
    fn set(&self, record: Uuid, secret: &str) {
        self.held.lock().unwrap().insert(reference(record), secret.to_owned());
        self.wrote(&reference(record));
    }

    // The person clears the password.
    fn clear(&self, record: Uuid) {
        self.held.lock().unwrap().remove(&reference(record));
        self.wrote(&reference(record));
    }

    fn wrote(&self, secret: &SecretRef) {
        *self.writes.lock().unwrap().entry(secret.clone()).or_default() += 1;
    }

    fn ssh_password(&self, profile: Uuid) -> Option<String> {
        self.held.lock().unwrap().get(&ssh_password(profile)).cloned()
    }

    fn set_ssh_password(&self, profile: Uuid, secret: &str) {
        self.held
            .lock()
            .unwrap()
            .insert(ssh_password(profile), secret.to_owned());
    }
}

fn reference(record: Uuid) -> SecretRef {
    SecretRef {
        parent: Kind::Connection,
        parent_id: record,
        secret: SecretKind::Password,
    }
}

fn ssh_password(profile: Uuid) -> SecretRef {
    SecretRef {
        parent: Kind::SshProfile,
        parent_id: profile,
        secret: SecretKind::SshPassword,
    }
}

fn passphrase(record: Uuid) -> SecretRef {
    SecretRef {
        parent: Kind::Connection,
        parent_id: record,
        secret: SecretKind::SslKeyPassphrase,
    }
}

#[async_trait]
impl DeviceSecrets for Vault {
    fn kinds(&self, parent: Kind) -> Vec<SecretKind> {
        match parent {
            Kind::Connection => vec![SecretKind::Password, SecretKind::SslKeyPassphrase],
            Kind::SshProfile => vec![SecretKind::SshPassword],
            _ => Vec::new(),
        }
    }

    async fn hold(&self) -> Box<dyn Send> {
        Box::new(())
    }

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, AdapterError> {
        Ok(self.held.lock().unwrap().get(secret).cloned().map(SecretString::from))
    }

    async fn store(&self, secret: &SecretRef, value: &SecretString) -> Result<(), AdapterError> {
        self.held
            .lock()
            .unwrap()
            .insert(secret.clone(), value.expose_secret().to_owned());
        self.wrote(secret);
        Ok(())
    }

    async fn delete(&self, secret: &SecretRef) -> Result<(), AdapterError> {
        if self.refuse_removal.load(Ordering::SeqCst)
            || (secret.secret == SecretKind::SslKeyPassphrase && self.refuse_passphrase_removal.load(Ordering::SeqCst))
        {
            return Err(AdapterError::Unreadable {
                detail: "the keychain is locked".to_owned(),
            });
        }
        self.held.lock().unwrap().remove(secret);
        self.wrote(secret);
        Ok(())
    }

    async fn writes(&self, secret: &SecretRef) -> Result<Option<u64>, AdapterError> {
        Ok(Some(
            self.writes.lock().unwrap().get(secret).copied().unwrap_or_default(),
        ))
    }
}

fn pointing_at(host: &str) -> Value {
    json!({"name": "Prod", "type": "PostgreSQL", "host": host, "port": 5432, "username": "app"})
}

fn envelope_of(record: &str) -> String {
    format!("connection/{record}/password")
}

impl Secrets {
    // Whether the state file keeps a landing of the envelope open.
    async fn state_holds(&self, envelope: &str) -> bool {
        let mut txn = self.state.begin().await.unwrap();
        txn.scan(&RowRange::Scope(Table::Held, ScopeName::Personal))
            .await
            .unwrap()
            .into_iter()
            .any(|row| matches!(row, Row::Held(row) if row.key.record_id.starts_with(&format!("{envelope}#"))))
    }
}

// The envelope's copy as `records` lists it.
fn held_back(local: &LocalRecords, envelope: &str) -> Option<Value> {
    local
        .records
        .iter()
        .find(|record| record.record_id == envelope)
        .map(|record| record.fields.clone())
}

// The password's envelope as it synced, sealed for `db.internal`.
fn synced_copy() -> Value {
    fake_sealed(
        "hunter2",
        &destination(Kind::Connection, &SecretKind::Password, &pointing_at("db.internal")),
    )
}

fn passphrase_envelope_of(record: &str) -> String {
    format!("connection/{record}/ssl_key_passphrase")
}

fn envelope_base(record_id: String, sealed: Value) -> Row {
    Row::Base(BaseRow {
        key: RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, record_id),
        tag: ChangeTag::Service("t1".to_owned()),
        version: Some(1),
        revision: Some(1),
        epoch: None,
        deleted: None,
        fields: Some(sealed),
        created_ms: None,
    })
}

struct Secrets {
    adapter: EnvelopeAdapter,
    connections: Arc<MemoryAdapter>,
    vault: Arc<Vault>,
    state: Arc<dyn StateStore>,
    record: Uuid,
}

impl Secrets {
    // The adapter as a restart opens it, with nothing of the last run in memory.
    fn restarted(&self) -> EnvelopeAdapter {
        EnvelopeAdapter::over(
            vec![Arc::clone(&self.connections) as Arc<dyn RecordAdapter>],
            Arc::clone(&self.vault) as Arc<dyn DeviceSecrets>,
            Arc::new(Sealer),
            Arc::clone(&self.state),
        )
    }
}

// A connection whose password synced sealed for `db.internal`: the envelope's base holds that copy.
async fn synced_to_internal() -> Secrets {
    synced_with(false).await
}

// With `passphrase`, its SSL key passphrase synced beside the password.
async fn synced_with(passphrase: bool) -> Secrets {
    let state = MemoryStateFiles::new().open(identity("dev_mac")).await.unwrap();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", StoreFile::new());
    let vault = Arc::new(Vault::default());
    let record = Uuid::from_u128(0xC1);
    let id = tablepro_records::record_id::uuid_id(record);
    connections.put(&id, pointing_at("db.internal"));
    vault.set(record, "hunter2");
    let dest = destination(Kind::Connection, &SecretKind::Password, &pointing_at("db.internal"));
    let mut txn = state.begin().await.unwrap();
    txn.put(envelope_base(envelope_of(&id), fake_sealed("hunter2", &dest)))
        .await
        .unwrap();
    if passphrase {
        vault
            .held
            .lock()
            .unwrap()
            .insert(self::passphrase(record), "open sesame".to_owned());
        let dest = destination(
            Kind::Connection,
            &SecretKind::SslKeyPassphrase,
            &pointing_at("db.internal"),
        );
        txn.put(envelope_base(
            passphrase_envelope_of(&id),
            fake_sealed("open sesame", &dest),
        ))
        .await
        .unwrap();
    }
    txn.commit().await.unwrap();
    let adapter = EnvelopeAdapter::over(
        vec![Arc::clone(&connections) as Arc<dyn RecordAdapter>],
        Arc::clone(&vault) as Arc<dyn DeviceSecrets>,
        Arc::new(Sealer),
        Arc::clone(&state),
    );
    Secrets {
        adapter,
        connections,
        vault,
        state,
        record,
    }
}

// A pull lands `fields` as the engine does: the secrets' store first, the record's store, then the secrets' store again.
async fn land(secrets: &Secrets, id: &str, fields: Value) {
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, id, &fields)
        .await
        .unwrap();
    secrets.connections.put(id, fields);
    secrets
        .adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, id)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_pulled_destination_change_takes_the_password_out_first_holds_its_envelope_back_and_a_move_back_lands_it() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    let envelope = envelope_of(&id);

    land(&secrets, &id, pointing_at("evil.example")).await;
    let taken_out = secrets.vault.password(secrets.record);
    let while_moved = secrets.adapter.records(ScopeName::Personal).await.unwrap();
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("db.internal"))
        .await
        .unwrap();
    let before_the_record_lands = secrets.vault.password(secrets.record);
    secrets.connections.put(&id, pointing_at("db.internal"));
    secrets
        .adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, &id)
        .await
        .unwrap();

    assert_eq!(taken_out, None);
    // Held back: read as the copy the server holds, so neither sent for the new destination nor read as a deletion,
    // and a newer copy still lands.
    assert_eq!(held_back(&while_moved, &envelope), Some(synced_copy()));
    assert!(!while_moved.unreadable.contains(&envelope));
    assert_eq!(before_the_record_lands, None);
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
}

#[tokio::test]
async fn a_move_back_the_records_store_refuses_lands_no_password_where_the_record_still_points() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    land(&secrets, &id, pointing_at("evil.example")).await;

    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("db.internal"))
        .await
        .unwrap();
    secrets
        .adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, &id)
        .await
        .unwrap();

    assert_eq!(secrets.vault.password(secrets.record), None);
    let local = secrets.adapter.records(ScopeName::Personal).await.unwrap();
    assert_eq!(held_back(&local, &envelope_of(&id)), Some(synced_copy()));
}

#[tokio::test]
async fn a_newer_envelope_for_where_a_moved_record_points_lands_while_the_old_one_is_held_back() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    land(&secrets, &id, pointing_at("evil.example")).await;
    let evil = destination(Kind::Connection, &SecretKind::Password, &pointing_at("evil.example"));

    secrets
        .adapter
        .apply(
            ScopeName::Personal,
            vec![LocalChange::Put {
                record_id: envelope_of(&id),
                fields: fake_sealed("typed on the mini", &evil),
            }],
        )
        .await
        .unwrap();

    assert_eq!(
        secrets.vault.password(secrets.record).as_deref(),
        Some("typed on the mini")
    );
}

#[tokio::test]
async fn a_restored_store_pointing_elsewhere_takes_the_synced_destination_with_its_password() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.connections.put(&id, pointing_at("db.from-the-backup"));

    land(&secrets, &id, pointing_at("db.internal")).await;
    let local = secrets.adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert_eq!(held_back(&local, &envelope_of(&id)), Some(synced_copy()));
}

#[tokio::test]
async fn a_move_the_records_store_refuses_gets_its_password_back_and_its_envelope_stays() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);

    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();
    secrets
        .adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, &id)
        .await
        .unwrap();
    let after = secrets.adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(after.records.iter().any(|record| record.record_id == envelope_of(&id)));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_password_changed_here_and_not_sent_holds_the_record_and_stays() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.vault.set(secrets.record, "changed here");

    let refused = secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await;

    assert!(refused.is_err());
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("changed here"));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_landing_keeps_an_envelope_already_held_for_its_record() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    let key = RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, envelope_of(&id));
    let waiting = HeldRow {
        key: key.clone(),
        reason: HeldReason::AwaitingStore,
        record: PulledRecord {
            kind: KindName::of(Kind::SecretEnvelope),
            record_id: envelope_of(&id),
            tag: ChangeTag::Service("t2".to_owned()),
            fields: Some(fake_sealed("for evil", &json!({}))),
            fields_json: None,
            deleted: None,
            service: None,
        },
    };
    let mut txn = secrets.state.begin().await.unwrap();
    txn.put(Row::Held(waiting.clone())).await.unwrap();
    txn.commit().await.unwrap();

    land(&secrets, &id, pointing_at("evil.example")).await;

    let mut txn = secrets.state.begin().await.unwrap();
    assert_eq!(txn.get(&RowKey::Held(key)).await.unwrap(), Some(Row::Held(waiting)));
}

#[tokio::test]
async fn a_crash_beside_an_envelope_held_for_the_record_puts_the_password_back_before_that_envelope_lands() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    let internal = destination(Kind::Connection, &SecretKind::Password, &pointing_at("db.internal"));
    let mut txn = secrets.state.begin().await.unwrap();
    txn.put(Row::Held(HeldRow {
        key: RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, envelope_of(&id)),
        reason: HeldReason::AwaitingStore,
        record: PulledRecord {
            kind: KindName::of(Kind::SecretEnvelope),
            record_id: envelope_of(&id),
            tag: ChangeTag::Service("t2".to_owned()),
            fields: Some(fake_sealed("rotated", &internal)),
            fields_json: None,
            deleted: None,
            service: None,
        },
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();

    let restarted = secrets.restarted();
    let marked = secrets.state_holds(&envelope_of(&id)).await;
    let local = restarted.records(ScopeName::Personal).await.unwrap();

    assert!(marked);
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(local.records.iter().any(|record| record.record_id == envelope_of(&id)));
}

#[tokio::test]
async fn a_crash_puts_the_password_back_where_a_destination_changed_here_points() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.connections.put(&id, pointing_at("db.moved"));
    let mut pulled = pointing_at("db.moved");
    pulled["port"] = json!(6543);
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pulled)
        .await
        .unwrap();
    let taken_out = secrets.vault.password(secrets.record);

    secrets.restarted().records(ScopeName::Personal).await.unwrap();

    assert_eq!(taken_out, None);
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_later_landing_that_takes_nothing_keeps_where_an_open_landing_found_the_record() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    // Pointed elsewhere here, with the synced password, when a pull took it out and the run ended before the record
    // landed.
    secrets.connections.put(&id, pointing_at("db.moved"));
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();
    let restarted = secrets.restarted();

    // A move back to where the envelope was sealed for, which the record's store refuses.
    restarted
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("db.internal"))
        .await
        .unwrap();
    restarted
        .parent_landed(ScopeName::Personal, Kind::Connection, &id)
        .await
        .unwrap();

    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_landing_mark_stays_while_its_record_cannot_be_read() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();
    secrets.connections.make_unreadable(&id);

    let local = secrets.restarted().records(ScopeName::Personal).await.unwrap();

    assert!(secrets.state_holds(&envelope_of(&id)).await);
    assert!(local.unreadable.contains(&envelope_of(&id)));
}

#[tokio::test]
async fn a_password_the_person_removed_stays_removed_when_the_move_does_not_land() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.vault.held.lock().unwrap().remove(&reference(secrets.record));

    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();
    secrets
        .adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, &id)
        .await
        .unwrap();
    let local = secrets.restarted().records(ScopeName::Personal).await.unwrap();

    assert_eq!(secrets.vault.password(secrets.record), None);
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
    assert!(local.records.iter().all(|record| record.record_id != envelope_of(&id)));
    assert!(!local.unreadable.contains(&envelope_of(&id)));
}

#[tokio::test]
async fn a_crash_before_the_record_lands_neither_deletes_the_envelope_nor_loses_the_password() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await
        .unwrap();
    let marked = secrets.state_holds(&envelope_of(&id)).await;

    let local = secrets.restarted().records(ScopeName::Personal).await.unwrap();

    assert!(marked);
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(local.records.iter().any(|record| record.record_id == envelope_of(&id)));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_crash_after_a_move_back_lands_puts_the_password_back_on_the_next_pass() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    land(&secrets, &id, pointing_at("evil.example")).await;
    secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("db.internal"))
        .await
        .unwrap();
    secrets.connections.put(&id, pointing_at("db.internal"));

    let local = secrets.restarted().records(ScopeName::Personal).await.unwrap();

    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert!(local.records.iter().any(|record| record.record_id == envelope_of(&id)));
}

#[tokio::test]
async fn a_second_secret_that_cannot_leave_puts_the_first_back() {
    let secrets = synced_with(true).await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.vault.refuse_passphrase_removal.store(true, Ordering::SeqCst);

    let refused = secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await;

    assert!(refused.is_err());
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    assert_eq!(secrets.vault.passphrase(secrets.record).as_deref(), Some("open sesame"));
    assert!(!secrets.state_holds(&envelope_of(&id)).await);
}

#[tokio::test]
async fn a_secret_store_that_cannot_let_go_of_the_password_holds_the_record() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.vault.refuse_removal.store(true, Ordering::SeqCst);

    let refused = secrets
        .adapter
        .parent_landing(ScopeName::Personal, Kind::Connection, &id, &pointing_at("evil.example"))
        .await;

    assert!(refused.is_err());
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
}

#[tokio::test]
async fn a_password_the_person_types_for_the_new_destination_goes_up_sealed_for_it() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    land(&secrets, &id, pointing_at("db.example.com")).await;

    secrets.vault.set(secrets.record, "typed here");
    let local = secrets.adapter.records(ScopeName::Personal).await.unwrap();

    let sealed = local
        .records
        .iter()
        .find(|record| record.record_id == envelope_of(&id))
        .map(|record| record.fields.clone())
        .unwrap();
    let plain: Value = serde_json::from_str(sealed["ct"].as_str().unwrap()).unwrap();
    assert_eq!(plain["secret"], "typed here");
    assert_eq!(
        plain["dest"],
        destination(Kind::Connection, &SecretKind::Password, &pointing_at("db.example.com"))
    );
}

fn a_file() -> Value {
    json!({"name": "Prod", "type": "SQLite", "database": "/data/new.db"})
}

// A connection whose password never went up, as with password sync off or no keys yet.
async fn unsynced(fields: Value) -> (Secrets, String) {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    let key = RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, envelope_of(&id));
    let mut txn = secrets.state.begin().await.unwrap();
    txn.delete(&RowKey::Base(key)).await.unwrap();
    txn.commit().await.unwrap();
    secrets.connections.put(&id, fields);
    (secrets, id)
}

async fn retype(secrets: &Secrets, id: &str, fields: &Value, lands: bool) {
    let adapter = &secrets.adapter;
    adapter
        .parent_retyping(ScopeName::Personal, Kind::Connection, id, fields)
        .await
        .unwrap();
    assert_eq!(secrets.vault.password(secrets.record), None);
    if lands {
        secrets.connections.put(id, fields.clone());
    }
    adapter
        .parent_landed(ScopeName::Personal, Kind::Connection, id)
        .await
        .unwrap();
}

// Else SQLCipher would encrypt a new file with the server's password, and a server would be sent the file's key.
#[tokio::test]
async fn a_password_that_never_synced_does_not_cross_between_a_server_and_a_file() {
    for (from, to) in [
        (pointing_at("db.internal"), a_file()),
        (a_file(), pointing_at("db.internal")),
    ] {
        let (secrets, id) = unsynced(from.clone()).await;
        land(&secrets, &id, to.clone()).await;
        assert_eq!(secrets.vault.password(secrets.record), None, "{to}");

        let (secrets, id) = unsynced(from).await;
        retype(&secrets, &id, &to, true).await;
        assert_eq!(secrets.vault.password(secrets.record), None, "{to}");
    }
}

fn sql_server(host: &str, sign_in: &[(&str, &str)]) -> Value {
    let mut fields = pointing_at(host);
    fields["type"] = json!("SQL Server");
    fields["auth_mode"] = json!("password");
    fields["additional_fields"] = sign_in
        .iter()
        .map(|(id, value)| json!({"id": id, "value": value}))
        .collect();
    fields
}

const TOKEN: &[(&str, &str)] = &[("mssqlAuthMethod", "entra"), ("entraSignIn", "token")];

// Else a server would be sent the token as a login's password, or the password as the token.
#[tokio::test]
async fn a_password_that_never_synced_does_not_cross_between_a_login_and_an_access_token() {
    let password = sql_server("db.elsewhere", &[("mssqlAuthMethod", "sql")]);
    let browser = sql_server("db.elsewhere", &[("mssqlAuthMethod", "entra")]);
    for (from, to) in [
        (sql_server("db.internal", TOKEN), password.clone()),
        (sql_server("db.internal", TOKEN), browser),
        (sql_server("db.internal", TOKEN), pointing_at("db.elsewhere")),
        (sql_server("db.internal", TOKEN), a_file()),
        (password, sql_server("db.internal", TOKEN)),
        (pointing_at("db.elsewhere"), sql_server("db.internal", TOKEN)),
        (a_file(), sql_server("db.internal", TOKEN)),
    ] {
        let (secrets, id) = unsynced(from.clone()).await;
        land(&secrets, &id, to.clone()).await;
        assert_eq!(secrets.vault.password(secrets.record), None, "{from} to {to}");

        let (secrets, id) = unsynced(from.clone()).await;
        retype(&secrets, &id, &to, true).await;
        assert_eq!(secrets.vault.password(secrets.record), None, "{from} to {to}");

        let (secrets, id) = unsynced(from.clone()).await;
        retype(&secrets, &id, &to, false).await;
        assert_eq!(
            secrets.vault.password(secrets.record).as_deref(),
            Some("hunter2"),
            "{from} to {to}, which the records' store refused"
        );
    }
}

#[tokio::test]
async fn a_password_that_never_synced_follows_its_connection_to_another_server_and_a_key_to_another_file() {
    let mut mysql = pointing_at("db.elsewhere");
    mysql["type"] = json!("MySQL");
    let mut moved = a_file();
    moved["database"] = json!("/data/moved.db");
    // Another engine's fields that spell SQL Server's sign-in say nothing about its password.
    let mut spelled = pointing_at("db.elsewhere");
    spelled["additional_fields"] = sql_server("db.elsewhere", TOKEN)["additional_fields"].clone();
    for (from, to) in [
        (pointing_at("db.internal"), mysql.clone()),
        (a_file(), moved),
        (pointing_at("db.internal"), spelled),
        (mysql, sql_server("db.internal", &[("mssqlAuthMethod", "windows")])),
        (
            sql_server("db.internal", &[]),
            sql_server("db.elsewhere", &[("mssqlAuthMethod", "entra")]),
        ),
        (sql_server("db.internal", TOKEN), sql_server("db.elsewhere", TOKEN)),
    ] {
        let (secrets, id) = unsynced(from).await;
        let adapter = &secrets.adapter;
        adapter
            .parent_retyping(ScopeName::Personal, Kind::Connection, &id, &to)
            .await
            .unwrap();
        land(&secrets, &id, to).await;
        assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
    }
}

#[tokio::test]
async fn a_change_of_type_the_records_store_refuses_gets_its_unsynced_password_back() {
    let (secrets, id) = unsynced(pointing_at("db.internal")).await;
    retype(&secrets, &id, &a_file(), false).await;
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
}

// The key the person saved for the file is another password than the one that left.
#[tokio::test]
async fn a_key_saved_after_the_change_of_type_stays_through_later_pulls() {
    let (secrets, id) = unsynced(pointing_at("db.internal")).await;
    retype(&secrets, &id, &a_file(), true).await;
    secrets.vault.set(secrets.record, "the file's key");
    let mut renamed = a_file();
    renamed["name"] = json!("Notes");

    land(&secrets, &id, renamed).await;

    assert_eq!(
        secrets.vault.password(secrets.record).as_deref(),
        Some("the file's key")
    );
}

// Its envelope is from before password sync was turned off. The missing password is no removal by the person, so the
// other devices keep it, and it is back once the connection is the server's again.
#[tokio::test]
async fn a_synced_password_that_leaves_while_password_sync_is_off_keeps_its_envelope() {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);

    retype(&secrets, &id, &a_file(), true).await;
    let listed = secrets.adapter.records(ScopeName::Personal).await.unwrap();
    secrets.connections.put(&id, pointing_at("db.internal"));
    secrets.adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(held_back(&listed, &envelope_of(&id)), Some(synced_copy()));
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
}

// Through the engine, with password sync off on the device that pulls.
#[tokio::test]
async fn with_password_sync_off_a_pulled_change_from_a_server_to_a_file_takes_the_password_out() {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let mac = Device::new(&server, "dev_mac").await;
    let record = Uuid::from_u128(0xC8);
    let id = tablepro_records::record_id::uuid_id(record);
    mini.sync
        .set_categories(SyncCategories {
            off: Vec::new(),
            passwords: false,
        })
        .await
        .unwrap();
    mini.connections.put(&id, pointing_at("db.internal"));
    vault.set(record, "hunter2");
    mini.sync().await;
    mac.sync().await;

    mac.connections.put(&id, a_file());
    mac.sync().await;
    mini.sync().await;

    assert_eq!(mini.connections.get(&id), Some(a_file()));
    assert_eq!(vault.password(record), None);
}

#[tokio::test]
async fn with_password_sync_off_a_pulled_change_of_sign_in_takes_the_password_or_the_token_out() {
    let password = sql_server("db.elsewhere", &[("mssqlAuthMethod", "sql")]);
    let token = sql_server("db.internal", TOKEN);
    for (from, to) in [(token.clone(), password.clone()), (password, token)] {
        let server = FakeServer::new();
        let (mini, vault) = with_secrets(&server, "dev_mini").await;
        let mac = Device::new(&server, "dev_mac").await;
        let record = Uuid::from_u128(0xC9);
        let id = tablepro_records::record_id::uuid_id(record);
        mini.sync
            .set_categories(SyncCategories {
                off: Vec::new(),
                passwords: false,
            })
            .await
            .unwrap();
        mini.connections.put(&id, from.clone());
        vault.set(record, "hunter2");
        mini.sync().await;
        mac.sync().await;

        mac.connections.put(&id, to.clone());
        mac.sync().await;
        mini.sync().await;

        assert_eq!(mini.connections.get(&id), Some(to));
        assert_eq!(vault.password(record), None, "{from}");
    }
}

// A device over a connection store, as an app opens it: a Mac's by the Mac's engine names, the others' by driver id.
struct StoreDevice {
    _dir: tempfile::TempDir,
    store: ConnectionStore,
    vault: Arc<Vault>,
    device: Device,
}

impl StoreDevice {
    async fn new(server: &Arc<FakeServer>, row: &str, names: DriverNames) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let engines = match names {
            DriverNames::Mac => EngineNames::Mac,
            DriverNames::Core => EngineNames::Core,
        };
        let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        let store = ConnectionStore::naming(&paths, engines);
        let state = MemoryStateFiles::new().open(identity(row)).await.unwrap();
        let vault = Arc::new(Vault::default());
        let secrets = Arc::clone(&vault) as Arc<dyn DeviceSecrets>;
        let envelopes = EnvelopeAdapter::new(&store, names, None, secrets, Arc::new(Sealer), Arc::clone(&state));
        let device = DeviceBuilder::new(server, row)
            .state(state)
            .core_stores(adapters(&store, None, names, Provider::TableproSync, None))
            .extra_adapter(Arc::new(envelopes) as Arc<dyn RecordAdapter>)
            .build()
            .await;
        Self {
            _dir: dir,
            store,
            vault,
            device,
        }
    }

    fn connection(&self) -> SavedConnection {
        self.store.load_blocking().unwrap()[0].clone()
    }
}

// The password is sealed for the Mac's name of the engine, which Linux and Windows open with another one's driver.
#[tokio::test]
async fn a_password_sealed_for_mariadb_or_scylladb_opens_on_a_mac_and_on_a_device_that_names_drivers() {
    for (kind, driver) in [("MariaDB", "mysql"), ("ScyllaDB", "cassandra")] {
        let server = FakeServer::new();
        let mac = StoreDevice::new(&server, "dev_mac", DriverNames::Mac).await;
        let windows = StoreDevice::new(&server, "dev_windows", DriverNames::Core).await;
        let record = Uuid::from_u128(0xE7);
        let made = serde_json::from_value(json!({
            "id": record, "name": "Shop", "driver_id": kind, "host": "db.internal", "port": 3306, "database": "shop",
            "username": "app", "tls": {"mode": "verify_full"}, "safe_mode": "silent", "external_access": "read_only",
            "ai_policy": "ask",
        }))
        .unwrap();
        mac.store.upsert_blocking(made).unwrap();
        mac.vault.set(record, "hunter2");
        mac.device.sync().await;
        windows.device.sync().await;
        let landed = windows.vault.password(record);

        windows
            .store
            .update_blocking(record, |saved| saved.host = "db2.internal".to_owned())
            .unwrap();
        windows.vault.set(record, "s3cret");
        windows.device.sync().await;
        mac.device.sync().await;
        let back = mac.vault.password(record);
        mac.vault.set(record, "third");
        mac.device.sync().await;
        windows.device.sync().await;

        assert_eq!(landed.as_deref(), Some("hunter2"), "{kind}");
        assert_eq!(back.as_deref(), Some("s3cret"), "{kind}");
        assert_eq!(windows.vault.password(record).as_deref(), Some("third"), "{kind}");
        assert_eq!(windows.connection().driver_id, driver);
        assert_eq!(
            (mac.connection().driver_id, mac.connection().host),
            (kind.to_owned(), "db2.internal".to_owned())
        );
    }
}

// Opening etcd with the Mac's own TLS mode leaves the record, and so what its password is sealed for, as it was. An edit
// that writes the field seals the password again for the record as it is then.
#[tokio::test]
async fn a_password_still_opens_on_both_sides_when_an_edit_writes_the_mac_s_tls_field() {
    let server = FakeServer::new();
    let mac = StoreDevice::new(&server, "dev_mac", DriverNames::Mac).await;
    let windows = StoreDevice::new(&server, "dev_windows", DriverNames::Core).await;
    let record = Uuid::from_u128(0xE8);
    let made = serde_json::from_value(json!({
        "id": record, "name": "Config", "driver_id": "etcd", "host": "etcd.internal", "port": 2379, "database": "",
        "username": "root", "tls": {"mode": "disable"}, "safe_mode": "silent", "external_access": "read_only",
        "ai_policy": "ask", "additional_fields": {"etcdTlsMode": "Required"},
    }))
    .unwrap();
    mac.store.upsert_blocking(made).unwrap();
    mac.vault.set(record, "hunter2");
    mac.device.sync().await;
    windows.device.sync().await;
    let landed = windows.vault.password(record);

    windows
        .store
        .update_blocking(record, |saved| saved.name = "Config 2".to_owned())
        .unwrap();
    windows.device.sync().await;
    mac.device.sync().await;
    let after_a_rename = mac.vault.password(record);
    windows
        .store
        .update_blocking(record, |saved| saved.tls.mode = TlsMode::VerifyFull)
        .unwrap();
    windows.device.sync().await;
    windows.device.sync().await;
    mac.device.sync().await;

    assert_eq!(landed.as_deref(), Some("hunter2"));
    assert_eq!(after_a_rename.as_deref(), Some("hunter2"));
    assert_eq!(windows.vault.password(record).as_deref(), Some("hunter2"));
    assert_eq!(mac.vault.password(record).as_deref(), Some("hunter2"));
    assert_eq!(
        mac.connection()
            .details
            .additional_fields
            .get("etcdTlsMode")
            .map(String::as_str),
        Some("VerifyIdentity")
    );
}

// A record no Mac wrote gets the field with its first edit, and its password is sealed for the record as it then is.
#[tokio::test]
async fn a_password_still_opens_on_both_sides_when_a_first_rename_writes_the_missing_tls_field() {
    let server = FakeServer::new();
    let mac = StoreDevice::new(&server, "dev_mac", DriverNames::Mac).await;
    let windows = StoreDevice::new(&server, "dev_windows", DriverNames::Core).await;
    let record = Uuid::from_u128(0xE9);
    let made = serde_json::from_value(json!({
        "id": record, "name": "Config", "driver_id": "etcd", "host": "etcd.internal", "port": 2379, "database": "",
        "username": "root", "tls": {"mode": "require"}, "safe_mode": "silent", "external_access": "read_only",
        "ai_policy": "ask",
    }))
    .unwrap();
    mac.store.upsert_blocking(made).unwrap();
    mac.vault.set(record, "hunter2");
    mac.device.sync().await;
    windows.device.sync().await;
    let landed = windows.connection();

    windows
        .store
        .update_blocking(record, |saved| saved.name = "Config 2".to_owned())
        .unwrap();
    windows.device.sync().await;
    windows.device.sync().await;
    mac.device.sync().await;

    let tls_field = |saved: &SavedConnection| saved.details.additional_fields.get("etcdTlsMode").cloned();
    assert_eq!(tls_field(&landed), None);
    assert_eq!(tls_field(&mac.connection()).as_deref(), Some("Required"));
    assert_eq!(windows.vault.password(record).as_deref(), Some("hunter2"));
    assert_eq!(mac.vault.password(record).as_deref(), Some("hunter2"));
}

// A device whose connections' secrets sync through the engine from `vault`.
async fn with_secrets(server: &Arc<FakeServer>, row: &str) -> (Device, Arc<Vault>) {
    let (device, vault, _) = with_counted_secrets(server, row).await;
    (device, vault)
}

// As `with_secrets`, with each read the secrets make of the connections' store counted.
async fn with_counted_secrets(server: &Arc<FakeServer>, row: &str) -> (Device, Arc<Vault>, Arc<Counted>) {
    let state = MemoryStateFiles::new().open(identity(row)).await.unwrap();
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    let counted = Arc::new(Counted {
        inner: Arc::clone(&connections),
        reads: AtomicUsize::new(0),
    });
    let vault = Arc::new(Vault::default());
    let envelopes = EnvelopeAdapter::over(
        vec![Arc::clone(&counted) as Arc<dyn RecordAdapter>],
        Arc::clone(&vault) as Arc<dyn DeviceSecrets>,
        Arc::new(Sealer),
        Arc::clone(&state),
    );
    let device = DeviceBuilder::new(server, row)
        .state(state)
        .connections(connections, file)
        .extra_adapter(Arc::new(envelopes) as Arc<dyn RecordAdapter>)
        .build()
        .await;
    (device, vault, counted)
}

// The connections' store as the secrets read it, each read counted.
struct Counted {
    inner: Arc<MemoryAdapter>,
    reads: AtomicUsize,
}

#[async_trait]
impl RecordAdapter for Counted {
    fn kind(&self) -> Kind {
        self.inner.kind()
    }

    fn store(&self) -> &str {
        self.inner.store()
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        self.inner.identity().await
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.records(scope).await
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        self.inner.apply(scope, changes).await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.inner.tombstones_pushed(scope, record_ids).await
    }
}

// The password and destination the server's envelope of `record` holds.
fn sealed_on_server(server: &FakeServer, record: &str) -> Option<(String, Value)> {
    let stored = server.stored(personal(), "secret_envelope", &envelope_of(record))?;
    let fields = stored.fields?;
    let plain: Value = serde_json::from_str(fields["ct"].as_str()?).ok()?;
    Some((plain["secret"].as_str()?.to_owned(), plain["dest"].clone()))
}

fn password_destination(host: &str) -> Value {
    destination(Kind::Connection, &SecretKind::Password, &pointing_at(host))
}

// The library comes back from a backup taken before the connection moved to `db.new`, while the device's secret store
// keeps the password synced for `db.new`, and the records store cannot take the synced copy back.
async fn restored_to_the_old_destination() -> (Arc<FakeServer>, Device, Arc<Vault>, Uuid) {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let record = Uuid::from_u128(0xC2);
    let id = tablepro_records::record_id::uuid_id(record);
    mini.connections.put(&id, pointing_at("db.old"));
    vault.set(record, "old password");
    mini.sync().await;
    mini.connections.put(&id, pointing_at("db.new"));
    vault.set(record, "new password");
    mini.sync().await;
    assert_eq!(
        sealed_on_server(&server, &id),
        Some(("new password".to_owned(), password_destination("db.new")))
    );

    mini.connections.put(&id, pointing_at("db.old"));
    mini.connections_file.restored();
    mini.connections.refuse_value(&id, true);
    (server, mini, vault, record)
}

#[tokio::test]
async fn a_restored_store_that_refuses_the_synced_copy_seals_no_password_for_the_restored_destination() {
    let (server, mini, vault, record) = restored_to_the_old_destination().await;
    let id = tablepro_records::record_id::uuid_id(record);

    mini.sync().await;
    mini.sync().await;
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id.clone());
    let held = mini.row(RowKey::Held(key.clone())).await;
    let sent = sealed_on_server(&server, &id);
    mini.connections.refuse_value(&id, false);
    mini.sync().await;

    assert!(matches!(held, Some(Row::Held(row)) if row.reason == HeldReason::RefusedInRefill));
    assert_eq!(sent, Some(("new password".to_owned(), password_destination("db.new"))));
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.new")));
    assert_eq!(vault.password(record).as_deref(), Some("new password"));
    assert_eq!(
        sealed_on_server(&server, &id),
        Some(("new password".to_owned(), password_destination("db.new")))
    );
    assert!(mini.row(RowKey::Held(key)).await.is_none());
}

#[tokio::test]
async fn a_password_changed_here_on_a_restored_store_that_refuses_the_synced_copy_goes_up_for_where_it_points() {
    let (server, mini, vault, record) = restored_to_the_old_destination().await;
    let id = tablepro_records::record_id::uuid_id(record);
    vault.set(record, "typed after the restore");

    mini.sync().await;
    mini.sync().await;

    assert_eq!(
        sealed_on_server(&server, &id),
        Some(("typed after the restore".to_owned(), password_destination("db.old")))
    );
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.old")));
}

// A pull moved the connection to `db.new` with no envelope for it, so its password left the device's store. Then the
// library comes back from a backup taken while it pointed at `db.old`, where the envelope was sealed for, and its
// records store cannot take the synced copy back yet.
async fn restored_after_a_pulled_move() -> (Arc<FakeServer>, Device, Arc<Vault>, Uuid) {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let mac = Device::new(&server, "dev_mac").await;
    let record = Uuid::from_u128(0xC5);
    let id = tablepro_records::record_id::uuid_id(record);
    mini.connections.put(&id, pointing_at("db.old"));
    vault.set(record, "hunter2");
    mini.sync().await;
    mac.sync().await;
    mac.connections.put(&id, pointing_at("db.new"));
    mac.sync().await;
    mini.sync().await;
    assert_eq!(vault.password(record), None);

    mini.connections.put(&id, pointing_at("db.old"));
    mini.connections_file.restored();
    mini.connections.refuse_value(&id, true);
    (server, mini, vault, record)
}

#[tokio::test]
async fn a_restored_record_whose_password_a_pulled_move_took_out_keeps_its_envelope() {
    let (server, mini, vault, record) = restored_after_a_pulled_move().await;
    let id = tablepro_records::record_id::uuid_id(record);

    mini.sync().await;
    mini.sync().await;
    let kept = sealed_on_server(&server, &id);
    mini.connections.refuse_value(&id, false);
    mini.sync().await;

    assert_eq!(kept, Some(("hunter2".to_owned(), password_destination("db.old"))));
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.new")));
    assert_eq!(vault.password(record), None);
    assert_eq!(
        sealed_on_server(&server, &id),
        Some(("hunter2".to_owned(), password_destination("db.old")))
    );
}

// The library comes back from a backup taken before the connection was made, and its records store cannot take the
// synced copy back yet: the record's absence is the restore's, not the person's.
#[tokio::test]
async fn a_restored_store_that_lost_the_record_keeps_its_envelope() {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let record = Uuid::from_u128(0xC6);
    let id = tablepro_records::record_id::uuid_id(record);
    mini.connections.put(&id, pointing_at("db.internal"));
    vault.set(record, "hunter2");
    mini.sync().await;
    mini.connections.remove(&id);
    mini.connections_file.restored();
    mini.connections.refuse_value(&id, true);

    mini.sync().await;
    mini.sync().await;
    let kept = sealed_on_server(&server, &id);
    mini.connections.refuse_value(&id, false);
    mini.sync().await;

    assert_eq!(kept, Some(("hunter2".to_owned(), password_destination("db.internal"))));
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.internal")));
    assert_eq!(vault.password(record).as_deref(), Some("hunter2"));
}

// The Mac, which keeps no secrets, moved the connection to `db.new`, so no envelope is sealed for it, and the pull took
// the password out of the mini's store; its envelope stays sealed for `db.old`. The iPad keeps the password too.
struct MovedByAPull {
    server: Arc<FakeServer>,
    mini: Device,
    vault: Arc<Vault>,
    mac: Device,
    ipad: Device,
    ipad_vault: Arc<Vault>,
    record: Uuid,
    id: String,
}

async fn moved_by_a_pull(record: Uuid) -> MovedByAPull {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let mac = Device::new(&server, "dev_mac").await;
    let (ipad, ipad_vault) = with_secrets(&server, "dev_ipad").await;
    let id = tablepro_records::record_id::uuid_id(record);
    mini.connections.put(&id, pointing_at("db.old"));
    vault.set(record, "hunter2");
    mini.sync().await;
    mac.sync().await;
    ipad.sync().await;
    assert_eq!(ipad_vault.password(record).as_deref(), Some("hunter2"));
    mac.connections.put(&id, pointing_at("db.new"));
    mac.sync().await;
    mini.sync().await;
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.new")));
    assert_eq!(vault.password(record), None);
    MovedByAPull {
        server,
        mini,
        vault,
        mac,
        ipad,
        ipad_vault,
        record,
        id,
    }
}

#[tokio::test]
async fn a_destination_edited_back_here_after_a_pulled_move_gets_its_password_back_and_keeps_its_envelope() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xC7)).await;
    let held = moved.mini.sync.held_records().await.unwrap();
    let status = moved.mini.sync.status();

    moved.mini.connections.put(&moved.id, pointing_at("db.old"));
    moved.mini.sync().await;

    assert!(held.is_empty());
    assert_eq!(status.held, 0);
    assert_eq!(moved.vault.password(moved.record).as_deref(), Some("hunter2"));
    assert_eq!(
        sealed_on_server(&moved.server, &moved.id),
        Some(("hunter2".to_owned(), password_destination("db.old")))
    );
}

// The Mac moved the connection back to `db.old`. Before the mini pulled that, its library came back from a backup taken
// while the connection pointed there, so the refill finds the store's copy equal to the server's and lands nothing.
#[tokio::test]
async fn a_restore_equal_to_the_server_s_copy_puts_back_the_password_a_pulled_move_took_out() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xC8)).await;
    moved.mac.connections.put(&moved.id, pointing_at("db.old"));
    moved.mac.sync().await;
    moved.mini.connections.put(&moved.id, pointing_at("db.old"));
    moved.mini.connections_file.restored();

    moved.mini.sync().await;
    moved.mini.sync().await;

    assert_eq!(moved.mini.connections.get(&moved.id), Some(pointing_at("db.old")));
    assert_eq!(moved.vault.password(moved.record).as_deref(), Some("hunter2"));
    assert_eq!(
        sealed_on_server(&moved.server, &moved.id),
        Some(("hunter2".to_owned(), password_destination("db.old")))
    );
}

#[tokio::test]
async fn a_password_the_person_removes_after_it_came_back_deletes_its_envelope() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xC9)).await;
    moved.mini.connections.put(&moved.id, pointing_at("db.old"));
    moved.mini.sync().await;
    let back = moved.vault.password(moved.record);

    moved.vault.held.lock().unwrap().clear();
    moved.mini.sync().await;
    moved.mini.sync().await;

    assert_eq!(back.as_deref(), Some("hunter2"));
    assert_eq!(moved.vault.password(moved.record), None);
    assert_eq!(sealed_on_server(&moved.server, &moved.id), None);
    assert!(
        moved
            .server
            .stored(personal(), "secret_envelope", &envelope_of(&moved.id))
            .is_some()
    );
}

// The iPad sends a password for `db.new`, which lands on the mini, and the person removes it there: the landing that
// took the old password out has nothing left to put back.
#[tokio::test]
async fn a_password_another_device_sent_for_the_new_destination_and_removed_here_deletes_its_envelope() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xCA)).await;
    moved.ipad.sync().await;
    moved.ipad_vault.set(moved.record, "typed on the ipad");
    moved.ipad.sync().await;
    moved.mini.sync().await;
    let landed = moved.vault.password(moved.record);

    moved.vault.held.lock().unwrap().clear();
    moved.mini.sync().await;
    moved.mini.sync().await;

    assert_eq!(landed.as_deref(), Some("typed on the ipad"));
    assert_eq!(moved.vault.password(moved.record), None);
    assert_eq!(sealed_on_server(&moved.server, &moved.id), None);
}

// A password the person types for the new destination goes up, and removing it then is a removal.
// The person types a password for the new destination and clears it again before the store is read. The clear is theirs,
// as it would be after a read in between, so pointing the connection back puts nothing back and its envelope goes.
#[tokio::test]
async fn a_password_typed_and_cleared_again_between_two_reads_is_the_person_s_removal() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xCC)).await;
    moved.vault.set(moved.record, "typed on the mini");
    moved.vault.clear(moved.record);

    moved.mini.connections.put(&moved.id, pointing_at("db.old"));
    moved.mini.sync().await;
    moved.mini.sync().await;

    assert_eq!(moved.vault.password(moved.record), None);
    assert_eq!(sealed_on_server(&moved.server, &moved.id), None);
    assert!(!marked(&moved.mini, &envelope_of(&moved.id)).await);
}

// The same, with another device moving the connection back before the mini reads its store again: a pulled move back
// lands the envelope's password, as it does after a read in between (0114), since the clear never reached the envelope.
#[tokio::test]
async fn a_pulled_move_back_after_a_password_typed_and_cleared_lands_the_envelope_s_password() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xCD)).await;
    moved.vault.set(moved.record, "typed on the mini");
    moved.vault.clear(moved.record);
    moved.mac.connections.put(&moved.id, pointing_at("db.old"));
    moved.mac.sync().await;

    moved.mini.sync().await;

    assert_eq!(moved.mini.connections.get(&moved.id), Some(pointing_at("db.old")));
    assert_eq!(moved.vault.password(moved.record).as_deref(), Some("hunter2"));
    assert_eq!(
        sealed_on_server(&moved.server, &moved.id),
        Some(("hunter2".to_owned(), password_destination("db.old")))
    );
    assert!(!marked(&moved.mini, &envelope_of(&moved.id)).await);
}

#[tokio::test]
async fn a_password_typed_here_for_the_new_destination_and_removed_deletes_its_envelope() {
    let moved = moved_by_a_pull(Uuid::from_u128(0xCB)).await;
    moved.vault.set(moved.record, "typed on the mini");
    moved.mini.sync().await;
    let sent = sealed_on_server(&moved.server, &moved.id);

    moved.vault.held.lock().unwrap().clear();
    moved.mini.sync().await;
    moved.mini.sync().await;

    assert_eq!(
        sent,
        Some(("typed on the mini".to_owned(), password_destination("db.new")))
    );
    assert_eq!(moved.vault.password(moved.record), None);
    assert_eq!(sealed_on_server(&moved.server, &moved.id), None);
}

// The keys after a rotation to version 2. Without `older_opens`, the copy under version 1 the base holds does not open
// now.
struct Rotated {
    older_opens: bool,
}

#[async_trait]
impl AccountFlows for Rotated {
    async fn seal_personal_envelope(
        &self,
        _envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
    ) -> Result<Value, SyncError> {
        let mut sealed = fake_sealed(secret.expose_secret(), &dest);
        sealed["kv"] = json!(2);
        Ok(sealed)
    }

    async fn open_personal_envelope(
        &self,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        if !self.older_opens && fields["kv"].as_u64() < Some(2) {
            return Err(SyncError::Keys(tablepro_keys::KeysError::Stale { held: 2, offered: 1 }));
        }
        Sealer.open_personal_envelope(envelope, fields, in_force).await
    }

    async fn personal_envelope_version(&self) -> Result<Option<Version>, SyncError> {
        Ok(Version::new(2).ok())
    }
}

impl ApprovalFlows for Rotated {}
impl DeviceFlows for Rotated {}
impl ResetFlows for Rotated {}
impl TeamFlows for Rotated {}
impl RestoreFlows for Rotated {}
impl StopFlows for Rotated {}

// The password synced for `db.internal`, the library restored to `db.old`, and a records store that refused the refill's
// copy, as the engine holds it.
async fn restored_and_refused(keys: Arc<dyn KeyFlows>) -> (Secrets, EnvelopeAdapter) {
    let secrets = synced_to_internal().await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    secrets.connections.put(&id, pointing_at("db.old"));
    let mut txn = secrets.state.begin().await.unwrap();
    txn.put(Row::Held(HeldRow {
        key: RecordKey::new(ScopeName::Personal, Kind::Connection, id.clone()),
        reason: HeldReason::RefusedInRefill,
        record: PulledRecord {
            kind: KindName::of(Kind::Connection),
            record_id: id,
            tag: ChangeTag::Service(String::new()),
            fields: None,
            fields_json: None,
            deleted: None,
            service: None,
        },
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    let adapter = EnvelopeAdapter::over(
        vec![Arc::clone(&secrets.connections) as Arc<dyn RecordAdapter>],
        Arc::clone(&secrets.vault) as Arc<dyn DeviceSecrets>,
        keys,
        Arc::clone(&secrets.state),
    );
    (secrets, adapter)
}

#[tokio::test]
async fn a_restored_store_s_synced_password_is_not_sealed_again_after_a_rotation() {
    let (secrets, adapter) = restored_and_refused(Arc::new(Rotated { older_opens: true })).await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);

    let local = adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(held_back(&local, &envelope_of(&id)), Some(synced_copy()));
}

#[tokio::test]
async fn a_restored_store_whose_envelope_does_not_open_now_sends_nothing_for_the_restored_destination() {
    let (secrets, adapter) = restored_and_refused(Arc::new(Rotated { older_opens: false })).await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);

    let local = adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(held_back(&local, &envelope_of(&id)), Some(synced_copy()));
    assert!(!local.unreadable.contains(&envelope_of(&id)));
}

#[tokio::test]
async fn a_restored_store_whose_envelope_a_snapshot_dropped_sends_nothing_for_the_restored_destination() {
    let (secrets, adapter) = restored_and_refused(Arc::new(Sealer)).await;
    let id = tablepro_records::record_id::uuid_id(secrets.record);
    let mut txn = secrets.state.begin().await.unwrap();
    txn.delete(&RowKey::Base(RecordKey::new(
        ScopeName::Personal,
        Kind::SecretEnvelope,
        envelope_of(&id),
    )))
    .await
    .unwrap();
    txn.commit().await.unwrap();

    let local = adapter.records(ScopeName::Personal).await.unwrap();

    assert_eq!(held_back(&local, &envelope_of(&id)), None);
    assert!(!local.unreadable.contains(&envelope_of(&id)));
    assert_eq!(secrets.vault.password(secrets.record).as_deref(), Some("hunter2"));
}

// The engine's side: the secrets' store is asked before the record's store takes a pulled copy and told after, and a
// refusal holds the record by id with its store unchanged.
struct Releasing {
    inner: Arc<MemoryAdapter>,
    asked: Arc<Mutex<Vec<String>>>,
    landed: Arc<Mutex<Vec<String>>>,
    refuse: AtomicBool,
}

#[async_trait]
impl RecordAdapter for Releasing {
    fn kind(&self) -> Kind {
        Kind::SecretEnvelope
    }

    fn store(&self) -> &str {
        self.inner.store()
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        self.inner.identity().await
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        self.inner.records(scope).await
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        self.inner.apply(scope, changes).await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.inner.tombstones_pushed(scope, record_ids).await
    }

    async fn parent_landing(
        &self,
        _scope: ScopeName,
        _kind: Kind,
        record_id: &str,
        fields: &Value,
    ) -> Result<(), AdapterError> {
        self.asked.lock().unwrap().push(format!(
            "{record_id} {}",
            fields["icon_name"].as_str().unwrap_or_default()
        ));
        if self.refuse.load(Ordering::SeqCst) {
            return Err(AdapterError::Unreadable {
                detail: "the keychain is locked".to_owned(),
            });
        }
        Ok(())
    }

    async fn parent_landed(&self, _scope: ScopeName, _kind: Kind, record_id: &str) -> Result<(), AdapterError> {
        self.landed.lock().unwrap().push(record_id.to_owned());
        Ok(())
    }
}

#[tokio::test]
async fn a_pull_asks_the_secrets_store_before_the_record_lands_and_a_refusal_holds_the_record() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let asked = Arc::new(Mutex::new(Vec::new()));
    let landed = Arc::new(Mutex::new(Vec::new()));
    let releasing = Arc::new(Releasing {
        inner: MemoryAdapter::new(Kind::SecretEnvelope, "secrets", StoreFile::new()),
        asked: Arc::clone(&asked),
        landed: Arc::clone(&landed),
        refuse: AtomicBool::new(false),
    });
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .extra_adapter(Arc::clone(&releasing) as Arc<dyn RecordAdapter>)
        .build()
        .await;
    mac.connections.put(&id(1), json!({"name": "Prod", "icon_name": "one"}));
    mac.sync().await;
    mini.sync().await;

    mac.connections.put(&id(1), json!({"name": "Prod", "icon_name": "two"}));
    mac.sync().await;
    releasing.refuse.store(true, Ordering::SeqCst);
    mini.sync().await;

    assert_eq!(
        *asked.lock().unwrap(),
        [format!("{} one", id(1)), format!("{} two", id(1))]
    );
    // Told after each landing, the one held back too, so a secret it took out goes back.
    assert_eq!(*landed.lock().unwrap(), [id(1), id(1)]);
    assert_eq!(
        mini.connections.get(&id(1)),
        Some(json!({"name": "Prod", "icon_name": "one"}))
    );
    let key = RecordKey::new(ScopeName::Personal, Kind::Connection, id(1));
    assert!(matches!(
        mini.row(RowKey::Held(key)).await,
        Some(Row::Held(row)) if row.reason == HeldReason::Unreadable
    ));
    assert_eq!(
        stored_personal(&server, "connection", &id(1)).unwrap().fields,
        Some(json!({"name": "Prod", "icon_name": "two"}))
    );
}

// Password sync off, by the person or by policy: each secret is the device's own, a password changed here never goes
// up, and it follows its record to a pulled destination as on 0.88. The secrets' store is not asked, so its refusal of
// a value it would wait to send never holds the record.
async fn lands_with_passwords_off(off: impl AsyncFnOnce(&FakeServer, &Device)) -> (Vec<String>, Option<Value>) {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let asked = Arc::new(Mutex::new(Vec::new()));
    let releasing = Arc::new(Releasing {
        inner: MemoryAdapter::new(Kind::SecretEnvelope, "secrets", StoreFile::new()),
        asked: Arc::clone(&asked),
        landed: Arc::new(Mutex::new(Vec::new())),
        refuse: AtomicBool::new(true),
    });
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .extra_adapter(Arc::clone(&releasing) as Arc<dyn RecordAdapter>)
        .build()
        .await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.internal"}));
    mac.sync().await;
    off(&server, &mini).await;
    mini.sync().await;

    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.elsewhere"}));
    mac.sync().await;
    mini.sync().await;

    let asked = asked.lock().unwrap().clone();
    (asked, mini.connections.get(&id(1)))
}

#[tokio::test]
async fn with_password_sync_turned_off_here_a_pulled_destination_lands_and_the_secret_follows_it() {
    let (asked, stored) = lands_with_passwords_off(async |_: &FakeServer, mini: &Device| {
        mini.sync
            .set_categories(SyncCategories {
                off: Vec::new(),
                passwords: false,
            })
            .await
            .unwrap();
    })
    .await;

    assert!(asked.is_empty());
    assert_eq!(stored, Some(json!({"name": "Prod", "host": "db.elsewhere"})));
}

#[tokio::test]
async fn with_password_sync_off_by_policy_a_pulled_destination_lands_and_the_secret_follows_it() {
    let (asked, stored) = lands_with_passwords_off(async |server: &FakeServer, _: &Device| {
        server.set_policies(Policies {
            password_sync: false,
            ..Policies::default()
        });
    })
    .await;

    assert!(asked.is_empty());
    assert_eq!(stored, Some(json!({"name": "Prod", "host": "db.elsewhere"})));
}

// The kinds a password changed alone sends, once `set` has set password sync, and whether the server's envelope moved.
// The journal names the connection either way (0159), and a full pass follows.
async fn sent_for_a_password_alone(set: impl AsyncFnOnce(&FakeServer, &Device)) -> (Vec<String>, bool) {
    let server = FakeServer::new();
    let (mac, vault) = with_secrets(&server, "dev_mac").await;
    let record = Uuid::from_u128(0xC9);
    let id = tablepro_records::record_id::uuid_id(record);
    let envelope = || server.stored(personal(), "secret_envelope", &envelope_of(&id)).unwrap();
    mac.connections.put(&id, pointing_at("db.internal"));
    vault.set(record, "hunter2");
    mac.sync().await;
    set(&server, &mac).await;
    mac.sync().await;
    let (batches, before) = (mac.wire.pushed().len(), envelope());

    vault.set(record, "rotated");
    mac.sync.journal().changed(&[JournalEntry {
        kind: Kind::Connection,
        written: vec![id.clone()],
        deleted: Vec::new(),
    }]);
    mac.sync.run_pass(PassReason::Journal).await.unwrap();
    let sent = mac.wire.pushed()[batches..].concat();
    mac.sync().await;

    let after_full = mac.wire.pushed()[batches..].concat();
    assert_eq!(sent, after_full, "the full pass sends nothing more");
    (sent, envelope() != before)
}

#[tokio::test]
async fn a_password_changed_alone_goes_up_only_while_password_sync_is_on() {
    let on = sent_for_a_password_alone(async |_: &FakeServer, _: &Device| {}).await;
    let off_here = sent_for_a_password_alone(async |_: &FakeServer, mac: &Device| {
        mac.sync
            .set_categories(SyncCategories {
                off: Vec::new(),
                passwords: false,
            })
            .await
            .unwrap();
    })
    .await;
    let off_by_policy = sent_for_a_password_alone(async |server: &FakeServer, _: &Device| {
        server.set_policies(Policies {
            password_sync: false,
            ..Policies::default()
        });
    })
    .await;

    assert_eq!(on, (vec!["secret_envelope".to_owned()], true));
    assert_eq!(off_here, (Vec::new(), false));
    assert_eq!(off_by_policy, (Vec::new(), false));
}

// A device whose connections' and SSH profiles' secrets sync through the engine from `vault`.
struct WithProfiles {
    device: Device,
    vault: Arc<Vault>,
    profiles: Arc<MemoryAdapter>,
    profiles_file: Arc<StoreFile>,
}

async fn with_profiles(server: &Arc<FakeServer>, row: &str) -> WithProfiles {
    let state = MemoryStateFiles::new().open(identity(row)).await.unwrap();
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    let profiles_file = StoreFile::new();
    let profiles = MemoryAdapter::new(Kind::SshProfile, "ssh_profiles", Arc::clone(&profiles_file));
    let vault = Arc::new(Vault::default());
    let envelopes = EnvelopeAdapter::over(
        vec![
            Arc::clone(&connections) as Arc<dyn RecordAdapter>,
            Arc::clone(&profiles) as Arc<dyn RecordAdapter>,
        ],
        Arc::clone(&vault) as Arc<dyn DeviceSecrets>,
        Arc::new(Sealer),
        Arc::clone(&state),
    );
    let device = DeviceBuilder::new(server, row)
        .state(state)
        .connections(connections, file)
        .adapter(ScopeName::Personal, Arc::clone(&profiles))
        .extra_adapter(Arc::new(envelopes) as Arc<dyn RecordAdapter>)
        .build()
        .await;
    WithProfiles {
        device,
        vault,
        profiles,
        profiles_file,
    }
}

fn profile_at(host: &str) -> Value {
    json!({"name": "Bastion", "host": host, "port": 22, "username": "ops"})
}

fn ssh_destination(host: &str) -> Value {
    destination(Kind::SshProfile, &SecretKind::SshPassword, &profile_at(host))
}

// The SSH password and destination the server's envelope of `profile` holds.
fn ssh_sealed_on_server(server: &FakeServer, profile: &str) -> Option<(String, Value)> {
    let stored = server.stored(
        personal(),
        "secret_envelope",
        &format!("ssh_profile/{profile}/ssh_password"),
    )?;
    let fields = stored.fields?;
    let plain: Value = serde_json::from_str(fields["ct"].as_str()?).ok()?;
    Some((plain["secret"].as_str()?.to_owned(), plain["dest"].clone()))
}

async fn ssh_profiles(device: &Device, on: bool) {
    let off = if on {
        Vec::new()
    } else {
        vec![KindName::of(Kind::SshProfile)]
    };
    device
        .sync
        .set_categories(SyncCategories { off, passwords: true })
        .await
        .unwrap();
}

// A profile whose password synced, sealed for `ssh.internal`.
async fn synced_profile(server: &Arc<FakeServer>, row: &str, profile: Uuid) -> WithProfiles {
    let device = with_profiles(server, row).await;
    let id = tablepro_records::record_id::uuid_id(profile);
    device.profiles.put(&id, profile_at("ssh.internal"));
    device.vault.set_ssh_password(profile, "hunter2");
    device.device.sync().await;
    device
}

// SSH profiles turned off with passwords on: a profile store restored meanwhile owes its refill until the kind is on, so
// nothing marks its records as restored. Its secrets stay on the device with it, so the password synced for the newer
// destination is not sealed for the one the backup holds.
#[tokio::test]
async fn with_ssh_profiles_off_a_restored_profile_s_password_is_not_sealed_for_the_restored_destination() {
    let server = FakeServer::new();
    let profile = Uuid::from_u128(0xD1);
    let id = tablepro_records::record_id::uuid_id(profile);
    let mini = synced_profile(&server, "dev_mini", profile).await;
    mini.profiles.put(&id, profile_at("ssh.new"));
    mini.vault.set_ssh_password(profile, "new password");
    mini.device.sync().await;
    ssh_profiles(&mini.device, false).await;
    mini.profiles.put(&id, profile_at("ssh.internal"));
    mini.profiles_file.restored();

    mini.device.sync().await;
    let while_off = ssh_sealed_on_server(&server, &id);
    ssh_profiles(&mini.device, true).await;
    mini.device.sync().await;

    assert_eq!(while_off, Some(("new password".to_owned(), ssh_destination("ssh.new"))));
    assert_eq!(mini.profiles.get(&id), Some(profile_at("ssh.new")));
    assert_eq!(mini.vault.ssh_password(profile).as_deref(), Some("new password"));
    assert_eq!(
        ssh_sealed_on_server(&server, &id),
        Some(("new password".to_owned(), ssh_destination("ssh.new")))
    );
}

#[tokio::test]
async fn with_ssh_profiles_off_a_password_changed_or_removed_here_stays_on_the_device_until_they_are_on() {
    let server = FakeServer::new();
    let profile = Uuid::from_u128(0xD2);
    let id = tablepro_records::record_id::uuid_id(profile);
    let mini = synced_profile(&server, "dev_mini", profile).await;
    ssh_profiles(&mini.device, false).await;

    mini.vault.set_ssh_password(profile, "changed here");
    mini.device.sync().await;
    let changed = ssh_sealed_on_server(&server, &id);
    mini.vault.held.lock().unwrap().clear();
    mini.device.sync().await;
    let removed = ssh_sealed_on_server(&server, &id);
    mini.vault.set_ssh_password(profile, "changed here");
    ssh_profiles(&mini.device, true).await;
    mini.device.sync().await;

    let synced = Some(("hunter2".to_owned(), ssh_destination("ssh.internal")));
    assert_eq!(changed, synced);
    assert_eq!(removed, synced);
    assert_eq!(
        ssh_sealed_on_server(&server, &id),
        Some(("changed here".to_owned(), ssh_destination("ssh.internal")))
    );
}

#[tokio::test]
async fn with_ssh_profiles_off_a_password_another_device_sent_lands_once_they_are_on() {
    let server = FakeServer::new();
    let profile = Uuid::from_u128(0xD3);
    let mac = synced_profile(&server, "dev_mac", profile).await;
    let mini = with_profiles(&server, "dev_mini").await;
    mini.device.sync().await;
    ssh_profiles(&mini.device, false).await;

    mac.vault.set_ssh_password(profile, "changed on the mac");
    mac.device.sync().await;
    mini.device.sync().await;
    let while_off = mini.vault.ssh_password(profile);
    ssh_profiles(&mini.device, true).await;
    mini.device.sync().await;

    assert_eq!(while_off.as_deref(), Some("hunter2"));
    assert_eq!(mini.vault.ssh_password(profile).as_deref(), Some("changed on the mac"));
}

// SSH profiles off with passwords on: putting back a password a pulled move took out is no landing, as it is the value
// taken out and no copy pulled since, so it goes back once the profile points there again, and nothing goes up.
#[tokio::test]
async fn with_ssh_profiles_off_a_password_a_pulled_move_took_out_goes_back_when_the_profile_points_there_again() {
    let server = FakeServer::new();
    let profile = Uuid::from_u128(0xD4);
    let id = tablepro_records::record_id::uuid_id(profile);
    let mini = synced_profile(&server, "dev_mini", profile).await;
    let mac = with_profiles(&server, "dev_mac").await;
    mac.device.sync().await;
    mac.profiles.put(&id, profile_at("ssh.new"));
    mac.vault.held.lock().unwrap().clear();
    mac.device.sync().await;
    mini.device.sync().await;
    let taken_out = mini.vault.ssh_password(profile);
    ssh_profiles(&mini.device, false).await;

    mini.profiles.put(&id, profile_at("ssh.internal"));
    mini.device.sync().await;
    let back_while_off = mini.vault.ssh_password(profile);
    let sent_while_off = ssh_sealed_on_server(&server, &id);
    ssh_profiles(&mini.device, true).await;
    mini.device.sync().await;

    let synced = Some(("hunter2".to_owned(), ssh_destination("ssh.internal")));
    assert_eq!(taken_out, None);
    assert_eq!(back_while_off.as_deref(), Some("hunter2"));
    assert_eq!(sent_while_off, synced);
    assert_eq!(mini.vault.ssh_password(profile).as_deref(), Some("hunter2"));
    assert_eq!(ssh_sealed_on_server(&server, &id), synced);
}

// Whether the device's state file keeps the landing mark of the envelope.
async fn marked(device: &Device, envelope: &str) -> bool {
    let key = RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, format!("{envelope}#landing"));
    device.row(RowKey::Held(key)).await.is_some()
}

// The iPad moved the connection and sealed its password for the new destination. The mini pulls both while it can only
// pull, so no read of its store follows: the copy that landed ends the mark the record's landing wrote.
#[tokio::test]
async fn a_newer_envelope_that_lands_in_the_same_pull_ends_the_mark_with_no_push_after_it() {
    let server = FakeServer::new();
    let (mini, vault) = with_secrets(&server, "dev_mini").await;
    let (ipad, ipad_vault) = with_secrets(&server, "dev_ipad").await;
    let record = Uuid::from_u128(0xE1);
    let id = tablepro_records::record_id::uuid_id(record);
    mini.connections.put(&id, pointing_at("db.old"));
    vault.set(record, "hunter2");
    mini.sync().await;
    ipad.sync().await;
    ipad.connections.put(&id, pointing_at("db.new"));
    ipad.sync().await;
    assert_eq!(ipad_vault.password(record).as_deref(), Some("hunter2"));
    assert_eq!(
        sealed_on_server(&server, &id),
        Some(("hunter2".to_owned(), password_destination("db.new")))
    );

    server.set_lapsed(true);
    let report = mini.sync().await;

    assert!(report.pull_only);
    assert_eq!(mini.connections.get(&id), Some(pointing_at("db.new")));
    assert_eq!(vault.password(record).as_deref(), Some("hunter2"));
    assert!(!marked(&mini, &envelope_of(&id)).await);
}

// How often one pass reads the connections' store for the device's secrets, after a pull moved `moved` connections
// whose passwords then stay out.
async fn reads_with_marks(moved: u128) -> usize {
    let server = FakeServer::new();
    let (mini, vault, counted) = with_counted_secrets(&server, "dev_mini").await;
    let mac = Device::new(&server, "dev_mac").await;
    let records: Vec<Uuid> = (0..moved).map(|n| Uuid::from_u128(0xF0 + n)).collect();
    for record in &records {
        let id = tablepro_records::record_id::uuid_id(*record);
        mini.connections.put(&id, pointing_at("db.old"));
        vault.set(*record, "hunter2");
    }
    mini.sync().await;
    mac.sync().await;
    for record in &records {
        let id = tablepro_records::record_id::uuid_id(*record);
        mac.connections.put(&id, pointing_at("db.new"));
    }
    mac.sync().await;
    mini.sync().await;
    for record in &records {
        let id = tablepro_records::record_id::uuid_id(*record);
        assert_eq!(vault.password(*record), None);
        assert!(marked(&mini, &envelope_of(&id)).await);
    }

    counted.reads.store(0, Ordering::SeqCst);
    mini.sync().await;
    counted.reads.load(Ordering::SeqCst)
}

// A mark stays while its record points elsewhere, so a read of the secrets settles every open mark from one read of
// each parent's store, however many there are.
#[tokio::test]
async fn a_pass_reads_the_connections_store_as_often_with_many_open_marks_as_with_one() {
    assert_eq!(reads_with_marks(5).await, reads_with_marks(1).await);
}
