// The approval queue as a review lists and decides it (0044, Fields a pull applies only with approval; 0066, Rules), in
// team scopes only (0114, Approvals): one entry per record with its waiting values, decisions per value and per record,
// the status while values wait, and the signal the app refreshes on. The personal scope takes a pulled change on pull,
// and the rows a build before 0114 left there go. The devices keep their state in the on-disk file, as the apps do.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use tablepro_core::TlsMode;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_storage::EngineNames;
use tablepro_sync::adapters::library::{DriverNames, team_bundle, team_connection};
use tablepro_sync::api::control::{SyncControl, SyncPhase, approval_digest};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{DeviceRowId, KindName, RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{ApprovalDecision, ApprovalRow, HeldReason, HeldRow, Row, RowKey, RowRange, Table};
use tablepro_sync::api::transport::PulledRecord;
use tablepro_sync::engine::EngineEvents;
use tablepro_sync_testing::service::ScopeOwner;
use tablepro_sync_testing::{FakeDeviceStore, FakeServer};
use uuid::Uuid;

use super::harness::{
    Device, DeviceBuilder, KeyLog, MemoryAdapter, StoreFile, account, id, open_on_disk, stored_personal,
};

fn team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00B4))
}

fn team_server() -> Arc<FakeServer> {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    server
}

fn key(record: &str) -> RecordKey {
    RecordKey::new(ScopeName::Team(team()), Kind::LibraryConnection, record)
}

fn stored(server: &FakeServer, record: &str) -> Option<Value> {
    server
        .stored(ScopeOwner::Team(team()), "library_connection", record)
        .and_then(|record| record.fields)
}

fn prod() -> Value {
    json!({
        "name": "Prod",
        "type": "PostgreSQL",
        "host": "db.example.com",
        "port": 5432,
        "database": "shop",
        "username": "app"
    })
}

#[derive(Default)]
struct Heard {
    approvals: AtomicUsize,
}

impl EngineEvents for Heard {
    fn status_changed(&self) {}

    fn keys_changed(&self) {}

    fn approvals_changed(&self) {
        self.approvals.fetch_add(1, Ordering::SeqCst);
    }
}

impl Heard {
    fn approvals(&self) -> usize {
        self.approvals.load(Ordering::SeqCst)
    }
}

// A team member whose state file is on disk, as the apps keep it. Its `connections` are the team's.
async fn on_disk(server: &Arc<FakeServer>, row: &str, dir: &tempfile::TempDir) -> Device {
    let device_store = Arc::new(FakeDeviceStore::new());
    DeviceBuilder::new(server, row)
        .team_library(team())
        .state(open_on_disk(dir.path(), row, &device_store).await)
        .build()
        .await
}

async fn held(device: &Device) -> Vec<(String, HeldReason)> {
    device
        .rows(RowRange::Table(Table::Held))
        .await
        .into_iter()
        .filter_map(|row| match row {
            Row::Held(row) => Some((row.key.record_id, row.reason)),
            _ => None,
        })
        .collect()
}

// E2E F14: a Mac approved after its first pull takes the person's own connections on the pass after its approval, with
// nothing to review.
#[tokio::test]
async fn a_device_approved_after_its_first_pull_takes_the_person_s_connections_with_nothing_to_review() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let staging = json!({"name": "Staging", "type": "SQLite", "database": "/data/staging.sqlite"});
    let personal_prod = json!({"name": "Prod", "host": "db.example.com", "startup_commands": "SET search_path = shop"});
    mac.connections.put(&id(1), personal_prod.clone());
    mac.connections.put(&id(2), staging.clone());
    mac.sync().await;
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .state(open_on_disk(dir.path(), "dev_mini", &device_store).await)
        .keys(Arc::new(KeyLog::waiting_for_approval()))
        .unapproved()
        .build()
        .await;

    mini.sync().await;
    let before = mini.connections.get(&id(1));
    server.approve(&DeviceRowId("dev_mini".to_owned()), mini.seed.public().unwrap().0);
    mini.keys.approved();
    let pass = mini.sync().await;
    let status = mini.sync.status();

    assert_eq!(before, None);
    assert_eq!(mini.connections.get(&id(1)), Some(personal_prod));
    assert_eq!(mini.connections.get(&id(2)), Some(staging));
    assert!(held(&mini).await.is_empty());
    assert!(mini.sync.approvals().await.unwrap().is_empty());
    assert_eq!((status.waiting_approvals, status.phase), (0, SyncPhase::Idle));
    assert_eq!(pass.pushed, 0);
}

