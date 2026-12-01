// The record rules the adapters' side of the pass applies (0044, Fields a pull applies only with approval; 0051,
// Conflict rules, Tombstones, Pull; 0054, Rules for both providers; 0061, 2): the approval queue, team conflicts,
// members a store has no place for, categories turned off, the host's journal, and the history window.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_sync::api::adapter::{LocalChange, LocalRecords, RecordAdapter, StoreStamp};
use tablepro_sync::api::control::{
    ConflictChoice, NewIdentityChoice, PassReason, SyncCategories, SyncControl, SyncPhase,
};
use tablepro_sync::api::error::{AdapterError, SyncError};
use tablepro_sync::api::ids::{KindName, RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{HeldReason, PushWait, Row, RowKey, RowRange, Table};
use tablepro_sync::api::transport::DeletedReason;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{Policies, ScopeOwner};
use uuid::Uuid;

use super::harness::{ACCOUNT, Device, DeviceBuilder, MemoryAdapter, StoreFile, account, id, stored_personal, write};

fn stored(server: &FakeServer, kind: &str, record: &str) -> Option<Value> {
    stored_personal(&server, kind, record).and_then(|record| record.fields)
}

fn key(record: &str) -> RecordKey {
    RecordKey::new(ScopeName::Personal, Kind::Connection, record)
}

#[tokio::test]
async fn a_connection_new_to_a_device_waits_whole_until_its_destination_is_approved() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    let prod = json!({"name": "Prod", "host": "db.example.com", "safe_mode_level": "readOnly"});
    mac.connections.put(&id(1), prod.clone());
    mac.sync().await;

    mini.sync().await;
    let held = mini.connections.get(&id(1));
    let waiting = mini.waiting().await;
    let status = mini.sync.status();
    mini.decide(key(&id(1)), "/host", true).await.unwrap();
    mini.sync().await;

    assert_eq!(held, None);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].field, "/host");
    assert_eq!(waiting[0].pulled, json!("db.example.com"));
    assert_eq!(waiting[0].current, None);
    assert_eq!(status.waiting_approvals, 1);
    assert_eq!(mini.connections.get(&id(1)), Some(prod.clone()));
    assert!(mini.rows(RowRange::Table(Table::Held)).await.is_empty());
    assert_eq!(mini.sync.status().waiting_approvals, 0);
    assert_eq!(stored(&server, "connection", &id(1)), Some(prod));
}

// Round 2: a pull between the prompt and the answer swaps the value the answer would apply (0066, Rules).
#[tokio::test]
async fn an_answer_to_a_value_a_pull_changed_since_applies_nothing_and_asks_again() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.internal"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/host", true).await.unwrap();
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.example.com"}));
    mini.sync().await;
    mac.sync().await;
    let shown = mac.waiting().await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "attacker.example.com"}));
    mini.sync().await;
    mac.sync().await;

    let answered = mac
        .sync
        .decide_approval(key(&id(1)), "/host".to_owned(), shown[0].digest, true)
        .await;
    let asked = mac.waiting().await;

    assert_eq!(shown[0].pulled, json!("db.example.com"));
    assert_eq!(answered.unwrap_err().code(), "sync.changed");
    assert_eq!(
        mac.connections.get(&id(1)),
        Some(json!({"name": "Prod", "host": "db.internal"}))
    );
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].pulled, json!("attacker.example.com"));
    assert_ne!(asked[0].digest, shown[0].digest);
}

#[tokio::test]
async fn a_connection_new_to_a_device_is_not_taken_on_an_answer_to_a_host_a_pull_replaced() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.example.com"}));
    mac.sync().await;
    mini.sync().await;
    let shown = mini.waiting().await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "attacker.example.com"}));
    mac.sync().await;
    mini.sync().await;

    let answered = mini
        .sync
        .decide_approval(key(&id(1)), "/host".to_owned(), shown[0].digest, true)
        .await;
    mini.sync().await;

    assert_eq!(answered.unwrap_err().code(), "sync.changed");
    assert_eq!(mini.connections.get(&id(1)), None);
    let asked = mini.waiting().await;
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].pulled, json!("attacker.example.com"));
}

#[tokio::test]
async fn a_pulled_host_change_waits_and_the_device_never_pushes_its_own_back_over_it() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.internal"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/host", true).await.unwrap();

    mac.connections
        .put(&id(1), json!({"name": "Prod 2", "host": "elsewhere.example.com"}));
    mac.sync().await;
    mini.sync().await;
    let waited = mini.connections.get(&id(1));
    mini.connections
        .put(&id(1), json!({"name": "Prod 3", "host": "db.internal"}));
    mini.sync().await;

    assert_eq!(waited, Some(json!({"name": "Prod 2", "host": "db.internal"})));
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod 3", "host": "elsewhere.example.com"}))
    );
    let waiting = mini.waiting().await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].current, Some(json!("db.internal")));
}

#[tokio::test]
async fn a_rejection_keeps_the_device_s_value_and_a_newer_pulled_value_asks_again() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "startup_commands": "SET a = 1"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/startup_commands", true).await.unwrap();
    mac.connections
        .put(&id(1), json!({"name": "Prod", "startup_commands": "DROP TABLE users"}));
    mac.sync().await;
    mini.sync().await;

    mini.decide(key(&id(1)), "/startup_commands", false).await.unwrap();
    mini.sync().await;
    let kept = mini.connections.get(&id(1));
    let asked_after_rejecting = mini.waiting().await.len();
    mac.connections
        .put(&id(1), json!({"name": "Prod", "startup_commands": "SET b = 2"}));
    mac.sync().await;
    mini.sync().await;

    assert_eq!(kept, Some(json!({"name": "Prod", "startup_commands": "SET a = 1"})));
    assert_eq!(asked_after_rejecting, 0);
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "startup_commands": "SET b = 2"}))
    );
    let waiting = mini.waiting().await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].pulled, json!("SET b = 2"));
}

// A pulled host waits on the mini, which keeps its own. The person then sets a host of their own there.
async fn host_waiting_on_the_mini(server: &Arc<FakeServer>) -> (Device, Device) {
    let mac = Device::new(server, "dev_mac").await;
    let mini = Device::new(server, "dev_mini").await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.internal"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/host", true).await.unwrap();
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "elsewhere.example.com"}));
    mac.sync().await;
    mini.sync().await;
    (mac, mini)
}

// The person's own later edit of the member is theirs to send, and once the server takes it the review has nothing
// left to ask.
#[tokio::test]
async fn a_host_set_while_a_pulled_one_waits_goes_up_and_ends_the_review() {
    let server = FakeServer::new();
    let (mac, mini) = host_waiting_on_the_mini(&server).await;
    let waited = mini.waiting().await.len();

    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "replica.internal"}));
    mini.sync().await;
    mac.sync().await;

    assert_eq!(waited, 1);
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "host": "replica.internal"}))
    );
    assert!(mini.waiting().await.is_empty());
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
    let asked = mac.waiting().await;
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].pulled, json!("replica.internal"));
}

// A rejection keeps the device's value to itself, never the person's next edit of it.
#[tokio::test]
async fn a_host_set_after_rejecting_the_pulled_one_goes_up() {
    let server = FakeServer::new();
    let (_mac, mini) = host_waiting_on_the_mini(&server).await;
    mini.decide(key(&id(1)), "/host", false).await.unwrap();
    mini.sync().await;
    let kept_back = stored(&server, "connection", &id(1));

    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "replica.internal"}));
    mini.sync().await;

    assert_eq!(
        kept_back,
        Some(json!({"name": "Prod", "host": "elsewhere.example.com"}))
    );
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "host": "replica.internal"}))
    );
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
}

// The review still shows the value the person set until it goes up; refusing the pulled one then keeps theirs, which
// still goes up.
#[tokio::test]
async fn refusing_a_pulled_host_after_setting_another_still_sends_the_one_set() {
    let server = FakeServer::new();
    let (_mac, mini) = host_waiting_on_the_mini(&server).await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "replica.internal"}));
    let shown = mini.waiting().await;

    mini.decide(key(&id(1)), "/host", false).await.unwrap();
    mini.sync().await;

    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].current, Some(json!("replica.internal")));
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "host": "replica.internal"}))
    );
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
}

// The server took the host the person set but its answer was lost, so no write ends the review: the next pull shows the
// server holds that host, which ends it.
#[tokio::test]
async fn a_host_the_server_took_without_an_answer_ends_the_review_on_the_next_pull() {
    let server = FakeServer::new();
    let (_mac, mini) = host_waiting_on_the_mini(&server).await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "replica.internal"}));
    mini.wire.lose_next_answer();
    let lost = mini.pass().await;

    mini.sync().await;

    assert!(lost.is_err());

    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "host": "replica.internal"}))
    );
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
}

// Setting the host to the very one that waits sends nothing, so the row stays listed; a snapshot that serves the
// record shows the server holds that host, which ends it.
#[tokio::test]
async fn a_host_set_to_the_one_waiting_ends_the_review_once_a_pull_serves_the_record() {
    let server = FakeServer::new();
    let (_mac, mini) = host_waiting_on_the_mini(&server).await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "host": "elsewhere.example.com"}));
    mini.sync().await;
    let lingered = mini.waiting().await.len();

    mini.wire.expire_next_cursor();
    mini.sync().await;

    assert_eq!(lingered, 1);
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
}

// The device's copy turns unreadable while a pulled value waits: no decision lands, and the row waits for the person.
#[tokio::test]
async fn a_decision_on_a_record_the_store_cannot_read_keeps_the_approval_waiting() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections
        .put(&id(1), json!({"name": "Prod", "startup_commands": "SET a = 1"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/startup_commands", true).await.unwrap();
    mac.connections
        .put(&id(1), json!({"name": "Prod", "startup_commands": "DROP TABLE users"}));
    mac.sync().await;
    mini.sync().await;
    mini.connections.make_unreadable(&id(1));

    let rejected = mini.decide(key(&id(1)), "/startup_commands", false).await;
    let approved = mini.decide(key(&id(1)), "/startup_commands", true).await;

    assert_eq!(rejected.unwrap_err().code(), "sync.adapter.unreadable");
    assert_eq!(approved.unwrap_err().code(), "sync.adapter.unreadable");
    assert_eq!(mini.waiting().await.len(), 1);
}

// A connection new to the device waits whole while a copy the store cannot read takes its id, as a restored file
// can: approving it writes nothing over that copy, and a decision a crash left unapplied is not replayed over it.
#[tokio::test]
async fn a_held_record_never_goes_in_over_a_copy_the_store_cannot_read() {
    use tablepro_sync::api::state::ApprovalDecision;
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.example.com"}));
    mac.sync().await;
    mini.sync().await;
    mini.connections.make_unreadable(&id(1));

    let approved = mini.decide(key(&id(1)), "/host", true).await;
    let Some(Row::Approval(mut row)) = mini.row(RowKey::Approval(key(&id(1)), "/host".to_owned())).await else {
        panic!("the approval row went");
    };
    row.decision = ApprovalDecision::Approved;
    let mut txn = mini.state.begin().await.unwrap();
    txn.put(Row::Approval(row)).await.unwrap();
    txn.commit().await.unwrap();
    mini.sync().await;

    assert_eq!(approved.unwrap_err().code(), "sync.adapter.unreadable");
    assert_eq!(mini.connections.get(&id(1)), None);
    assert!(mini.row(RowKey::Held(key(&id(1)))).await.is_some());
    assert!(
        mini.row(RowKey::Approval(key(&id(1)), "/host".to_owned()))
            .await
            .is_some()
    );
}

// The store cannot keep one pulled value: that record is held by id with the server's copy, the pass goes on and says
// so on every pass it stays held, a later change of another record still lands, and the held one goes in once the
// store takes it, with no change on the server. A new device's first pull refills every kind, so the hold keeps that.
#[tokio::test]
async fn a_value_the_store_refuses_is_held_and_the_pass_goes_on() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections.refuse_value(&id(1), true);
    mac.connections.put(&id(1), json!({"name": "Prod"}));
    mac.connections.put(&id(2), json!({"name": "Stage"}));
    mac.sync().await;

    let report = mini.pass().await.unwrap();
    let problem = mini.sync.status().problem;
    let held = mini.row(RowKey::Held(key(&id(1)))).await;
    mac.connections.put(&id(2), json!({"name": "Stage 2"}));
    mac.sync().await;
    mini.sync().await;
    let later = mini.connections.get(&id(2));
    let still = mini.sync.status().problem;
    mini.connections.refuse_value(&id(1), false);
    mini.sync().await;

    assert_eq!(report.store_refused, vec![key(&id(1))]);
    assert_eq!(problem, Some("sync.adapter.unreadable"));
    let Some(Row::Held(held)) = held else {
        panic!("the refused record is not held");
    };
    assert_eq!(held.reason, HeldReason::RefusedInRefill);
    // Held sealed, as the server served it.
    let opened = super::harness::personal_keys(1, 1)
        .read(
            "connection",
            &held.record.record_id,
            held.record.fields.as_ref().unwrap(),
        )
        .unwrap();
    assert_eq!(
        opened.body,
        tablepro_sync::api::key_flows::RecordBody::Fields(json!({"name": "Prod"}))
    );
    assert_eq!(later, Some(json!({"name": "Stage 2"})));
    assert_eq!(still, Some("sync.adapter.unreadable"));
    assert_eq!(mini.connections.get(&id(1)), Some(json!({"name": "Prod"})));
    assert!(mini.row(RowKey::Held(key(&id(1)))).await.is_none());
    assert_eq!(mini.sync.status().problem, None);
}

// A saved query of a connection that stays on the device: its deletion waits while the connection is Local only, and
// goes up once the connection syncs again (0054, Rules for both providers).
#[tokio::test]
async fn a_saved_query_deletion_waits_while_its_connection_stays_on_the_device() {
    let server = FakeServer::new();
    let queries = MemoryAdapter::new(Kind::SavedQuery, "queries", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, Arc::clone(&queries))
        .build()
        .await;
    let connection = id(9);
    mac.connections.put(&connection, json!({"name": "Prod"}));
    queries.put(
        &id(1),
        json!({"name": "Revenue", "query": "SELECT 1", "connection_id": connection}),
    );
    mac.sync().await;
    let pushed = stored(&server, Kind::SavedQuery.as_str(), &id(1)).is_some();
    mac.connections.put_local_only(&connection, json!({"name": "Prod"}));
    queries.remove(&id(1));
    mac.sync().await;
    let held = stored(&server, Kind::SavedQuery.as_str(), &id(1)).is_some();
    mac.connections.put(&connection, json!({"name": "Prod"}));
    mac.sync().await;

    assert!(pushed);
    assert!(held);
    assert!(stored(&server, Kind::SavedQuery.as_str(), &id(1)).is_none());
}

// A connection that synced, then stayed on the device and was deleted there: neither its deletion nor its saved
// query's goes up, as the Swift engine kept them, and nothing waits to go (0054, Rules for both providers).
#[tokio::test]
async fn a_deleted_local_only_connection_and_its_records_stay_on_the_server() {
    let server = FakeServer::new();
    let queries = MemoryAdapter::new(Kind::SavedQuery, "queries", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, Arc::clone(&queries))
        .build()
        .await;
    let connection = id(9);
    mac.connections.put(&connection, json!({"name": "Prod"}));
    queries.put(
        &id(1),
        json!({"name": "Revenue", "query": "SELECT 1", "connection_id": connection}),
    );
    mac.sync().await;
    mac.connections.put_local_only(&connection, json!({"name": "Prod"}));
    mac.sync().await;
    mac.connections.remove(&connection);
    queries.remove(&id(1));
    mac.sync().await;
    mac.sync().await;

    assert!(stored(&server, Kind::Connection.as_str(), &connection).is_some());
    assert!(stored(&server, Kind::SavedQuery.as_str(), &id(1)).is_some());
    assert_eq!(mac.sync.status().queued_changes, 0);
}

// A connection kept on the device while another device edited it, then synced again: it meets that edit, which the
// pulls skipped while it stayed here, and its own edit made meanwhile merges with it (0105).
#[tokio::test]
async fn a_connection_synced_again_after_local_only_meets_the_edit_made_meanwhile() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let air = Device::new(&server, "dev_air").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "query_timeout_seconds": 30}));
    mac.sync().await;
    air.sync().await;
    mac.connections
        .put_local_only(&id(1), json!({"name": "Prod", "query_timeout_seconds": 30}));
    mac.sync().await;
    air.connections
        .put(&id(1), json!({"name": "Prod", "query_timeout_seconds": 60}));
    air.sync().await;
    mac.connections
        .put_local_only(&id(1), json!({"name": "Prod EU", "query_timeout_seconds": 30}));
    mac.sync().await;
    let kept = mac.connections.get(&id(1));
    mac.connections
        .put(&id(1), json!({"name": "Prod EU", "query_timeout_seconds": 30}));
    let back = mac.sync().await;
    let again = mac.sync().await;
    air.sync().await;

    let merged = json!({"name": "Prod EU", "query_timeout_seconds": 60});
    assert_eq!(kept, Some(json!({"name": "Prod EU", "query_timeout_seconds": 30})));
    assert_eq!(back.conflicts, 0);
    assert_eq!(mac.connections.get(&id(1)), Some(merged.clone()));
    assert_eq!(stored(&server, "connection", &id(1)), Some(merged.clone()));
    assert_eq!(air.connections.get(&id(1)), Some(merged));
    assert_eq!((again.pushed, again.conflicts), (0, 0));
    assert!(mac.rows(RowRange::Table(Table::Conflicts)).await.is_empty());
    assert_eq!(mac.sync.status().queued_changes, 0);
}