// 0114: in one pass a personal host change lands with nothing to ask, while a team connection's host change waits.
#[tokio::test]
async fn a_personal_host_change_lands_while_a_team_host_change_waits_in_the_same_pass() {
    let server = team_server();
    let device = |row: &'static str| {
        let server = Arc::clone(&server);
        async move {
            let library = MemoryAdapter::new(Kind::LibraryConnection, "team_library", StoreFile::new());
            let device = DeviceBuilder::new(&server, row)
                .adapter(ScopeName::Team(team()), Arc::clone(&library))
                .build()
                .await;
            (device, library)
        }
    };
    let (mac, mac_library) = device("dev_mac").await;
    let (mini, mini_library) = device("dev_mini").await;
    let at = |host: &str| json!({"name": "Prod", "host": host});
    mac.connections.put(&id(1), at("db.internal"));
    mac_library.put("c1", at("db.internal"));
    mac.sync().await;
    mini.sync().await;
    mini.decide_record("c1", true).await;
    mac.connections.put(&id(1), at("elsewhere.example.com"));
    mac_library.put("c1", at("elsewhere.example.com"));
    mac.sync().await;

    mini.sync().await;
    let waiting = mini.waiting().await;
    let status = mini.sync.status();

    assert_eq!(mini.connections.get(&id(1)), Some(at("elsewhere.example.com")));
    assert_eq!(mini_library.get("c1"), Some(at("db.internal")));
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].key, key("c1"));
    assert_eq!(
        (waiting[0].field.as_str(), &waiting[0].pulled),
        ("/host", &json!("elsewhere.example.com"))
    );
    assert_eq!((status.waiting_approvals, status.phase), (1, SyncPhase::NeedsApproval));
}

// 0114: a build before it left personal rows in a TablePro Sync file. A server that could write those values wrote them,
// so the pass drops the rows and lands nothing: the store keeps its own host, a record held whole stays off the device,
// and the diff does not read that record's absence as a deletion made here.
#[tokio::test]
async fn personal_rows_an_earlier_build_left_go_and_nothing_they_held_lands() {
    let server = FakeServer::new();
    let mac = Device::new(&server, "dev_mac").await;
    let mini = Device::new(&server, "dev_mini").await;
    let at = |name: &str, host: &str| json!({"name": name, "host": host});
    mac.connections.put(&id(1), at("Prod", "db.internal"));
    mac.sync().await;
    mini.sync().await;
    mac.connections.put(&id(1), at("Prod", "elsewhere.example.com"));
    mac.connections.put(&id(2), at("Stage", "stage.example.com"));
    mac.sync().await;
    mini.sync().await;
    let Some(Row::Base(base)) = mini
        .row(RowKey::Base(RecordKey::new(
            ScopeName::Personal,
            Kind::Connection,
            id(2),
        )))
        .await
    else {
        panic!("the pull left no base");
    };
    // As a build before 0114 left it: the host held back on a stored record, and a record held whole.
    mini.connections.put(&id(1), at("Prod", "db.internal"));
    mini.connections.remove(&id(2));
    let personal_key = |record: &str| RecordKey::new(ScopeName::Personal, Kind::Connection, record);
    let mut txn = mini.state.begin().await.unwrap();
    for row in [
        Row::Approval(ApprovalRow {
            key: personal_key(&id(1)),
            field: "/host".to_owned(),
            pulled: json!("elsewhere.example.com"),
            decision: ApprovalDecision::Waiting {
                kept: Some(json!("db.internal")),
            },
        }),
        Row::Approval(ApprovalRow {
            key: personal_key(&id(2)),
            field: "/host".to_owned(),
            pulled: json!("stage.example.com"),
            decision: ApprovalDecision::Waiting {
                kept: Some(Value::Null),
            },
        }),
        Row::Held(HeldRow {
            key: personal_key(&id(2)),
            reason: HeldReason::AwaitingApproval,
            record: PulledRecord {
                kind: KindName::of(Kind::Connection),
                record_id: id(2),
                tag: base.tag.clone(),
                fields: base.fields.clone(),
                fields_json: None,
                deleted: None,
                service: None,
            },
        }),
    ] {
        txn.put(row).await.unwrap();
    }
    txn.commit().await.unwrap();

    mini.sync().await;
    let status = mini.sync.status();

    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
    assert!(held(&mini).await.is_empty());
    assert_eq!(mini.connections.get(&id(1)), Some(at("Prod", "db.internal")));
    assert_eq!(mini.connections.get(&id(2)), None);
    let left = stored_personal(&server, "connection", &id(2)).unwrap();
    assert_eq!(left.deleted, None);
    assert_eq!(left.fields, Some(at("Stage", "stage.example.com")));
    assert_eq!((status.waiting_approvals, status.phase), (0, SyncPhase::Idle));
}