// A push conflict whose pull brings no copy, as when the cursor passed it while nothing recorded why: the scope reads
// again, so the edit merges with the stored copy instead of meeting the same conflict on every pass (0105).
#[tokio::test]
async fn a_conflict_whose_pull_brings_no_copy_reads_the_scope_again() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let air = Device::new(&server, "dev_air").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "query_timeout_seconds": 30}));
    mac.sync().await;
    air.sync().await;
    mac.connections
        .put_local_only(&id(1), json!({"name": "Prod", "query_timeout_seconds": 30}));
    server.set_lapsed(true);
    mac.sync().await;
    server.set_lapsed(false);
    air.connections
        .put(&id(1), json!({"name": "Prod", "query_timeout_seconds": 60}));
    air.sync().await;
    server.set_lapsed(true);
    mac.sync().await;
    server.set_lapsed(false);
    mac.connections
        .put(&id(1), json!({"name": "Prod EU", "query_timeout_seconds": 30}));
    mac.sync().await;
    let again = mac.sync().await;

    let merged = json!({"name": "Prod EU", "query_timeout_seconds": 60});
    assert_eq!(mac.connections.get(&id(1)), Some(merged.clone()));
    assert_eq!(stored(&server, "connection", &id(1)), Some(merged));
    assert_eq!((again.pushed, again.conflicts), (0, 0));
    assert_eq!(mac.sync.status().queued_changes, 0);
}

// The Mac keeps its SSH and credential profiles in its own stores until they move into the core, so it opens the
// engine with both kinds off: a profile its core store does not hold rests, and no deletion of one goes up.
#[tokio::test]
async fn a_mac_with_the_profile_kinds_off_sends_nothing_of_them() {
    let server = FakeServer::new();
    let web_ssh = MemoryAdapter::new(Kind::SshProfile, "web-library", StoreFile::new());
    let web_credentials = MemoryAdapter::new(Kind::CredentialProfile, "web-library", StoreFile::new());
    let web = DeviceBuilder::new(&server, "dev_web")
        .adapter(ScopeName::Personal, Arc::clone(&web_ssh))
        .adapter(ScopeName::Personal, Arc::clone(&web_credentials))
        .build()
        .await;
    let mac_ssh = MemoryAdapter::new(Kind::SshProfile, "library", StoreFile::new());
    let mac_credentials = MemoryAdapter::new(Kind::CredentialProfile, "library", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, Arc::clone(&mac_ssh))
        .adapter(ScopeName::Personal, Arc::clone(&mac_credentials))
        .build()
        .await;
    web_ssh.put(&id(1), json!({"name": "Bastion"}));
    web_credentials.put(&id(2), json!({"name": "Ops", "username": "ops"}));
    web.sync().await;
    mac.sync().await;
    mac.sync
        .set_categories(SyncCategories {
            off: vec![KindName::of(Kind::SshProfile), KindName::of(Kind::CredentialProfile)],
            passwords: true,
        })
        .await
        .unwrap();

    mac_ssh.remove(&id(1));
    mac_credentials.remove(&id(2));
    mac_ssh.put(&id(3), json!({"name": "Only on the Mac"}));
    let report = mac.sync().await;

    assert_eq!(report.pushed, 0);
    assert!(stored(&server, Kind::SshProfile.as_str(), &id(1)).is_some());
    assert!(stored(&server, Kind::CredentialProfile.as_str(), &id(2)).is_some());
    assert!(stored(&server, Kind::SshProfile.as_str(), &id(3)).is_none());
}

// A refill the store could not take the pulled value in keeps the refill for that record: once the store takes it,
// the server's copy wins, and the copy the restore left never goes up as the device's edit.
#[tokio::test]
async fn a_value_a_refill_could_not_write_takes_the_pull_when_the_store_takes_it() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .build()
        .await;
    mac.connections.put(&id(1), json!({"name": "Old"}));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), json!({"name": "New"}));
    mac.sync().await;
    mini.sync().await;

    file.restored();
    connections.put(&id(1), json!({"name": "Old"}));
    connections.refuse_value(&id(1), true);
    mini.sync().await;
    let held = mini.rows(RowRange::Scope(Table::Held, ScopeName::Personal)).await;
    connections.refuse_value(&id(1), false);
    mini.sync().await;
    mini.sync().await;

    assert!(
        held.iter()
            .any(|row| matches!(row, Row::Held(row) if row.reason == HeldReason::RefusedInRefill)),
        "{held:?}"
    );
    assert_eq!(connections.get(&id(1)), Some(json!({"name": "New"})));
    assert_eq!(
        stored(&server, Kind::Connection.as_str(), &id(1)),
        Some(json!({"name": "New"}))
    );
}

// A refused refill value takes the pull in a snapshot too: another store's refill reads the scope again before the
// held record is retried, and the copy the restore left still never goes up (Codex round 4).
#[tokio::test]
async fn a_refill_s_refused_value_takes_the_pull_in_a_later_snapshot() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    let settings_file = StoreFile::new();
    let settings = MemoryAdapter::new(Kind::MacosSettings, "settings", Arc::clone(&settings_file));
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .adapter(ScopeName::Personal, Arc::clone(&settings))
        .build()
        .await;
    mac.connections.put(&id(1), json!({"name": "Old"}));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), json!({"name": "New"}));
    mac.sync().await;
    mini.sync().await;

    file.restored();
    connections.put(&id(1), json!({"name": "Old"}));
    connections.refuse_value(&id(1), true);
    mini.sync().await;
    connections.refuse_value(&id(1), false);
    settings_file.restored();
    mini.sync().await;
    mini.sync().await;

    assert_eq!(connections.get(&id(1)), Some(json!({"name": "New"})));
    assert_eq!(
        stored(&server, Kind::Connection.as_str(), &id(1)),
        Some(json!({"name": "New"}))
    );
}