// 0114: from the file's open, before the pass that drops them, personal rows an earlier build left stay out of the
// review, its count and its decisions, while a team's value waiting in the same file shows.
#[tokio::test]
async fn an_opened_file_lists_and_counts_only_a_team_s_values_before_any_pass() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let personal_key = RecordKey::new(ScopeName::Personal, Kind::Connection, id(1));
    let waiting = |key: RecordKey| {
        Row::Approval(ApprovalRow {
            key,
            field: "/host".to_owned(),
            pulled: json!("elsewhere.example.com"),
            decision: ApprovalDecision::Waiting {
                kept: Some(json!("db.internal")),
            },
        })
    };
    let put = |row: Row| {
        let device_store = Arc::clone(&device_store);
        let dir = dir.path().to_owned();
        async move {
            let state = open_on_disk(&dir, "dev_mini", &device_store).await;
            let mut txn = state.begin().await.unwrap();
            txn.put(row).await.unwrap();
            txn.commit().await.unwrap();
        }
    };
    let open = || async {
        let mini = DeviceBuilder::new(&server, "dev_mini")
            .team_library(team())
            .state(open_on_disk(dir.path(), "dev_mini", &device_store).await)
            .build()
            .await;
        mini.sync.read_counts().await;
        mini
    };

    put(waiting(personal_key.clone())).await;
    let personal_only = open().await;
    let listed_alone = personal_only.sync.approvals().await.unwrap();
    let status_alone = personal_only.sync.status();
    let decided = personal_only
        .sync
        .decide_approval(
            personal_key.clone(),
            "/host".to_owned(),
            approval_digest(&json!("elsewhere.example.com")),
            true,
        )
        .await;
    drop(personal_only);
    put(waiting(key("c1"))).await;
    let both = open().await;
    let listed = both.sync.approvals().await.unwrap();
    let status = both.sync.status();

    assert!(listed_alone.is_empty());
    assert_eq!(status_alone.waiting_approvals, 0);
    assert_ne!(status_alone.phase, SyncPhase::NeedsApproval);
    assert!(
        matches!(decided, Err(SyncError::Unknown { what: "approval" })),
        "{decided:?}"
    );
    assert_eq!(
        listed.iter().map(|record| record.key.clone()).collect::<Vec<_>>(),
        vec![key("c1")]
    );
    assert_eq!(status.waiting_approvals, 1);
    assert_eq!(both.rows(RowRange::Table(Table::Approvals)).await.len(), 2);
}

#[tokio::test]
async fn a_changed_host_lists_the_device_s_value_beside_the_pulled_one_and_lands_once_approved() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;
    mini.decide_record(&id(1), true).await;
    let mut moved = prod();
    moved["host"] = json!("db2.example.com");
    moved["name"] = json!("Prod (moved)");
    mac.connections.put(&id(1), moved.clone());
    mac.sync().await;

    mini.sync().await;
    let listed = mini.sync.approvals().await.unwrap();
    let kept = mini.connections.get(&id(1));
    mini.sync
        .decide_record_approval(key(&id(1)), listed[0].digest, true)
        .await
        .unwrap();

    let mut renamed = prod();
    renamed["name"] = json!("Prod (moved)");
    assert_eq!(kept, Some(renamed));
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].new_record);
    assert_eq!(listed[0].name.as_deref(), Some("Prod (moved)"));
    assert_eq!(listed[0].fields.len(), 1);
    assert_eq!(listed[0].fields[0].field, "/host");
    assert_eq!(listed[0].fields[0].current, Some(json!("db.example.com")));
    assert_eq!(listed[0].fields[0].pulled, json!("db2.example.com"));
    assert_eq!(mini.connections.get(&id(1)), Some(moved));
    assert!(mini.sync.approvals().await.unwrap().is_empty());
}

// A value approved lands; one refused stays the device's own, is never sent back over the pulled one, and is not asked
// again while the pull brings the same value.
#[tokio::test]
async fn a_mixed_decision_takes_the_approved_value_and_keeps_the_refused_one_without_asking_again() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;
    mini.decide_record(&id(1), true).await;
    let mut changed = prod();
    changed["host"] = json!("db2.example.com");
    changed["database"] = json!("payroll");
    mac.connections.put(&id(1), changed.clone());
    mac.sync().await;
    mini.sync().await;

    mini.decide(key(&id(1)), "/host", true).await.unwrap();
    mini.decide(key(&id(1)), "/database", false).await.unwrap();
    let status = mini.sync.status();
    mini.sync().await;
    mini.sync().await;

    let mut kept = prod();
    kept["host"] = json!("db2.example.com");
    assert_eq!(mini.connections.get(&id(1)), Some(kept));
    assert_eq!((status.waiting_approvals, status.phase), (0, SyncPhase::Idle));
    assert!(mini.sync.approvals().await.unwrap().is_empty());
    assert_eq!(stored(&server, &id(1)), Some(changed));
}

// After a refusal and after an approval alike, a pull that changes the value again asks about the new value, showing
// what the device holds then.
#[tokio::test]
async fn a_later_pull_that_changes_a_decided_value_asks_again() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    let reports = json!({"name": "Reports", "host": "reports.example.com"});
    mac.connections.put(&id(1), prod());
    mac.connections.put(&id(2), reports.clone());
    mac.sync().await;
    mini.sync().await;
    mini.decide_record(&id(1), true).await;
    mini.decide_record(&id(2), true).await;
    let at = |fields: &Value, host: &str| {
        let mut fields = fields.clone();
        fields["host"] = json!(host);
        fields
    };
    mac.connections.put(&id(1), at(&prod(), "second.example.com"));
    mac.connections.put(&id(2), at(&reports, "second.example.com"));
    mac.sync().await;
    mini.sync().await;
    mini.decide(key(&id(1)), "/host", false).await.unwrap();
    mini.decide(key(&id(2)), "/host", true).await.unwrap();
    mac.connections.put(&id(1), at(&prod(), "third.example.com"));
    mac.connections.put(&id(2), at(&reports, "third.example.com"));
    mac.sync().await;

    mini.sync().await;
    let asked: Vec<(RecordKey, Option<Value>, Value)> = mini
        .waiting()
        .await
        .into_iter()
        .map(|value| (value.key, value.current, value.pulled))
        .collect();

    assert_eq!(
        asked,
        [
            (key(&id(1)), Some(json!("db.example.com")), json!("third.example.com")),
            (
                key(&id(2)),
                Some(json!("second.example.com")),
                json!("third.example.com")
            ),
        ]
    );
    assert_eq!(mini.sync.status().waiting_approvals, 2);
}

// A refusal of a record new to the device keeps the whole record off it, the only value it had of it, and the same
// values are not asked again. A pull that brings another value asks about the record as it is now, every value of it
// again, since it lands only whole.
#[tokio::test]
async fn a_refused_new_record_stays_off_the_device_until_a_pull_brings_another_value() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;

    mini.decide_record(&id(1), false).await;
    mini.sync().await;
    let after_refusal = (
        mini.connections.get(&id(1)),
        mini.sync.approvals().await.unwrap().len(),
        mini.sync.status().phase,
    );
    let mut moved = prod();
    moved["host"] = json!("db2.example.com");
    mac.connections.put(&id(1), moved.clone());
    mac.sync().await;
    mini.sync().await;
    let asked = mini.sync.approvals().await.unwrap();
    mini.decide_record(&id(1), true).await;

    assert_eq!(after_refusal, (None, 0, SyncPhase::Idle));
    assert_eq!(asked.len(), 1);
    assert!(asked[0].new_record);
    assert_eq!(asked[0].fields.len(), 5);
    assert!(
        asked[0]
            .fields
            .iter()
            .any(|field| field.field == "/host" && field.pulled == json!("db2.example.com"))
    );
    assert_eq!(mini.connections.get(&id(1)), Some(moved));
    assert!(held(&mini).await.is_empty());
}