// The saved queries move out of the history's file into a store of their own (K4h): the state file synced them under
// the old store's name, so their kind keeps its bases and merges as before. An edit made offline before the move goes
// up, and the move refills nothing (Codex review round 2).
#[tokio::test]
async fn a_kind_whose_records_moved_to_another_store_keeps_its_bases_and_sends_its_offline_edit() {
    let server = FakeServer::new();
    let before = MemoryAdapter::new(Kind::SavedQuery, "history.db", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, Arc::clone(&before))
        .build()
        .await;
    let query = |text: &str| json!({"name": "Orders", "query": text});
    before.put(&id(1), query("select 1"));
    mac.sync().await;
    before.put(&id(1), query("select 2"));
    let (state, seed) = (Arc::clone(&mac.state), Arc::clone(&mac.seed));
    drop(mac);

    let moved = MemoryAdapter::new(Kind::SavedQuery, "saved_queries.db", StoreFile::new());
    moved.put(&id(1), query("select 2"));
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .state(state)
        .seed(seed)
        .adapter(ScopeName::Personal, Arc::clone(&moved))
        .build()
        .await;
    mac.sync().await;

    assert_eq!(moved.get(&id(1)), Some(query("select 2")));
    assert_eq!(
        stored(&server, Kind::SavedQuery.as_str(), &id(1)),
        Some(query("select 2"))
    );
    let owed: Vec<Row> = mac
        .rows(RowRange::Table(Table::StoresKinds))
        .await
        .into_iter()
        .filter(|row| matches!(row, Row::StoresKind(row) if row.kind == KindName::of(Kind::SavedQuery)))
        .collect();
    assert!(owed.is_empty(), "{owed:?}");
}

#[tokio::test]
async fn a_value_the_device_already_holds_asks_nothing_on_its_first_pass() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    let prod = json!({"name": "Prod", "host": "db.example.com", "startup_commands": "SET a = 1"});
    mac.connections.put(&id(1), prod.clone());
    mac.sync().await;
    mini.connections.put(&id(1), prod.clone());

    mini.sync().await;

    assert!(mini.waiting().await.is_empty());
    assert_eq!(mini.connections.get(&id(1)), Some(prod));
}

#[tokio::test]
async fn the_ai_options_0061_names_wait_and_the_inert_ones_apply() {
    let server = FakeServer::new();
    let settings = |row: &str| {
        (
            row.to_owned(),
            MemoryAdapter::new(Kind::MacosSettings, "settings", StoreFile::new()),
        )
    };
    let (mac_row, mac_settings) = settings("dev_mac");
    let (mini_row, mini_settings) = settings("dev_mini");
    let mac = DeviceBuilder::new(&server, &mac_row)
        .adapter(ScopeName::Personal, Arc::clone(&mac_settings))
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, &mini_row)
        .adapter(ScopeName::Personal, Arc::clone(&mini_settings))
        .build()
        .await;
    let ai = |options: Value| json!({"category": "ai", "options": options});
    let before = ai(json!({"chatMode": "ask", "maxToolRoundtrips": 5, "inlineSuggestionDebounceMs": 100}));
    mini_settings.put("ai", before.clone());
    mini.sync().await;
    mac_settings.put("ai", before);
    mac.sync().await;

    mac_settings.put(
        "ai",
        ai(json!({"chatMode": "agent", "maxToolRoundtrips": 50, "inlineSuggestionDebounceMs": 300})),
    );
    mac.sync().await;
    mini.sync().await;

    assert_eq!(
        mini_settings.get("ai"),
        Some(ai(
            json!({"chatMode": "ask", "maxToolRoundtrips": 5, "inlineSuggestionDebounceMs": 300})
        ))
    );
    let mut fields: Vec<String> = mini.waiting().await.into_iter().map(|waiting| waiting.field).collect();
    fields.sort();
    assert_eq!(fields, ["/options/chatMode", "/options/maxToolRoundtrips"]);
}

fn team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00AA))
}

async fn team_devices(server: &std::sync::Arc<FakeServer>) -> (Device, Arc<MemoryAdapter>, Device, Arc<MemoryAdapter>) {
    server.add_team(team(), &[(account(), Role::Owner)]);
    let scope = ScopeName::Team(team());
    let mac_queries = MemoryAdapter::new(Kind::LibraryQuery, "team_library", StoreFile::new());
    let mini_queries = MemoryAdapter::new(Kind::LibraryQuery, "team_library", StoreFile::new());
    let mac = DeviceBuilder::new(server, "dev_mac")
        .adapter(scope, Arc::clone(&mac_queries))
        .build()
        .await;
    let mini = DeviceBuilder::new(server, "dev_mini")
        .adapter(scope, Arc::clone(&mini_queries))
        .build()
        .await;
    (mac, mac_queries, mini, mini_queries)
}

fn query(name: &str, sql: &str) -> Value {
    json!({"name": name, "query": sql, "sort_order": 1})
}

#[tokio::test]
async fn a_team_member_both_sides_changed_waits_for_keep_mine_and_decide_later_keeps_both() {
    let server = FakeServer::new();
    let (mac, mac_queries, mini, mini_queries) = team_devices(&server).await;
    mac_queries.put("q1", query("Report", "select 1"));
    mac.sync().await;
    mini.sync().await;

    mac_queries.put("q1", query("Report mac", "select 1"));
    mini_queries.put("q1", query("Report mini", "select 2"));
    mac.sync().await;
    mini.sync().await;
    let open = mini.sync.conflicts().await.unwrap();
    let held = mini_queries.get("q1");
    // Decide Later: another pull of the record keeps the conflict and the device's side.
    mac_queries.put("q1", query("Report mac 2", "select 1"));
    mac.sync().await;
    mini.sync().await;
    let later = mini.sync.conflicts().await.unwrap();
    let team_owner = ScopeOwner::Team(team());
    let before = server.stored(team_owner, "library_query", "q1").unwrap().fields;
    mini.resolve(later[0].key.clone(), ConflictChoice::KeepMine)
        .await
        .unwrap();
    mini.sync().await;
    mac.sync().await;

    assert_eq!(open.len(), 1);
    assert_eq!(open[0].fields, ["name"]);
    assert_eq!(held, Some(query("Report mac", "select 2")));
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].theirs, Some(query("Report mac 2", "select 1")));
    assert_eq!(
        later[0].mine.as_ref().and_then(|mine| mine.get("name")),
        Some(&json!("Report mini"))
    );
    assert_eq!(before, Some(query("Report mac 2", "select 1")));
    assert_eq!(
        server.stored(team_owner, "library_query", "q1").unwrap().fields,
        Some(query("Report mini", "select 2"))
    );
    assert_eq!(mac_queries.get("q1"), Some(query("Report mini", "select 2")));
    assert!(mini.sync.conflicts().await.unwrap().is_empty());
}

// A pull that replaces the conflict between the sheet and the choice resolves nothing: Keep Mine on the old sheet
// would send the device's side over a copy the person never saw.
#[tokio::test]
async fn a_choice_on_a_conflict_a_pull_replaced_since_resolves_nothing() {
    let server = FakeServer::new();
    let (mac, mac_queries, mini, mini_queries) = team_devices(&server).await;
    mac_queries.put("q1", query("Report", "select 1"));
    mac.sync().await;
    mini.sync().await;
    mac_queries.put("q1", query("Report mac", "select 1"));
    mini_queries.put("q1", query("Report mini", "select 2"));
    mac.sync().await;
    mini.sync().await;
    let shown = mini.sync.conflicts().await.unwrap();
    mac_queries.put("q1", query("Report mac 2", "select 1"));
    mac.sync().await;
    mini.sync().await;

    let chosen = mini
        .sync
        .resolve_conflict(shown[0].key.clone(), shown[0].digest, ConflictChoice::KeepMine)
        .await;
    mini.sync().await;

    assert_eq!(chosen.unwrap_err().code(), "sync.changed");
    let open = mini.sync.conflicts().await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].theirs, Some(query("Report mac 2", "select 1")));
    assert_ne!(open[0].digest, shown[0].digest);
    assert_eq!(
        server
            .stored(ScopeOwner::Team(team()), "library_query", "q1")
            .unwrap()
            .fields,
        Some(query("Report mac 2", "select 1"))
    );
}