// The record's digest names every value listed: a pull that changed one since decides nothing, and the person sees the
// record as it is now.
#[tokio::test]
async fn a_record_decision_on_values_a_pull_changed_since_decides_nothing() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;
    let shown = mini.sync.approvals().await.unwrap();
    let mut moved = prod();
    moved["host"] = json!("attacker.example.com");
    mac.connections.put(&id(1), moved);
    mac.sync().await;
    mini.sync().await;

    let answered = mini
        .sync
        .decide_record_approval(key(&id(1)), shown[0].digest, true)
        .await;

    assert_eq!(answered.unwrap_err().code(), "sync.changed");
    assert_eq!(mini.connections.get(&id(1)), None);
    let listed = mini.sync.approvals().await.unwrap();
    assert_ne!(listed[0].digest, shown[0].digest);
    assert!(
        listed[0]
            .fields
            .iter()
            .any(|field| field.pulled == json!("attacker.example.com"))
    );
}

#[tokio::test]
async fn the_app_hears_when_values_arrive_and_when_they_are_decided_and_not_on_a_pass_that_changes_neither() {
    let server = team_server();
    let heard = Arc::new(Heard::default());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .team_library(team())
        .events(Arc::clone(&heard) as Arc<dyn EngineEvents>)
        .build()
        .await;
    mini.sync().await;
    let at_start = heard.approvals();
    mac.connections.put(&id(1), prod());
    mac.sync().await;

    mini.sync().await;
    let on_arrival = heard.approvals();
    mini.sync().await;
    let on_an_idle_pass = heard.approvals();
    mini.decide(key(&id(1)), "/host", true).await.unwrap();
    let on_one_decision = heard.approvals();
    mini.decide_record(&id(1), true).await;

    assert_eq!(at_start, 0);
    assert_eq!(on_arrival, 1);
    assert_eq!(on_an_idle_pass, 1);
    assert_eq!(on_one_decision, 2);
    assert_eq!(heard.approvals(), 3);
}

// 0107: a connection held whole on this device, and the person writes one under its id here before the review. The
// copy is the device's record from then on: Approve lands the values it asked about on that copy, Reject keeps the
// copy's, and the person's own edit goes to the other devices either way.
#[tokio::test]
async fn a_record_held_whole_and_edited_here_keeps_the_edit_through_an_approval_or_a_refusal() {
    let at = |host: &str, database: &str, color: &str| json!({"name": "Prod", "host": host, "database": database, "color": color});
    for approve in [true, false] {
        let server = team_server();
        let mac = DeviceBuilder::new(&server, "dev_mac")
            .team_library(team())
            .build()
            .await;
        let mini = DeviceBuilder::new(&server, "dev_mini")
            .team_library(team())
            .build()
            .await;
        mac.connections.put(&id(1), at("theirs", "shop", "blue"));
        mac.sync().await;
        mini.sync().await;
        let waited = held(&mini).await;

        mini.connections.put(&id(1), at("mine", "mine", "red"));
        let listed = mini.sync.approvals().await.unwrap();
        mini.sync
            .decide_record_approval(key(&id(1)), listed[0].digest, approve)
            .await
            .unwrap();
        mini.sync().await;
        mac.sync().await;

        let kept_here = if approve {
            at("theirs", "shop", "red")
        } else {
            at("mine", "mine", "red")
        };
        assert_eq!(waited, [(id(1), HeldReason::AwaitingApproval)], "{approve}");
        assert_eq!(mini.connections.get(&id(1)), Some(kept_here), "{approve}");
        assert!(held(&mini).await.is_empty(), "{approve}");
        assert!(mini.sync.approvals().await.unwrap().is_empty(), "{approve}");
        assert_eq!(
            mac.connections.get(&id(1)),
            Some(at("theirs", "shop", "red")),
            "{approve}"
        );
    }
}

// 0107: the pass after the person's edit takes the copy up before anyone reviews it: the edit goes to the other devices,
// the values the review asks about stay at theirs, and the review shows what this device holds.
#[tokio::test]
async fn a_record_held_whole_and_edited_here_sends_the_edit_before_the_review() {
    let at = |host: &str, database: &str, color: &str| json!({"name": "Prod", "host": host, "database": database, "color": color});
    let server = team_server();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .team_library(team())
        .build()
        .await;
    mac.connections.put(&id(1), at("theirs", "shop", "blue"));
    mac.sync().await;
    mini.sync().await;

    mini.connections.put(&id(1), at("mine", "mine", "red"));
    mini.sync().await;
    mac.sync().await;
    let listed = mini.sync.approvals().await.unwrap();

    assert!(held(&mini).await.is_empty());
    assert_eq!(mac.connections.get(&id(1)), Some(at("theirs", "shop", "red")));
    assert_eq!(mini.connections.get(&id(1)), Some(at("mine", "mine", "red")));
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].new_record);
    let mut shown: Vec<(&str, Option<&Value>, &Value)> = listed[0]
        .fields
        .iter()
        .map(|field| (field.field.as_str(), field.current.as_ref(), &field.pulled))
        .collect();
    shown.sort_by_key(|(field, ..)| *field);
    assert_eq!(
        shown,
        [
            ("/database", Some(&json!("mine")), &json!("shop")),
            ("/host", Some(&json!("mine")), &json!("theirs")),
        ]
    );
}