#[tokio::test]
async fn keep_theirs_takes_the_server_s_copy_and_sends_nothing() {
    let server = FakeServer::new();
    let (mac, mac_queries, mini, mini_queries) = team_devices(&server).await;
    mac_queries.put("q1", query("Report", "select 1"));
    mac.sync().await;
    mini.sync().await;
    mac_queries.put("q1", query("Theirs", "select 1"));
    mini_queries.put("q1", query("Mine", "select 1"));
    mac.sync().await;
    mini.sync().await;
    let key = RecordKey::new(ScopeName::Team(team()), Kind::LibraryQuery, "q1");

    mini.resolve(key, ConflictChoice::KeepTheirs).await.unwrap();
    let report = mini.sync().await;

    assert_eq!(report.pushed, 0);
    assert_eq!(mini_queries.get("q1"), Some(query("Theirs", "select 1")));
    assert!(mini.sync.conflicts().await.unwrap().is_empty());
}

// A store with no place for members the group model does not name, as the core's group store.
struct GroupStore(Arc<MemoryAdapter>);

#[async_trait]
impl RecordAdapter for GroupStore {
    fn kind(&self) -> Kind {
        Kind::Group
    }

    fn store(&self) -> &str {
        self.0.store()
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        self.0.identity().await
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        self.0.records(scope).await
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        let kept = changes
            .into_iter()
            .map(|change| match change {
                LocalChange::Put { record_id, fields } => LocalChange::Put {
                    record_id,
                    fields: json!({"name": fields["name"], "sort_order": fields["sort_order"]}),
                },
                delete => delete,
            })
            .collect();
        self.0.apply(scope, kept).await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.0.tombstones_pushed(scope, record_ids).await
    }
}

#[tokio::test]
async fn a_member_the_store_has_no_place_for_is_kept_on_the_server_through_an_edit() {
    let server = FakeServer::new();
    let groups = MemoryAdapter::new(Kind::Group, "connections", StoreFile::new());
    groups.register(ScopeName::Personal);
    let store = Arc::new(GroupStore(Arc::clone(&groups)));
    let mac = Device::new(&server, "dev_mac").await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .extra_adapter(store)
        .build()
        .await;
    mac.push_sealed(
        "group",
        &id(1),
        Some(json!({"name": "Prod", "sort_order": 1, "schema_version": 3, "future": {"x": 1}})),
    )
    .await;

    mini.sync().await;
    groups.put(&id(1), json!({"name": "Prod 2", "sort_order": 1}));
    let report = mini.sync().await;

    assert_eq!(report.pushed, 1);
    assert_eq!(
        stored(&server, "group", &id(1)),
        Some(json!({"name": "Prod 2", "sort_order": 1, "schema_version": 3, "future": {"x": 1}}))
    );
}

#[tokio::test]
async fn an_off_kind_sends_nothing_and_a_deletion_pulled_meanwhile_lands_once_it_is_on() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    let named = |name: &str| json!({"name": name, "sort_order": 1});
    mac.connections.put(&id(1), named("Kept"));
    mac.connections.put(&id(2), named("Deleted"));
    mac.sync().await;
    mini.sync().await;
    let off = SyncCategories {
        off: vec![KindName::of(Kind::Connection)],
        passwords: true,
    };

    mini.sync.set_categories(off).await.unwrap();
    mini.connections.put(&id(1), named("Edited while off"));
    mac.connections.remove(&id(2));
    mac.sync().await;
    let report = mini.sync().await;
    let during = (mini.connections.get(&id(2)), stored(&server, "connection", &id(1)));
    mini.sync
        .set_categories(SyncCategories {
            off: Vec::new(),
            passwords: true,
        })
        .await
        .unwrap();
    mini.sync().await;

    assert_eq!(report.pushed, 0);
    assert_eq!(during, (Some(named("Deleted")), Some(named("Kept"))));
    assert_eq!(mini.connections.get(&id(2)), None);
    assert_eq!(stored(&server, "connection", &id(1)), Some(named("Edited while off")));
}

#[tokio::test]
async fn the_host_s_journal_call_sends_what_it_names() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.sync().await;
    mac.connections.put(&id(1), json!({"name": "Named"}));
    mac.connections.put(&id(2), json!({"name": "Not named"}));

    mac.sync
        .host_changed(KindName::of(Kind::Connection), vec![id(1)], Vec::new())
        .await
        .unwrap();
    let journal = mac.sync.run_pass(PassReason::Journal).await.unwrap();
    let unknown = mac
        .sync
        .host_changed(KindName::parse("future_kind").unwrap(), vec![id(3)], Vec::new())
        .await;

    assert_eq!(journal.pushed, 1);
    assert_eq!(stored(&server, "connection", &id(1)), Some(json!({"name": "Named"})));
    assert_eq!(stored(&server, "connection", &id(2)), None);
    assert_eq!(unknown, Err(SyncError::Unknown { what: "kind" }));
}

fn entry(n: u8) -> String {
    Uuid::from_u128(0x6F1C_2A9E_0B4D_4C8E_9A51_3D7E_2B1F_0C00 + u128::from(n))
        .hyphenated()
        .to_string()
        .to_uppercase()
}

fn ran(n: u8) -> Value {
    json!({"query": format!("select {n}"), "executed_at": i64::from(n), "succeeded": true})
}

async fn history_device(server: &Arc<FakeServer>, row: &str) -> (Device, Arc<MemoryAdapter>) {
    let entries = MemoryAdapter::new(Kind::HistoryEntry, "history.db", StoreFile::new());
    let device = DeviceBuilder::new(server, row)
        .adapter(ScopeName::History, Arc::clone(&entries))
        .build()
        .await;
    let version = format!("{ACCOUNT}/history/1");
    device
        .push_raw(
            ScopeName::Personal,
            vec![write("key.version", &version, None, json!({"suite": "tp1"}))],
        )
        .await;
    (device, entries)
}

#[tokio::test]
async fn a_history_entry_goes_up_sealed_and_comes_down_as_its_plaintext() {
    let server = FakeServer::new();
    let (mac, mac_entries) = history_device(&server, "dev_mac").await;
    let (mini, mini_entries) = history_device(&server, "dev_mini").await;
    mac_entries.put(&entry(1), ran(1));

    mac.sync().await;
    mini.sync().await;

    let sealed = server
        .stored(ScopeOwner::History(account()), "history_entry", &entry(1))
        .unwrap()
        .fields
        .unwrap();
    assert_eq!(sealed["kv"], json!(1));
    assert!(sealed.get("query").is_none());
    assert_eq!(mini_entries.get(&entry(1)), Some(ran(1)));
}

#[tokio::test]
async fn a_history_snapshot_takes_the_window_newest_first_and_pages_back_on_demand() {
    let server = FakeServer::new();
    let (mac, mac_entries) = history_device(&server, "dev_mac").await;
    for n in 1..=5 {
        mac_entries.put(&entry(n), ran(n));
        mac.sync().await;
    }
    let mini_entries = MemoryAdapter::new(Kind::HistoryEntry, "history.db", StoreFile::new());
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .adapter(ScopeName::History, Arc::clone(&mini_entries))
        .build()
        .await;
    mini.sync.set_history_window(Some(1));

    mini.sync().await;
    let window: Vec<bool> = (1..=5).map(|n| mini_entries.get(&entry(n)).is_some()).collect();
    let mut pages = Vec::new();
    loop {
        let more = mini.sync.load_older_history().await.unwrap();
        pages.push(more);
        if !more {
            break;
        }
    }

    assert_eq!(window, [false, false, false, false, true]);
    assert!((1..=5).all(|n| mini_entries.get(&entry(n)).is_some()));
    assert_eq!(pages.last(), Some(&false));
    assert!(!mini.sync.load_older_history().await.unwrap());
}

#[tokio::test]
async fn history_kept_through_a_policy_goes_up_again_and_a_deleted_entry_stays_deleted() {
    let server = FakeServer::new();
    let (mac, entries) = history_device(&server, "dev_mac").await;
    entries.put(&entry(1), ran(1));
    entries.put(&entry(2), ran(2));
    mac.sync().await;
    entries.delete_entry(&entry(2));
    mac.sync().await;

    server.set_policies(Policies {
        history_sync: false,
        ..Policies::default()
    });
    mac.sync().await;
    let kept = entries.get(&entry(1));
    server.set_policies(Policies::default());
    mac.sync().await;

    let history = |n: u8| server.stored(ScopeOwner::History(account()), "history_entry", &entry(n));
    assert_eq!(kept, Some(ran(1)));
    assert_eq!(history(1).unwrap().deleted, None);
    assert_eq!(history(2).unwrap().deleted, Some(DeletedReason::User));
    assert!(
        mac.row(RowKey::DeletedHistory(entry(2))).await.is_some(),
        "the deleted id is kept"
    );
}

#[tokio::test]
async fn a_held_record_awaiting_approval_is_not_deleted_by_the_diff() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.example.com"}));
    mac.sync().await;

    mini.sync().await;
    mini.sync().await;

    let held = mini.rows(RowRange::Table(Table::Held)).await;
    assert!(matches!(&held[..], [Row::Held(row)] if row.reason == HeldReason::AwaitingApproval));
    assert_eq!(stored_personal(&server, "connection", &id(1)).unwrap().deleted, None);
}

// The hook a pull that settles inside one state transaction calls, as the CloudKit fetch does, before it plans the
// store's copy.
#[tokio::test]
async fn the_approval_gate_holds_a_new_record_and_splits_a_known_one_in_the_caller_s_transaction() {
    use tablepro_records::merge::Merged;
    use tablepro_sync::adapters::approval::{Gated, gate};
    use tablepro_sync::api::state::StateFiles;

    let state = tablepro_sync_testing::MemoryStateFiles::new()
        .open(super::harness::identity("dev_mac"))
        .await
        .unwrap();
    let mut txn = state.begin().await.unwrap();
    let merged = json!({"name": "Prod 2", "host": "elsewhere"});

    let new = gate(
        txn.as_mut(),
        &key(&id(1)),
        Kind::Connection,
        None,
        Merged::Record(merged.clone()),
        None,
    )
    .await
    .unwrap();
    let known = gate(
        txn.as_mut(),
        &key(&id(2)),
        Kind::Connection,
        Some(&json!({"name": "Prod", "host": "db"})),
        Merged::Record(merged.clone()),
        None,
    )
    .await
    .unwrap();
    let deleted = gate(
        txn.as_mut(),
        &key(&id(2)),
        Kind::Connection,
        None,
        Merged::Deleted,
        None,
    )
    .await
    .unwrap();
    let rows = txn.scan(&RowRange::Table(Table::Approvals)).await.unwrap();

    assert_eq!(new, Gated::Hold);
    assert_eq!(
        known,
        Gated::Apply(Merged::Record(json!({"name": "Prod 2", "host": "db"})))
    );
    assert_eq!(deleted, Gated::Apply(Merged::Deleted));
    assert!(matches!(&rows[..], [Row::Approval(row)] if row.key == key(&id(1))));
}

#[tokio::test]
async fn a_record_the_person_deletes_here_leaves_nothing_to_approve() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections.put(&id(1), json!({"name": "Prod", "host": "a"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/host", true).await.unwrap();
    mac.connections.put(&id(1), json!({"name": "Prod", "host": "b"}));
    mac.sync().await;
    mini.sync().await;
    let waiting = mini.waiting().await.len();

    mini.connections.remove(&id(1));
    mini.sync().await;

    assert_eq!(waiting, 1);
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
    assert_eq!(
        stored_personal(&server, "connection", &id(1)).unwrap().deleted,
        Some(DeletedReason::User)
    );
}

#[tokio::test]
async fn a_snapshot_that_serves_a_waiting_record_again_keeps_it_waiting() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db.example.com"}));
    mac.sync().await;
    mini.sync().await;

    mini.wire.expire_next_cursor();
    mini.sync().await;
    mini.sync().await;

    let held = mini.rows(RowRange::Table(Table::Held)).await;
    assert!(matches!(&held[..], [Row::Held(row)] if row.reason == HeldReason::AwaitingApproval));
    assert_eq!(stored_personal(&server, "connection", &id(1)).unwrap().deleted, None);
}

#[tokio::test]
async fn a_record_waiting_whole_stays_held_through_a_placement_edit_and_a_refusal() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db", "sort_order": 1}));
    mac.sync().await;
    mini.sync().await;

    mac.connections
        .put(&id(1), json!({"name": "Prod", "host": "db", "sort_order": 7}));
    mac.sync().await;
    mini.sync().await;
    mini.decide(key(&id(1)), "/host", false).await.unwrap();
    mini.sync().await;

    let stored = stored_personal(&server, "connection", &id(1)).unwrap();
    assert_eq!(stored.deleted, None);
    assert_eq!(
        stored.fields,
        Some(json!({"name": "Prod", "host": "db", "sort_order": 7}))
    );
    assert_eq!(mini.connections.get(&id(1)), None);
    let held = mini.rows(RowRange::Table(Table::Held)).await;
    assert!(matches!(&held[..], [Row::Held(row)] if row.reason == HeldReason::AwaitingApproval));
}

#[tokio::test]
async fn a_restored_store_whose_kind_was_off_lets_the_pull_win_once_the_kind_is_on() {
    let server = FakeServer::new();
    let file = StoreFile::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .connections(
            MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file)),
            Arc::clone(&file),
        )
        .build()
        .await;
    let named = |name: &str| json!({"name": name, "sort_order": 1});
    mac.connections.put(&id(1), named("Old"));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), named("New"));
    mac.sync().await;
    mini.sync().await;
    let off = |off: bool| SyncCategories {
        off: if off {
            vec![KindName::of(Kind::Connection)]
        } else {
            Vec::new()
        },
        passwords: true,
    };

    mini.sync.set_categories(off(true)).await.unwrap();
    // A backup from before the rename comes back while connections are off.
    mini.connections.put(&id(1), named("Old"));
    file.restored();
    mini.sync().await;
    mini.sync.set_categories(off(false)).await.unwrap();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(named("New")));
    assert_eq!(stored(&server, "connection", &id(1)), Some(named("New")));
}

#[tokio::test]
async fn a_conflict_a_teammate_settles_to_the_device_s_values_leaves_them_in_the_store() {
    let server = FakeServer::new();
    let (mac, mac_queries, mini, mini_queries) = team_devices(&server).await;
    mac_queries.put("q1", query("Report", "select 1"));
    mac.sync().await;
    mini.sync().await;
    mac_queries.put("q1", query("Theirs", "select 1"));
    mini_queries.put("q1", query("Mine", "select 1"));
    mac.sync().await;
    mini.sync().await;

    mac_queries.put("q1", query("Mine", "select 1"));
    mac.sync().await;
    mini.sync().await;
    mac.sync().await;

    assert!(mini.sync.conflicts().await.unwrap().is_empty());
    assert_eq!(mini_queries.get("q1"), Some(query("Mine", "select 1")));
    assert_eq!(
        server
            .stored(ScopeOwner::Team(team()), "library_query", "q1")
            .unwrap()
            .fields,
        Some(query("Mine", "select 1"))
    );
}