// 0107: a connection made Local only takes nothing a pull brings, so what waited for it is no longer asked about or
// counted.
#[tokio::test]
async fn a_connection_made_local_only_drops_what_waited_for_it() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;
    mini.decide_record(&id(1), true).await;
    let mut moved = prod();
    moved["host"] = json!("db2.example.com");
    mac.connections.put(&id(1), moved);
    mac.sync().await;
    mini.sync().await;
    let asked = mini.sync.approvals().await.unwrap().len();

    mini.connections.put_local_only(&id(1), prod());
    mini.sync().await;
    let status = mini.sync.status();

    assert_eq!(asked, 1);
    assert!(mini.sync.approvals().await.unwrap().is_empty());
    assert_eq!((status.waiting_approvals, status.phase), (0, SyncPhase::Idle));
    assert!(mini.rows(RowRange::Table(Table::Approvals)).await.is_empty());
    assert_eq!(mini.connections.get(&id(1)), Some(prod()));
}

// 0107: an answer the review sends after the connection became Local only writes nothing into it.
#[tokio::test]
async fn an_approval_after_the_connection_became_local_only_writes_nothing_into_it() {
    let server = team_server();
    let dir = tempfile::tempdir().unwrap();
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .team_library(team())
        .build()
        .await;
    let mini = on_disk(&server, "dev_mini", &dir).await;
    mac.connections.put(&id(1), prod());
    mac.sync().await;
    mini.sync().await;
    mini.decide_record(&id(1), true).await;
    let mut moved = prod();
    moved["host"] = json!("db2.example.com");
    mac.connections.put(&id(1), moved);
    mac.sync().await;
    mini.sync().await;
    let listed = mini.sync.approvals().await.unwrap();

    mini.connections.put_local_only(&id(1), prod());
    let decided = mini
        .sync
        .decide_record_approval(key(&id(1)), listed[0].digest, true)
        .await;

    assert!(decided.is_ok(), "{decided:?}");
    assert_eq!(mini.connections.get(&id(1)), Some(prod()));
    assert!(mini.sync.approvals().await.unwrap().is_empty());
    assert_eq!(mini.sync.status().waiting_approvals, 0);
}

// The Mac's TLS field an edit here writes waits for the others, and never for the device that wrote it.
#[tokio::test]
async fn an_edit_that_writes_the_mac_s_tls_field_waits_for_the_others_and_not_for_its_own_device() {
    let server = team_server();
    let (here, there) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let windows = on_disk(&server, "dev_windows", &here).await;
    let mac = on_disk(&server, "dev_mac", &there).await;
    let record = Uuid::from_u128(1);
    let id = id(1);
    let shared = json!({"name": "Config", "type": "etcd", "host": "etcd.internal", "port": 2379, "database": "",
        "username": "", "additionalFields": {"etcdTlsMode": "Disabled"}});
    windows.connections.put(&id, shared.clone());
    windows.sync().await;
    mac.sync().await;
    mac.sync
        .decide_record_approval(key(&id), whole(&mac).await, true)
        .await
        .unwrap();

    let mut saved = team_connection(record, &shared, DriverNames::Core);
    saved.tls.mode = TlsMode::VerifyFull;
    saved.settle_recorded_server(EngineNames::Core);
    windows
        .connections
        .put(&id, team_bundle(&saved, None, DriverNames::Core));
    windows.sync().await;
    windows.sync().await;
    mac.sync().await;

    assert_eq!(
        stored(&server, &id).unwrap()["additionalFields"],
        json!({"etcdTlsMode": "VerifyIdentity"})
    );
    assert!(windows.sync.approvals().await.unwrap().is_empty());
    assert_eq!(mac.sync.approvals().await.unwrap().len(), 1);
}

async fn whole(device: &Device) -> [u8; 32] {
    device.sync.approvals().await.unwrap()[0].digest
}