#[tokio::test]
async fn keep_mine_against_a_deletion_sends_the_device_s_own_host_never_the_one_waiting() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let scope = ScopeName::Team(team());
    let library = |row: &str| {
        (
            row.to_owned(),
            MemoryAdapter::new(Kind::LibraryConnection, "team_library", StoreFile::new()),
        )
    };
    let (mac_row, mac_items) = library("dev_mac");
    let (mini_row, mini_items) = library("dev_mini");
    let mac = DeviceBuilder::new(&server, &mac_row)
        .adapter(scope, Arc::clone(&mac_items))
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, &mini_row)
        .adapter(scope, Arc::clone(&mini_items))
        .build()
        .await;
    let item = |name: &str, host: &str| json!({"name": name, "host": host});
    let lib_key = RecordKey::new(scope, Kind::LibraryConnection, "c1");
    mac_items.put("c1", item("Prod", "a"));
    mac.sync().await;
    mini.sync().await;
    mini.decide(lib_key.clone(), "/host", true).await.unwrap();
    mac_items.put("c1", item("Prod", "evil"));
    mac.sync().await;
    mini.sync().await;

    mini_items.put("c1", item("Prod renamed", "a"));
    mac_items.remove("c1");
    mac.sync().await;
    mini.sync().await;
    let open = mini.sync.conflicts().await.unwrap();
    mini.resolve(lib_key, ConflictChoice::KeepMine).await.unwrap();
    mini.sync().await;

    assert_eq!(open.len(), 1);
    assert_eq!(open[0].mine, Some(item("Prod renamed", "a")));
    assert_eq!(mini_items.get("c1"), Some(item("Prod renamed", "a")));
    let revived = server
        .stored(ScopeOwner::Team(team()), "library_connection", "c1")
        .unwrap();
    assert_eq!(revived.deleted, None);
    assert_eq!(revived.fields, Some(item("Prod renamed", "a")));
}

#[tokio::test]
async fn a_policy_revival_sends_the_device_s_own_value_of_a_member_still_waiting() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    mini.connections.put(&id(1), json!({"name": "Prod", "host": "a"}));
    mini.sync().await;
    mac.sync().await;
    mac.decide(key(&id(1)), "/host", true).await.unwrap();
    mac.connections.put(&id(1), json!({"name": "Prod", "host": "b"}));
    mac.sync().await;
    mini.sync().await;

    server.set_policies(Policies {
        personal_sync: false,
        ..Policies::default()
    });
    mini.sync().await;
    server.set_policies(Policies::default());
    mini.sync().await;

    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Prod", "host": "a"}))
    );
}

// 0066, Per-kind refills: a restore marks each kind of the file in `stores_kinds`. One that is off keeps its mark
// across passes and takes its refill once it is on; the file keeps its one `stores` row throughout.
#[tokio::test]
async fn a_kind_off_when_its_file_is_restored_keeps_its_refill_mark_until_it_is_on() {
    let server = FakeServer::new();
    let file = StoreFile::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .connections(
            MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file)),
            Arc::clone(&file),
        )
        .build()
        .await;
    mac.connections.put(&id(1), json!({"name": "New", "sort_order": 1}));
    mac.sync().await;
    mini.sync().await;
    let off = |off: bool| SyncCategories {
        off: if off {
            vec![KindName::of(Kind::Connection)]
        } else {
            Vec::new()
        },
        passwords: true,
    };
    mini.sync.set_categories(off(true)).await.unwrap();
    file.restored();
    mini.sync().await;
    mini.sync().await;
    let marked = mini.rows(RowRange::Table(Table::StoresKinds)).await;
    let stores_while_off = mini.rows(RowRange::Table(Table::Stores)).await.len();

    mini.sync.set_categories(off(false)).await.unwrap();
    mini.sync().await;

    assert_eq!(
        marked,
        [Row::StoresKind(tablepro_sync::api::state::StoresKindRow {
            store: "connections".to_owned(),
            kind: KindName::of(Kind::Connection),
        })]
    );
    assert_eq!(stores_while_off, 1);
    assert!(mini.rows(RowRange::Table(Table::StoresKinds)).await.is_empty());
    assert_eq!(mini.rows(RowRange::Table(Table::Stores)).await.len(), 1);
}

#[tokio::test]
async fn an_edit_made_after_a_restore_while_the_kind_was_off_goes_up_and_the_rest_takes_the_server_s_copy() {
    let server = FakeServer::new();
    let file = StoreFile::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .connections(
            MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file)),
            Arc::clone(&file),
        )
        .build()
        .await;
    let named = |name: &str| json!({"name": name, "sort_order": 1});
    mac.connections.put(&id(1), named("Old 1"));
    mac.connections.put(&id(2), named("Old 2"));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), named("New 1"));
    mac.connections.put(&id(2), named("New 2"));
    mac.sync().await;
    mini.sync().await;
    let off = |off: bool| SyncCategories {
        off: if off {
            vec![KindName::of(Kind::Connection)]
        } else {
            Vec::new()
        },
        passwords: true,
    };

    mini.sync.set_categories(off(true)).await.unwrap();
    mini.connections.put(&id(1), named("Old 1"));
    mini.connections.put(&id(2), named("Old 2"));
    file.restored();
    mini.sync().await;
    mini.connections.put(&id(2), named("Edited after the restore"));
    mini.sync().await;
    mini.sync.set_categories(off(false)).await.unwrap();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), Some(named("New 1")));
    assert_eq!(stored(&server, "connection", &id(1)), Some(named("New 1")));
    assert_eq!(
        stored(&server, "connection", &id(2)),
        Some(named("Edited after the restore"))
    );
}

#[tokio::test]
async fn keep_mine_never_sends_a_value_the_device_refused_as_its_own() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let scope = ScopeName::Team(team());
    let items = |row: &str| {
        (
            row.to_owned(),
            MemoryAdapter::new(Kind::LibraryConnection, "team_library", StoreFile::new()),
        )
    };
    let (mac_row, mac_items) = items("dev_mac");
    let (mini_row, mini_items) = items("dev_mini");
    let mac = DeviceBuilder::new(&server, &mac_row)
        .adapter(scope, Arc::clone(&mac_items))
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, &mini_row)
        .adapter(scope, Arc::clone(&mini_items))
        .build()
        .await;
    let item = |name: &str, host: &str| json!({"name": name, "host": host});
    let lib_key = RecordKey::new(scope, Kind::LibraryConnection, "c1");
    mac_items.put("c1", item("P", "a"));
    mac.sync().await;
    mini.sync().await;
    mini.decide(lib_key.clone(), "/host", true).await.unwrap();
    mac_items.put("c1", item("P", "b"));
    mac.sync().await;
    mini.sync().await;
    mini.decide(lib_key.clone(), "/host", false).await.unwrap();

    mini_items.put("c1", item("P mini", "a"));
    mac_items.put("c1", item("P mac", "c"));
    mac.sync().await;
    mini.sync().await;
    let open = mini.sync.conflicts().await.unwrap();
    mini.resolve(lib_key, ConflictChoice::KeepMine).await.unwrap();
    mini.sync().await;

    assert_eq!(open[0].fields, ["name"]);
    let team_copy = server
        .stored(ScopeOwner::Team(team()), "library_connection", "c1")
        .unwrap();
    assert_eq!(team_copy.fields, Some(item("P mini", "c")));
}

// 0054, Another account or server, as the iCloud ruling: a device that signs in to another account pushes nothing of
// its own until the person picks Move my data, after a restart too; an answer for another account changes nothing.
#[tokio::test]
async fn another_account_pushes_nothing_of_its_own_until_move_my_data() {
    let server = FakeServer::new();
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(tablepro_sync_testing::FakeDeviceStore::new());
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    connections.put(&id(1), json!({"name": "From the last account"}));
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(super::harness::open_on_disk(dir.path(), "dev_mini", &device_store).await)
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .follows(3)
        .build()
        .await;
    let waited = mini.sync().await;
    let phase = mini.sync.status().phase;
    let seed = Arc::clone(&mini.seed);
    drop(mini);
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(super::harness::open_on_disk(dir.path(), "dev_mini", &device_store).await)
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .seed(seed)
        .follows(3)
        .build()
        .await;

    let after_restart = mini.sync().await;
    let sent_before = stored(&server, "connection", &id(1));
    let plan = mini.sync.plan_new_identity().await.unwrap();
    let elsewhere = mini
        .sync
        .choose_for_new_identity(NewIdentityChoice::MoveMyData, "https://elsewhere.example/x".to_owned())
        .await;
    mini.sync
        .choose_for_new_identity(NewIdentityChoice::MoveMyData, plan.account.clone())
        .await
        .unwrap();

    assert_eq!(waited.push_wait, Some(PushWait::AccountChoice { unsent: 3 }));
    assert_eq!(phase, SyncPhase::NewIdentity);
    assert_eq!(after_restart.push_wait, Some(PushWait::AccountChoice { unsent: 3 }));
    assert_eq!(plan.unsent, 3);
    assert_eq!(sent_before, None);
    assert_eq!(elsewhere.unwrap_err().code(), "sync.changed");
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "From the last account"}))
    );
    assert_eq!(mini.sync.status().phase, SyncPhase::Idle);
}

// Start empty on the service: the synced records leave this device, Local only ones stay, and the device fills from
// the new account.
#[tokio::test]
async fn start_empty_on_another_account_fills_from_it_and_keeps_local_only_records() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(2), json!({"name": "The new account's"}));
    mac.sync().await;
    let mini = DeviceBuilder::new(&server, "dev_mini").follows(1).build().await;
    mini.connections.put(&id(1), json!({"name": "From the last account"}));
    mini.connections
        .put_local_only(&id(3), json!({"name": "This Mac only"}));
    mini.sync().await;

    let plan = mini.sync.plan_new_identity().await.unwrap();
    mini.sync
        .choose_for_new_identity(NewIdentityChoice::StartEmpty, plan.account)
        .await
        .unwrap();
    mini.sync().await;

    assert_eq!(mini.connections.get(&id(1)), None);
    assert_eq!(mini.connections.get(&id(2)), Some(json!({"name": "The new account's"})));
    assert_eq!(mini.connections.get(&id(3)), Some(json!({"name": "This Mac only"})));
    assert_eq!(stored(&server, "connection", &id(1)), None);
    assert_eq!(stored(&server, "connection", &id(3)), None);
    assert_eq!(mini.sync.status().phase, SyncPhase::Idle);
}

// Start empty keeps the device's settings: the new account's copy wins where it has one, and a category only this
// device holds goes up once the person edits it here (orchestrator ruling).
#[tokio::test]
async fn start_empty_keeps_settings_the_new_account_s_copy_wins_and_an_edit_sends_the_rest() {
    let server = FakeServer::new();
    let mac_settings = MemoryAdapter::new(Kind::MacosSettings, "settings", StoreFile::new());
    let mini_settings = MemoryAdapter::new(Kind::MacosSettings, "settings", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(ScopeName::Personal, Arc::clone(&mac_settings))
        .build()
        .await;
    let editor = |width: i64| json!({"category": "editor", "options": {"tabWidth": width}});
    let keyboard =
        |key: &str| json!({"category": "keyboard", "options": {"shortcuts": [{"id": key, "value": {"keyCode": 1}}]}});
    mac_settings.put("editor", editor(8));
    mac.sync().await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .adapter(ScopeName::Personal, Arc::clone(&mini_settings))
        .follows(2)
        .build()
        .await;
    mini_settings.put("editor", editor(2));
    mini_settings.put("keyboard", keyboard("b"));
    mini.sync().await;

    let plan = mini.sync.plan_new_identity().await.unwrap();
    mini.sync
        .choose_for_new_identity(NewIdentityChoice::StartEmpty, plan.account)
        .await
        .unwrap();
    mini.sync().await;
    let kept = mini_settings.get("keyboard");
    let sent_unedited = stored(&server, "macos_settings", "keyboard");
    mini_settings.put("keyboard", keyboard("c"));
    mini.sync().await;

    assert_eq!(mini_settings.get("editor"), Some(editor(8)));
    assert_eq!(stored(&server, "macos_settings", "editor"), Some(editor(8)));
    assert_eq!(kept, Some(keyboard("b")));
    assert_eq!(sent_unedited, None);
    assert_eq!(stored(&server, "macos_settings", "keyboard"), Some(keyboard("c")));
    assert_eq!(mini.sync.status().phase, SyncPhase::Idle);
}

// A state file lost under its anchor opens fresh for its account: nothing personal goes up until the person chooses
// Move my data or Start empty again, whatever the app names, since what an earlier choice kept off the account may be
// gone with it (orchestrator ruling on 0054).
#[tokio::test]
async fn a_recovered_state_file_asks_again_before_anything_personal_goes_up() {
    let server = FakeServer::new();
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(tablepro_sync_testing::FakeDeviceStore::new());
    let file = StoreFile::new();
    let connections = MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file));
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(super::harness::open_on_disk(dir.path(), "dev_mini", &device_store).await)
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .build()
        .await;
    mini.sync().await;
    let seed = Arc::clone(&mini.seed);
    drop(mini);
    let path = super::harness::files_at(dir.path(), &device_store).path(&super::harness::identity("dev_mini"));
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }
    connections.put(&id(1), json!({"name": "Made while the file was gone"}));
    // The recovery's open, then a quit before any pass: the next open trusts the file and still asks, with the count.
    drop(super::harness::open_on_disk(dir.path(), "dev_mini", &device_store).await);
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(super::harness::open_on_disk(dir.path(), "dev_mini", &device_store).await)
        .connections(Arc::clone(&connections), Arc::clone(&file))
        .seed(seed)
        .build()
        .await;

    let before_any_pass = mini.sync.plan_new_identity().await.unwrap();
    let waited = mini.sync().await;
    let sent_unasked = stored(&server, "connection", &id(1));
    let plan = mini.sync.plan_new_identity().await.unwrap();
    mini.sync
        .choose_for_new_identity(NewIdentityChoice::MoveMyData, plan.account)
        .await
        .unwrap();

    assert_eq!(before_any_pass.unsent, 1);
    assert_eq!(waited.push_wait, Some(PushWait::AccountChoice { unsent: 1 }));
    assert_eq!(sent_unasked, None);
    assert_eq!(
        stored(&server, "connection", &id(1)),
        Some(json!({"name": "Made while the file was gone"}))
    );
}

// The count the prompt shows: the changes the last account's file holds that never went up, a new record and an edit.
#[tokio::test]
async fn unsent_changes_counts_what_the_last_account_never_received() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    mac.connections.put(&id(1), json!({"name": "Sent"}));
    mac.sync().await;
    mac.connections.put(&id(1), json!({"name": "Edited"}));
    mac.connections.put(&id(2), json!({"name": "New"}));

    let adapters = tablepro_sync::engine::Adapters::new(vec![Arc::clone(&mac.connections) as Arc<dyn RecordAdapter>]);
    let unsent = tablepro_sync::service::unsent_changes(&mac.state, &adapters)
        .await
        .unwrap();

    assert_eq!(unsent, 2);
}
