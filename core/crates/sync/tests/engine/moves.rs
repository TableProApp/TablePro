// T-MOV (0054, Moving between providers; Verification): devices on a fake CloudKit zone and the in-memory `/v2`
// server, each with one connection store both engines sync. Another device already on TablePro Sync stands for the
// service side's own edits.

use std::future::Future as _;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_records::cloudkit::{CloudFields, from_wire, record_name, record_type_of, to_wire};
use tablepro_records::move_marker::MEMBER;
use tablepro_records::record_id::{column_layout_category, shortened};
use tablepro_sync::adapters::settings::{ConnectionStanding, SettingsAdapter};
use tablepro_sync::api::adapter::RecordAdapter;
use tablepro_sync::api::cloudkit::{
    CloudKitAccount, CloudKitChanges, CloudKitFailure, CloudKitFetched, CloudKitOutcome, CloudKitRecord,
    CloudKitTransport, CloudKitValue,
};
use tablepro_sync::api::control::{MovePlan, PassReason, SyncCategories, SyncControl};
use tablepro_sync::api::ids::{KindName, RecordKey, ScopeName};
use tablepro_sync::api::state::{
    KeyTrust, MovePhase, Opened, Row, RowKey, RowRange, Standing, StateFiles, StateIdentity, SyncTrust, Table,
};
use tablepro_sync::api::{AdapterError, HostSettings, SettingsDocument};
use tablepro_sync::cloudkit::fetch::Categories;
use tablepro_sync::cloudkit::modify::{CloudKitParts, CloudKitSync};
use tablepro_sync::engine::{Clock, Journal, StopSignal};
use tablepro_sync::moves::{Ending, MoveParts, Mover, Resume};
use tablepro_sync::service::ServiceMode;
use tablepro_sync_testing::service::Policies;
use tablepro_sync_testing::{FakeCloudKit, FakeServer, MemoryStateFiles};
use tokio::sync::Notify;
use uuid::Uuid;

use super::harness::{Device, DeviceBuilder, MemoryAdapter, StoreFile, TestClock, id, stored_personal};

pub(super) const USER: &str = "_icloud_user";

// What iCloud carries of a connection, which is what both engines then agree on.
pub(super) fn carried(n: u8, name: &str, sort_order: i64) -> Value {
    let id = id(n);
    let wire = json!({"name": name, "icon_name": "database", "sort_order": sort_order});
    let fields: CloudFields = from_wire(Kind::Connection, &id, &wire, 1_700_000_000_000)
        .unwrap()
        .unwrap()
        .into_iter()
        .filter_map(|(member, value)| Some((member.to_owned(), value?)))
        .collect();
    to_wire(
        record_type_of(Kind::Connection).unwrap().name,
        &record_name(Kind::Connection, &id).unwrap(),
        &fields,
    )
    .unwrap()
    .fields
}

pub(super) fn with(mut fields: Value, member: &str, value: Value) -> Value {
    fields[member] = value;
    fields
}

fn icloud_file() -> StateIdentity {
    StateIdentity::ICloud {
        user_record_name: USER.to_owned(),
    }
}

// The service's live copy, None once it is a tombstone or was never there.
fn live(server: &FakeServer, n: u8) -> Option<Value> {
    stored_personal(server, "connection", &id(n)).and_then(|record| record.fields)
}

pub(super) fn in_zone(cloud: &FakeCloudKit, n: u8) -> bool {
    cloud
        .record(USER, &record_name(Kind::Connection, &id(n)).unwrap())
        .is_some()
}

pub(super) struct Apple {
    pub(super) device: Device,
    icloud: Arc<CloudKitSync>,
    pub(super) files: Arc<MemoryStateFiles>,
    cloud: Arc<FakeCloudKit>,
}

impl Apple {
    // A device whose personal provider is iCloud: the service carries only its teams and key objects.
    pub(super) async fn on_icloud(server: &Arc<FakeServer>, cloud: &Arc<FakeCloudKit>, row: &str) -> Self {
        Self::on_icloud_with(server, cloud, row, |device| device).await
    }

    // As `on_icloud`, with the stores `with` adds beside the connections.
    async fn on_icloud_with(
        server: &Arc<FakeServer>,
        cloud: &Arc<FakeCloudKit>,
        row: &str,
        with: impl FnOnce(DeviceBuilder) -> DeviceBuilder,
    ) -> Self {
        let device = with(DeviceBuilder::new(server, row).teams_only(tablepro_sync::engine::QueryCarrier::nobody()))
            .build()
            .await;
        let files = Arc::new(MemoryStateFiles::new());
        let icloud = Self::engine(&device, cloud, &files, None);
        Self {
            device,
            icloud,
            files,
            cloud: Arc::clone(cloud),
        }
    }

    pub(super) fn engine(
        device: &Device,
        cloud: &Arc<FakeCloudKit>,
        files: &Arc<MemoryStateFiles>,
        last: Option<&str>,
    ) -> Arc<CloudKitSync> {
        Self::engine_over(device, Arc::clone(cloud) as Arc<dyn CloudKitTransport>, files, last)
    }

    fn engine_over(
        device: &Device,
        transport: Arc<dyn CloudKitTransport>,
        files: &Arc<MemoryStateFiles>,
        last: Option<&str>,
    ) -> Arc<CloudKitSync> {
        Arc::new(CloudKitSync::new(CloudKitParts {
            transport,
            files: Arc::clone(files) as Arc<dyn StateFiles>,
            adapters: vec![Arc::clone(&device.connections) as Arc<dyn RecordAdapter>],
            categories: Categories::new([Kind::Connection]),
            clock: Arc::new(TestClock::default()) as Arc<dyn Clock>,
            stop: StopSignal::new(),
            journal: Journal::default(),
            events: None,
            last_account: last.map(str::to_owned),
            carrier: tablepro_sync::engine::QueryCarrier::icloud(),
        }))
    }

    pub(super) async fn icloud_pass(&self) {
        self.icloud.run_pass(PassReason::Person).await.unwrap();
    }

    // iCloud is the provider while `on_icloud` holds, and TablePro Sync once a move went through.
    pub(super) fn mover(&self, on_icloud: bool) -> Mover {
        self.mover_on(on_icloud.then(|| Arc::clone(&self.icloud)))
    }

    fn mover_on(&self, icloud: Option<Arc<CloudKitSync>>) -> Mover {
        Mover::new(MoveParts {
            service: Arc::clone(&self.device.sync),
            icloud,
            cloudkit: Some(Arc::clone(&self.cloud) as Arc<dyn CloudKitTransport>),
            files: Arc::clone(&self.files) as Arc<dyn StateFiles>,
            icloud_account: Some(USER.to_owned()),
            allowed: Arc::new(|_| true),
            gate: Arc::default(),
        })
    }

    // As `mover`, under values that allow iCloud for the first `calls` checks only.
    fn mover_revoked_after(&self, calls: usize) -> Mover {
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        Mover::new(MoveParts {
            service: Arc::clone(&self.device.sync),
            icloud: None,
            cloudkit: Some(Arc::clone(&self.cloud) as Arc<dyn CloudKitTransport>),
            files: Arc::clone(&self.files) as Arc<dyn StateFiles>,
            icloud_account: Some(USER.to_owned()),
            allowed: Arc::new(move |provider| {
                provider != tablepro_sync::api::state::Provider::ICloud
                    || seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < calls
            }),
            gate: Arc::default(),
        })
    }

    // As `mover`, off iCloud, behind a policy gate: `revoke` runs as a policy change, from another thread, once the
    // values were asked `at` times, while that check's read is held. `calls` counts the checks.
    fn mover_revoked_during(
        &self,
        gate: &Arc<tablepro_account::PolicyGate>,
        at: usize,
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> Mover {
        let allows = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (calls, changing) = (Arc::clone(calls), Arc::clone(gate));
        Mover::new(MoveParts {
            service: Arc::clone(&self.device.sync),
            icloud: None,
            cloudkit: Some(Arc::clone(&self.cloud) as Arc<dyn CloudKitTransport>),
            files: Arc::clone(&self.files) as Arc<dyn StateFiles>,
            icloud_account: Some(USER.to_owned()),
            allowed: Arc::new(move |provider| {
                if provider != tablepro_sync::api::state::Provider::ICloud {
                    return true;
                }
                if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 == at {
                    let (gate, allows) = (Arc::clone(&changing), Arc::clone(&allows));
                    std::thread::spawn(move || {
                        gate.change(|| allows.store(false, std::sync::atomic::Ordering::SeqCst));
                    });
                    // The change marks itself under way before this check's commit lands.
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                allows.load(std::sync::atomic::Ordering::SeqCst)
            }),
            gate: Arc::clone(gate),
        })
    }

    pub(super) fn put(&self, n: u8, fields: Value) {
        self.device.connections.put(&id(n), fields);
    }

    pub(super) fn get(&self, n: u8) -> Option<Value> {
        self.device.connections.get(&id(n))
    }
}

// The device already on TablePro Sync, caught up.
pub(super) async fn on_the_service(server: &Arc<FakeServer>) -> Device {
    let web = Device::new(server, "dev_web").await;
    web.sync().await;
    web
}

// Mac A moves; iPhone B, still on iCloud, deletes records; iPad C pulls those deletions; then B and C move. Each
// deletion stands on the service unless the service copy's content changed since the move; a reorder there keeps
// nothing, and a record created on the service after the move is left alone.
#[tokio::test]
async fn deletions_made_on_icloud_after_another_device_moved_reach_the_service_when_the_later_devices_move() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    for (n, name) in [(1, "Deleted"), (2, "Edited"), (3, "Reordered"), (4, "Kept")] {
        mac.put(n, carried(n, name, i64::from(n)));
    }
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    pad.icloud_pass().await;

    mac.mover(true).move_to_service().await.unwrap();
    let marked = stored_personal(&server, "connection", &id(1))
        .and_then(|record| record.fields)
        .and_then(|fields| fields.get(MEMBER).cloned());
    let kept_here = mac.get(1);
    let agreed = match mac
        .device
        .row(RowKey::Base(RecordKey::new(
            ScopeName::Personal,
            Kind::Connection,
            id(1),
        )))
        .await
    {
        Some(Row::Base(base)) => base.fields,
        _ => None,
    };
    let web = on_the_service(&server).await;
    web.connections.put(
        &id(2),
        with(carried(2, "Edited", 2), "name", json!("Edited on the web")),
    );
    web.connections.put(&id(3), carried(3, "Reordered", 30));
    web.connections.put(&id(5), carried(5, "Made on the web", 5));
    web.sync().await;
    for n in [1, 2, 3] {
        phone.device.connections.remove(&id(n));
    }
    phone.icloud_pass().await;
    pad.icloud_pass().await;

    phone.mover(true).move_to_service().await.unwrap();
    pad.mover(true).move_to_service().await.unwrap();
    mac.device.sync().await;

    assert!(marked.is_some(), "the first mover wrote no marker");
    assert_eq!(kept_here, Some(carried(1, "Deleted", 1)));
    assert_eq!(agreed, Some(carried(1, "Deleted", 1)));
    assert_eq!(live(&server, 1), None);
    assert_eq!(live(&server, 3), None);
    assert_eq!(
        live(&server, 2).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Edited on the web"))
    );
    assert_eq!(
        live(&server, 4).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Kept"))
    );
    assert_eq!(
        live(&server, 5).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Made on the web"))
    );
    for device in [&phone, &pad, &mac] {
        assert_eq!(device.get(1), None);
        assert_eq!(device.get(3), None);
        assert!(device.get(2).is_some());
        assert!(device.get(4).is_some());
        assert!(device.get(5).is_some());
    }
    assert_eq!(phone.device.sync.mode(), ServiceMode::Personal);
}

// The deletion the zone sent this device for a record, in its iCloud state file.
async fn zone_deletion(device: &Apple, n: u8) -> Option<Row> {
    let state = device.files.open(icloud_file()).await.unwrap();
    let key = RecordKey::new(
        ScopeName::Personal,
        Kind::Connection,
        shortened(Kind::Connection, id(n)),
    );
    state
        .begin()
        .await
        .unwrap()
        .get(&RowKey::ZoneDeletion(key))
        .await
        .unwrap()
}

// As above, with no last iCloud pass and so no zone listing (E2E F40): the iPad reads the deletions its earlier
// passes pulled. A deletion made on iCloud after its last pass cannot be known, and that record comes back to it.
#[tokio::test]
async fn a_move_without_the_last_icloud_pass_takes_the_deletions_icloud_sent_the_device_before() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    for (n, name) in [(1, "Deleted"), (2, "Edited"), (3, "Reordered"), (4, "Deleted later")] {
        mac.put(n, carried(n, name, i64::from(n)));
    }
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.put(
        &id(2),
        with(carried(2, "Edited", 2), "name", json!("Edited on the web")),
    );
    web.connections.put(&id(3), carried(3, "Reordered", 30));
    web.sync().await;
    for n in [1, 2, 3] {
        phone.device.connections.remove(&id(n));
    }
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    phone.device.connections.remove(&id(4));
    phone.icloud_pass().await;

    pad.mover(true).move_to_service_without_icloud().await.unwrap();

    assert!(zone_deletion(&pad, 1).await.is_some());
    assert_eq!(live(&server, 1), None);
    assert_eq!(live(&server, 3), None);
    assert_eq!(
        live(&server, 2).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Edited on the web"))
    );
    assert_eq!(pad.get(1), None);
    assert_eq!(pad.get(3), None);
    assert!(pad.get(2).is_some());
    assert!(live(&server, 4).is_some());
    assert!(pad.get(4).is_some());
}

// The move a profile forces with iCloud forbidden (0055) reads the same deletions from the state file the device used
// last, with no iCloud engine running.
#[tokio::test]
async fn a_forced_move_with_icloud_forbidden_takes_the_deletions_icloud_sent_the_device_before() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    for n in [1, 2] {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.device.connections.remove(&id(1));
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    cloud.fail_next(tablepro_sync::api::cloudkit::CloudKitFailure::Network);

    pad.mover(false).move_to_service_without_icloud().await.unwrap();

    assert_eq!(live(&server, 1), None);
    assert_eq!(pad.get(1), None);
    assert!(live(&server, 2).is_some());
    assert!(cloud.account_status().await.is_err(), "the move called CloudKit");
}

// A file put back from a copy may hold a deletion older than a save the zone has since, so its rows count for no move
// until a refill read the zone whole.
#[tokio::test]
async fn a_move_reads_no_deletion_from_an_icloud_file_put_back_until_a_refill_read_the_zone() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.device.connections.remove(&id(1));
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    pad.files.set_opened(
        icloud_file(),
        Opened {
            sync_tables: SyncTrust::Refill,
            key_tables: KeyTrust::Trusted,
        },
    );

    pad.mover(false).move_to_service_without_icloud().await.unwrap();

    assert!(live(&server, 1).is_some());
    assert!(pad.get(1).is_some());
}

// Once its refill read the zone whole, a file put back from a copy holds no deletion older than the zone's saves, and a
// move with no listing takes the ones the zone sent since.
#[tokio::test]
async fn a_move_reads_the_deletions_an_icloud_file_put_back_received_after_its_refill() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    pad.files.set_opened(
        icloud_file(),
        Opened {
            sync_tables: SyncTrust::Refill,
            key_tables: KeyTrust::Trusted,
        },
    );
    let restored = Apple::engine(&pad.device, &cloud, &pad.files, Some(USER));
    restored.run_pass(PassReason::Launch).await.unwrap();
    phone.device.connections.remove(&id(1));
    phone.icloud_pass().await;
    restored.run_pass(PassReason::Poll).await.unwrap();

    pad.mover_on(Some(restored))
        .move_to_service_without_icloud()
        .await
        .unwrap();

    assert!(zone_deletion(&pad, 1).await.is_some());
    assert_eq!(live(&server, 1), None);
    assert_eq!(pad.get(1), None);
}

// A record the zone holds again after its deletion is no deletion any more: its row goes with the copy the zone sent.
#[tokio::test]
async fn a_record_saved_again_in_the_zone_after_its_deletion_is_no_deletion_for_a_later_move() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let pad = Apple::on_icloud(&server, &cloud, "dev_pad").await;
    phone.put(1, carried(1, "Prod", 1));
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    phone.device.connections.remove(&id(1));
    phone.icloud_pass().await;
    pad.icloud_pass().await;
    let deleted = zone_deletion(&pad, 1).await;

    phone.put(1, carried(1, "Prod again", 1));
    phone.icloud_pass().await;
    pad.icloud_pass().await;

    assert!(deleted.is_some());
    assert_eq!(zone_deletion(&pad, 1).await, None);
    assert!(pad.get(1).is_some());
}

// An edit made on iCloud after another device moved is that device's own edit when it moves, against the moved copy,
// and an edit made on the service meanwhile stays beside it.
#[tokio::test]
async fn an_icloud_edit_after_another_device_moved_merges_with_the_service_s_edit() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;

    mac.mover(true).move_to_service().await.unwrap();
    phone.put(1, carried(1, "Prod (phone)", 1));
    phone.icloud_pass().await;
    let web = on_the_service(&server).await;
    web.connections
        .put(&id(1), with(carried(1, "Prod", 1), "icon_name", json!("server")));
    web.sync().await;
    phone.mover(true).move_to_service().await.unwrap();

    let merged = with(carried(1, "Prod (phone)", 1), "icon_name", json!("server"));
    assert_eq!(phone.get(1), Some(merged.clone()));
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(merged, MEMBER, Value::Null))
    );
}

// TablePro Sync forced with iCloud traffic forbidden (0055): the move makes no iCloud call, no last pass and no zone
// fetch, and the device's iCloud edit it never sent merges against its CloudKit base with the service's edit rather
// than losing to the server's copy.
#[tokio::test]
async fn a_move_with_icloud_forbidden_merges_the_unsent_icloud_edit_without_an_icloud_call() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections
        .put(&id(1), with(carried(1, "Prod", 1), "icon_name", json!("server")));
    web.sync().await;
    phone.put(1, carried(1, "Prod (phone)", 1));
    // One failure waits for the first call, so a move that made any reads it.
    cloud.fail_next(tablepro_sync::api::cloudkit::CloudKitFailure::Network);

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    let merged = with(carried(1, "Prod (phone)", 1), "icon_name", json!("server"));
    assert_eq!(phone.get(1), Some(merged.clone()));
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(merged, MEMBER, Value::Null))
    );
    assert!(cloud.account_status().await.is_err(), "the move called CloudKit");
}

// The forced move with no iCloud call still reads this device's own deletion: a record its CloudKit base names that
// its store no longer holds is deleted on the service, unless its content changed there since the first mover.
#[tokio::test]
async fn a_move_with_icloud_forbidden_takes_the_device_s_own_deletion_from_its_bases() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.device.connections.remove(&id(1));

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    assert_eq!(phone.get(1), None);
    assert_eq!(live(&server, 1), None);
}

// A connection this device kept off sync and then deleted is no deletion of the device's to take to the service, even
// with no zone listing to read.
#[tokio::test]
async fn a_move_with_icloud_forbidden_keeps_a_deleted_local_only_connection_on_the_service() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.device.connections.put_local_only(&id(1), carried(1, "Prod", 1));
    phone.icloud_pass().await;
    phone.device.connections.remove(&id(1));

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    assert!(live(&server, 1).is_some());
}

// E2E F40: a last iCloud pass that fails stops nothing, and the person's go-ahead then moves what this device holds,
// its unsent edit included. What another device changed on iCloud since this device's last pass stays in iCloud.
#[tokio::test]
async fn a_move_whose_last_icloud_pass_failed_goes_ahead_with_what_the_device_holds() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    phone.put(2, carried(2, "Phone only", 2));
    phone.icloud_pass().await;
    mac.put(1, carried(1, "Prod (mac)", 1));
    cloud.fail_next(tablepro_sync::api::cloudkit::CloudKitFailure::Network);

    let with_last_pass = mac.mover(true).move_to_service().await.unwrap_err();
    let open_after_the_failure = mac.icloud.open_move().await.unwrap();
    mac.mover(true).move_to_service_without_icloud().await.unwrap();

    assert_eq!(with_last_pass.code(), "sync.icloud.network");
    assert_eq!(open_after_the_failure, None);
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(carried(1, "Prod (mac)", 1), MEMBER, Value::Null))
    );
    assert_eq!(live(&server, 2), None);
    assert_eq!(mac.get(2), None);
    assert!(in_zone(&cloud, 2));
    assert_eq!(
        mac.icloud.open_move().await.unwrap().map(|row| row.phase),
        Some(MovePhase::Done)
    );
}

// Another provider chosen over a move that stopped once iCloud stopped ends it (0086): neither file holds the move,
// and iCloud syncs the file again, so what this device made since goes up there.
#[tokio::test]
async fn a_provider_chosen_over_a_move_that_stopped_short_ends_it_and_icloud_syncs_the_file_again() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    server.fail_next(tablepro_sync::api::TransportError::Network {
        detail: "offline".to_owned(),
    });

    let stopped = mac.mover(true).move_to_service().await.unwrap_err();
    let open = mac.icloud.open_move().await.unwrap().map(|row| row.phase);
    mac.mover(true).end_moves(Ending::Every).await.unwrap();
    mac.put(2, carried(2, "Made after", 2));
    let resumed = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    resumed.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(stopped.code(), "sync.network");
    assert_eq!(open, Some(MovePhase::Open));
    assert_eq!(mac.icloud.open_move().await.unwrap(), None);
    assert_eq!(mac.device.sync.move_row().await.unwrap(), None);
    assert!(in_zone(&cloud, 1));
    assert!(in_zone(&cloud, 2));
}

// A move begun before a provider choice ended the moves commits nothing, so it neither stops iCloud nor sends this
// device's data up (0086).
#[tokio::test]
async fn a_move_begun_before_a_provider_choice_ended_the_moves_commits_nothing() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    let begun = mac.mover(true);

    mac.mover(true).end_moves(Ending::Every).await.unwrap();
    let moved = begun.move_to_service().await;

    assert_eq!(moved.unwrap_err().code(), "sync.cancelled");
    assert!(!mac.icloud.stop_signal().is_stopped());
    assert_eq!(mac.icloud.open_move().await.unwrap(), None);
    assert_eq!(mac.device.sync.move_row().await.unwrap(), None);
    assert_eq!(live(&server, 1), None);
}

// After a move that went through, Off then iCloud syncs the file again as a move back leaves it, with nothing deleted
// on iCloud: a record deleted on the service meanwhile comes back from the zone, as no one confirmed its deletion.
#[tokio::test]
async fn off_over_a_finished_move_lets_icloud_sync_the_file_again_and_deletes_nothing_there() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    for n in [1, 2] {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let deleted_here = mac.get(1);

    mac.mover(false).end_moves(Ending::Every).await.unwrap();
    let resumed = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    resumed.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(deleted_here, None);
    assert!(in_zone(&cloud, 1));
    assert!(mac.get(1).is_some());
    assert!(mac.get(2).is_some());
    assert_eq!(resumed.open_move().await.unwrap(), None);
    assert_eq!(mac.device.sync.move_row().await.unwrap(), None);
}

// The Mac tells iCloud's service Off as TablePro Sync's replaces it after a move that went through. The iCloud file keeps
// its mark then, so the person's Off later still lets iCloud sync it with nothing deleted there: a record deleted on
// the service in between comes back from the zone.
#[tokio::test]
async fn off_told_to_icloud_s_service_after_the_move_went_through_keeps_the_file_s_mark() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    for n in [1, 2] {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();

    mac.mover(true).end_moves(Ending::Unfinished).await.unwrap();
    let mark = mac.icloud.open_move().await.unwrap().map(|row| row.phase);
    mac.device.sync.set_mode(ServiceMode::Personal).await;
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let deleted_here = mac.get(1);
    mac.mover(false).end_moves(Ending::Every).await.unwrap();
    let resumed = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    resumed.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(mark, Some(MovePhase::Done));
    assert_eq!(deleted_here, None);
    assert!(in_zone(&cloud, 1));
    assert!(mac.get(1).is_some());
    assert_eq!(resumed.open_move().await.unwrap(), None);
}

// The window a provider choice can land in: a resumed move past its fence check, still reading iCloud.
struct HeldCloudKit {
    cloud: Arc<FakeCloudKit>,
    held: std::sync::Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
}

impl HeldCloudKit {
    fn over(cloud: &Arc<FakeCloudKit>) -> Arc<Self> {
        Arc::new(Self {
            cloud: Arc::clone(cloud),
            held: std::sync::Mutex::default(),
        })
    }

    fn hold_next_status(&self) -> (Arc<Notify>, Arc<Notify>) {
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.held.lock().unwrap() = Some((Arc::clone(&reached), Arc::clone(&release)));
        (reached, release)
    }
}

#[async_trait]
impl CloudKitTransport for HeldCloudKit {
    async fn account_status(&self) -> Result<CloudKitAccount, CloudKitFailure> {
        let held = self.held.lock().unwrap().take();
        if let Some((reached, release)) = held {
            reached.notify_one();
            release.notified().await;
        }
        self.cloud.account_status().await
    }

    async fn ensure_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.cloud.ensure_zone(account).await
    }

    async fn delete_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.cloud.delete_zone(account).await
    }

    async fn fetch_changes(&self, account: String, token: Option<Vec<u8>>) -> Result<CloudKitChanges, CloudKitFailure> {
        self.cloud.fetch_changes(account, token).await
    }

    async fn fetch_records(
        &self,
        account: String,
        names: Vec<String>,
    ) -> Result<Vec<CloudKitFetched>, CloudKitFailure> {
        self.cloud.fetch_records(account, names).await
    }

    async fn modify(
        &self,
        account: String,
        saves: Vec<CloudKitRecord>,
        deletes: Vec<String>,
    ) -> Result<Vec<CloudKitOutcome>, CloudKitFailure> {
        self.cloud.modify(account, saves, deletes).await
    }
}

// Off chosen while a move a restart cut short goes on and reads iCloud: the arrival goes on from its open row, and
// meets the ended moves before it turns personal sync on again, so nothing of the device's goes up (0086).
#[tokio::test]
async fn off_chosen_while_a_resumed_move_reads_icloud_sends_nothing_up() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    server.fail_next(tablepro_sync::api::TransportError::Network {
        detail: "offline".to_owned(),
    });
    let stopped = mac.mover(true).move_to_service().await.unwrap_err();
    let open = mac.device.sync.move_row().await.unwrap().map(|row| row.phase);
    let held = HeldCloudKit::over(&cloud);
    let restarted = Apple::engine_over(
        &mac.device,
        Arc::clone(&held) as Arc<dyn CloudKitTransport>,
        &mac.files,
        Some(USER),
    );
    let (reached, release) = held.hold_next_status();
    let resuming = mac.mover_on(Some(Arc::clone(&restarted)));
    let resumed = tokio::spawn(async move { resuming.resume(Resume::FromIcloud).await });
    reached.notified().await;

    let off = mac.mover_on(Some(restarted));
    let mut ending = std::pin::pin!(off.end_moves(Ending::Every));
    let waited = std::future::poll_fn(|cx| std::task::Poll::Ready(ending.as_mut().poll(cx).is_pending())).await;
    release.notify_one();
    let resumed = resumed.await.unwrap();
    ending.await.unwrap();

    assert_eq!(stopped.code(), "sync.network");
    assert_eq!(open, Some(MovePhase::Open));
    assert!(waited, "the end ran ahead of the move in flight");
    assert_eq!(resumed.unwrap_err().code(), "sync.cancelled");
    assert_eq!(live(&server, 1), None);
    assert_eq!(mac.device.sync.mode(), ServiceMode::TeamsOnly);
    assert_eq!(mac.device.sync.move_row().await.unwrap(), None);
}

#[tokio::test]
async fn local_only_records_stay_behind_and_the_plan_counts_them() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Synced", 1));
    mac.device
        .connections
        .put_local_only(&id(2), carried(2, "Here only", 2));
    mac.icloud_pass().await;

    let plan = mac.mover(true).plan_move_to_service().await.unwrap();
    mac.mover(true).move_to_service().await.unwrap();

    assert_eq!(
        plan,
        MovePlan {
            records: 1,
            local_connections: 1,
            turned_off: 0,
            secrets_to_seal: 0,
        }
    );
    assert!(live(&server, 1).is_some());
    assert_eq!(live(&server, 2), None);
    assert!(mac.icloud.stop_signal().is_stopped());
}

// The Mac's column layouts, one settings category per table opened.
#[derive(Default)]
struct Layouts(std::sync::Mutex<Vec<SettingsDocument>>);

#[async_trait]
impl HostSettings for Layouts {
    fn kind(&self) -> Kind {
        Kind::MacosSettings
    }

    async fn categories(&self) -> Result<Vec<SettingsDocument>, AdapterError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn apply(&self, _: String, _: Option<Value>) -> Result<(), AdapterError> {
        Ok(())
    }
}

// Connection 1 syncs and 2 is Local only; this Mac holds no other.
struct Standings;

impl ConnectionStanding for Standings {
    fn standing(&self, connection: Uuid) -> Standing {
        match connection {
            _ if connection == uuid(1) => Standing::Syncs,
            _ if connection == uuid(2) => Standing::LocalOnly,
            _ => Standing::Unknown,
        }
    }
}

fn uuid(n: u8) -> Uuid {
    Uuid::parse_str(&id(n)).unwrap()
}

// The sheet names what stays as Local only and sample connections and what a category turned off holds back. The
// layouts of a connection this Mac no longer holds, and the records of one that stays, are neither (0.89.0-beta.4:
// "1782 items stay on this Mac" with every category on).
#[tokio::test]
async fn the_plan_counts_what_stays_by_the_names_the_sheet_gives_it() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let layouts = Arc::new(Layouts::default());
    for (connection, table) in [(1, "users"), (2, "users"), (9, "a"), (9, "b"), (9, "c")] {
        layouts.0.lock().unwrap().push(SettingsDocument {
            category: column_layout_category(uuid(connection), Some("db"), None, table),
            document: Some(json!({"columnWidths": {"id": 40}})),
        });
    }
    let settings = SettingsAdapter::new(layouts, Some(Arc::new(Standings) as Arc<dyn ConnectionStanding>));
    let queries = MemoryAdapter::new(Kind::SavedQuery, "saved_queries", StoreFile::new());
    queries.put(&id(20), json!({"name": "Mine"}));
    queries.put(&id(21), json!({"name": "Also mine"}));
    queries.put_local_only(&id(22), json!({"name": "Of the Local only connection"}));
    let mac = Apple::on_icloud_with(&server, &cloud, "dev_mac", |device| {
        device
            .extra_adapter(Arc::new(settings))
            .adapter(ScopeName::Personal, Arc::clone(&queries))
    })
    .await;
    mac.put(1, carried(1, "Synced", 1));
    mac.device
        .connections
        .put_local_only(&id(2), carried(2, "Here only", 2));
    mac.device
        .sync
        .set_categories(SyncCategories {
            off: vec![KindName::of(Kind::SavedQuery)],
            passwords: true,
        })
        .await
        .unwrap();

    let plan = mac.mover(true).plan_move_to_service().await.unwrap();

    assert_eq!(
        plan,
        MovePlan {
            records: 2,
            local_connections: 1,
            turned_off: 2,
            secrets_to_seal: 0,
        }
    );
}

// Back to iCloud: a record the person deleted on the service goes from the zone once the person confirmed the count;
// one another device changed on iCloud since stays, and so does one a policy removed.
#[tokio::test]
async fn the_move_back_deletes_on_icloud_only_what_the_person_confirmed_and_keeps_changed_and_policy_copies() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    for (n, name) in [(1, "Deleted"), (2, "Changed on iCloud"), (3, "Policy")] {
        mac.put(n, carried(n, name, i64::from(n)));
    }
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.connections.remove(&id(2));
    web.sync().await;
    phone.put(
        2,
        with(carried(2, "Changed on iCloud", 2), "name", json!("Phone's edit")),
    );
    phone.icloud_pass().await;
    mac.device.sync().await;
    server.set_policies(Policies {
        personal_sync: false,
        ..Policies::default()
    });
    mac.device.sync().await;

    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    let unconfirmed = mac.mover(false).move_to_icloud(0).await;
    let in_zone_before = in_zone(&cloud, 1);
    mac.mover(false).move_to_icloud(plan.icloud_deletions).await.unwrap();
    let resumed = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    resumed.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(plan.icloud_deletions, 1);
    assert_eq!(unconfirmed.unwrap_err().code(), "sync.not_allowed");
    assert!(in_zone_before);
    assert!(!in_zone(&cloud, 1));
    assert!(in_zone(&cloud, 2));
    assert!(in_zone(&cloud, 3));
    assert_eq!(mac.get(1), None);
    assert_eq!(
        mac.get(2).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Phone's edit"))
    );
    assert!(mac.get(3).is_some());
    assert_eq!(mac.device.sync.mode(), ServiceMode::TeamsOnly);
}

#[tokio::test]
async fn the_zone_a_move_left_goes_only_when_the_person_deletes_it_and_never_while_icloud_is_the_provider() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;

    let while_on_icloud = mac.mover(true).delete_icloud_zone().await;
    mac.mover(true).move_to_service().await.unwrap();
    let after_the_move = in_zone(&cloud, 1);
    mac.mover(false).delete_icloud_zone().await.unwrap();

    assert_eq!(while_on_icloud.unwrap_err().code(), "sync.not_allowed");
    assert!(after_the_move);
    assert!(cloud.record_names(USER).is_empty());
    assert!(!mac.files.exists(&icloud_file()));
    assert!(mac.get(1).is_some());
}

// From no provider, with an iCloud state file left from long ago: no base to merge against, so the server's copy wins,
// what it lacks goes up, and the old iCloud file goes.
#[tokio::test]
async fn a_first_upload_from_off_takes_the_server_s_copy_and_sends_what_the_server_lacks() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    web.connections.put(&id(1), carried(1, "Server's", 1));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Device's", 1));
    mac.put(2, carried(2, "Only here", 2));
    mac.icloud_pass().await;
    mac.icloud.stop_signal().stop();

    mac.mover(false).first_upload().await.unwrap();

    assert_eq!(mac.get(1), Some(carried(1, "Server's", 1)));
    assert_eq!(live(&server, 1), Some(carried(1, "Server's", 1)));
    assert_eq!(live(&server, 2), Some(carried(2, "Only here", 2)));
    assert!(!mac.files.exists(&icloud_file()));
    assert_eq!(mac.device.sync.mode(), ServiceMode::Personal);
}

// 0114: a first upload from Off asks nothing. It sends what the server lacks, and a host the server holds otherwise
// lands as the server's copy, with nothing waiting for the person.
#[tokio::test]
async fn a_first_upload_from_off_asks_nothing_about_the_values_either_side_holds() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    let at = |fields: Value, host: &str| with(fields, "host", json!(host));
    web.connections.put(&id(1), at(carried(1, "Prod", 1), "db.example.com"));
    web.connections
        .put(&id(3), at(carried(3, "Reports", 3), "theirs.example.com"));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, at(carried(1, "Prod", 1), "db.example.com"));
    mac.put(2, at(carried(2, "Only here", 2), "mine.example.com"));
    mac.put(3, at(carried(3, "Reports", 3), "mine.example.com"));
    mac.icloud.stop_signal().stop();

    mac.mover(false).first_upload().await.unwrap();

    assert!(mac.device.waiting().await.is_empty());
    assert_eq!(mac.get(1), Some(at(carried(1, "Prod", 1), "db.example.com")));
    assert_eq!(
        live(&server, 2).map(|fields| fields["host"].clone()),
        Some(json!("mine.example.com"))
    );
    assert_eq!(
        (
            mac.get(3).map(|fields| fields["host"].clone()),
            live(&server, 3).map(|fields| fields["host"].clone())
        ),
        (Some(json!("theirs.example.com")), Some(json!("theirs.example.com")))
    );
}

// The same rule from iCloud: devices that held a connection on iCloud move to the service and are asked nothing for it.
#[tokio::test]
async fn a_move_from_icloud_asks_nothing_for_the_values_the_device_held_there() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    let prod = with(carried(1, "Prod", 1), "host", json!("db.example.com"));
    mac.put(1, prod.clone());
    mac.icloud_pass().await;
    phone.put(1, prod.clone());
    phone.icloud_pass().await;

    mac.mover(true).move_to_service().await.unwrap();
    phone.mover(true).move_to_service().await.unwrap();

    assert!(mac.device.waiting().await.is_empty());
    assert!(phone.device.waiting().await.is_empty());
    assert_eq!(
        phone.get(1).map(|fields| fields["host"].clone()),
        Some(json!("db.example.com"))
    );
    assert_eq!(phone.device.sync.status().waiting_approvals, 0);
}

// The first upload's refill is a mark per kind in the state file, written before its pull, so a restart refills them
// again; only the kinds the personal scope alone holds take it, and the snapshot that ends it clears them.
#[tokio::test]
async fn a_first_upload_refills_by_per_kind_marks_that_its_snapshot_clears() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    web.connections.put(&id(1), carried(1, "Server's", 1));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Device's", 1));
    mac.icloud.stop_signal().stop();
    let (reached, release) = mac.device.wire.hold_next_pull(ScopeName::Personal);

    let marks = || async {
        mac.device
            .rows(RowRange::Table(Table::StoresKinds))
            .await
            .into_iter()
            .filter_map(|row| match row {
                Row::StoresKind(row) => Some((row.store, row.kind.as_str().to_owned())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let meanwhile = async {
        reached.notified().await;
        let during = marks().await;
        release.notify_one();
        during
    };
    let mover = mac.mover(false);
    let (uploaded, during) = tokio::join!(mover.first_upload(), meanwhile);

    uploaded.unwrap();
    assert_eq!(during, [("connections".to_owned(), "connection".to_owned())]);
    assert!(marks().await.is_empty());
    assert_eq!(mac.get(1), Some(carried(1, "Server's", 1)));
}

// A value the move took from the service is the device's base from then on: a change made on the service while the
// move ran, which a conflict pulls in the same pass, wins over it rather than meeting the marker again.
#[tokio::test]
async fn a_service_change_pulled_again_during_the_move_merges_against_what_the_move_took() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections
        .put(&id(1), with(carried(1, "Prod", 1), "icon_name", json!("server")));
    web.sync().await;
    phone.put(1, carried(1, "Prod (phone)", 1));
    phone.icloud_pass().await;
    let (reached, release) = phone.device.wire.hold_next_pull(ScopeName::Personal);

    let meanwhile = async {
        reached.notified().await;
        web.connections
            .put(&id(1), with(carried(1, "Prod", 1), "icon_name", json!("cloud")));
        web.sync().await;
        release.notify_one();
    };
    let mover = phone.mover(true);
    let (moved, ()) = tokio::join!(mover.move_to_service(), meanwhile);

    moved.unwrap();
    let merged = with(carried(1, "Prod (phone)", 1), "icon_name", json!("cloud"));
    assert_eq!(phone.get(1), Some(merged.clone()));
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(merged, MEMBER, Value::Null))
    );
}

// A move that stops short leaves iCloud stopped, so nothing the service brought reaches the zone, and the next call
// finishes it.
#[tokio::test]
async fn a_move_that_stops_short_keeps_icloud_stopped_and_finishes_when_called_again() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    web.connections.put(&id(9), carried(9, "Only on the service", 9));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.device.wire.drop_next_push();

    let first = mac.mover(true).move_to_service().await;
    let held_back = mac.icloud.run_pass(PassReason::Poll).await;
    let after_the_failure = (in_zone(&cloud, 9), mac.device.sync.mode());
    mac.mover(true).move_to_service().await.unwrap();

    assert!(first.is_err());
    assert_eq!(held_back.unwrap_err().code(), "sync.cancelled");
    assert_eq!(after_the_failure, (false, ServiceMode::TeamsOnly));
    assert!(
        live(&server, 1)
            .and_then(|fields| fields.get(MEMBER).cloned())
            .is_some()
    );
    assert_eq!(mac.get(9), Some(carried(9, "Only on the service", 9)));
    assert!(!in_zone(&cloud, 9));
    assert_eq!(mac.device.sync.mode(), ServiceMode::Personal);
}

// A restart in the middle of a move keeps iCloud from syncing the file it moved, with no CloudKit call, and the move
// goes on from what its first try committed when called again: the `moves` rows hold it open across the restart.
#[tokio::test]
async fn a_move_a_restart_cut_short_keeps_icloud_stopped_and_goes_on_from_its_bases() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    web.connections.put(&id(9), carried(9, "Only on the service", 9));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.device.wire.drop_next_push();
    let first = mac.mover(true).move_to_service().await;

    let device = DeviceBuilder::new(&server, "dev_mac")
        .teams_only(tablepro_sync::engine::QueryCarrier::nobody())
        .state(Arc::clone(&mac.device.state))
        .connections(
            Arc::clone(&mac.device.connections),
            Arc::clone(&mac.device.connections_file),
        )
        .keys(Arc::clone(&mac.device.keys))
        .seed(Arc::clone(&mac.device.seed))
        .build()
        .await;
    let icloud = Apple::engine(&device, &cloud, &mac.files, Some(USER));
    cloud.fail_next(tablepro_sync::api::cloudkit::CloudKitFailure::Network);
    let held_back = icloud.run_pass(PassReason::Poll).await;
    let called = cloud.account_status().await.is_ok();
    let restarted = Apple {
        device,
        icloud,
        files: Arc::clone(&mac.files),
        cloud: Arc::clone(&cloud),
    };
    let open = restarted.icloud.open_move().await.unwrap();
    restarted.mover(true).move_to_service().await.unwrap();

    assert!(first.is_err());
    assert_eq!(held_back.unwrap_err().code(), "sync.not_allowed");
    assert!(!called, "the moved file reached CloudKit");
    assert_eq!(open.map(|row| row.phase), Some(MovePhase::Open));
    assert_eq!(
        restarted.icloud.open_move().await.unwrap().map(|row| row.phase),
        Some(MovePhase::Done)
    );
    assert_eq!(restarted.get(9), Some(carried(9, "Only on the service", 9)));
    assert!(!in_zone(&cloud, 9));
    assert_eq!(restarted.device.sync.mode(), ServiceMode::Personal);
    assert_eq!(
        restarted.device.sync.move_row().await.unwrap().map(|row| row.phase),
        Some(MovePhase::Done)
    );
}

// A move back that a restart cut short keeps personal data resting on TablePro Sync until the person moves it again.
#[tokio::test]
async fn a_move_back_cut_short_keeps_personal_data_resting_on_the_service() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    cloud.fail_record(&record_name(Kind::Connection, &id(1)).unwrap(), 4);

    let back = mac.mover(false).move_to_icloud(plan.icloud_deletions).await;
    let device = DeviceBuilder::new(&server, "dev_mac")
        .state(Arc::clone(&mac.device.state))
        .connections(
            Arc::clone(&mac.device.connections),
            Arc::clone(&mac.device.connections_file),
        )
        .keys(Arc::clone(&mac.device.keys))
        .seed(Arc::clone(&mac.device.seed))
        .build()
        .await;
    mac.put(2, carried(2, "Edited while the move back waits", 2));
    device.sync().await;

    assert_eq!(plan.icloud_deletions, 1);
    assert!(back.is_err());
    assert_eq!(device.sync.mode(), ServiceMode::TeamsOnly);
    assert!(live(&server, 2).is_none());
}

// The values forbid iCloud between the move back's CloudKit deletion and its commit: the move commits nothing more,
// and personal data keeps resting on TablePro Sync with the move still open.
#[tokio::test]
async fn a_move_back_revoked_between_its_steps_commits_nothing_more() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();

    // The first three checks pass (the move's start, its open row and the deletion's request), the commit after does not.
    let back = mac.mover_revoked_after(3).move_to_icloud(plan.icloud_deletions).await;
    let row = mac.device.sync.move_row().await.unwrap();

    assert_eq!(back.unwrap_err().code(), "sync.not_allowed");
    assert_eq!(
        row.map(|row| (row.target, row.phase)),
        Some((tablepro_sync::api::state::Provider::ICloud, MovePhase::Open))
    );
    assert_eq!(mac.device.sync.mode(), ServiceMode::TeamsOnly);
}

// The values forbid iCloud right after the move back starts: its open row is refused at its commit, so personal data
// stays on TablePro Sync with no move back recorded (Codex round 4).
#[tokio::test]
async fn a_move_back_revoked_before_its_open_row_commits_records_no_move() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();

    let back = mac.mover_revoked_after(1).move_to_icloud(plan.icloud_deletions).await;
    let row = mac.device.sync.move_row().await.unwrap();

    assert_eq!(back.unwrap_err().code(), "sync.not_allowed");
    assert_ne!(
        row.map(|row| row.target),
        Some(tablepro_sync::api::state::Provider::ICloud)
    );
    assert_eq!(mac.device.sync.mode(), ServiceMode::Personal);
}

// A policy change that comes while a move commit holds its read waits for that commit to land, and the move's next
// step reads the change: the open row stands, nothing is deleted on iCloud, and the move back stops there
// (orchestrator ruling on 0055).
#[tokio::test]
async fn a_policy_change_during_a_move_commit_lands_after_it_and_stops_the_next_step() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    let gate = Arc::new(tablepro_account::PolicyGate::default());
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    // The second check is the open row's commit.
    let back = mac
        .mover_revoked_during(&gate, 2, &calls)
        .move_to_icloud(plan.icloud_deletions)
        .await;
    let row = mac.device.sync.move_row().await.unwrap();

    assert_eq!(back.unwrap_err().code(), "sync.not_allowed");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(
        row.map(|row| (row.target, row.phase)),
        Some((tablepro_sync::api::state::Provider::ICloud, MovePhase::Open))
    );
    assert!(in_zone(&cloud, 1));
}

// Only what the person confirmed leaves the zone: a record the device no longer holds for any other reason, as one
// deleted here while a policy kept the service from taking the deletion, stays on iCloud and comes back.
#[tokio::test]
async fn the_move_back_deletes_on_icloud_nothing_the_person_did_not_confirm() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    server.set_policies(Policies {
        personal_sync: false,
        ..Policies::default()
    });
    mac.device.sync().await;
    mac.device.connections.remove(&id(1));
    mac.device.sync().await;

    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    mac.mover(false).move_to_icloud(0).await.unwrap();
    let resumed = Apple::engine(&mac.device, &cloud, &mac.files, Some(USER));
    resumed.run_pass(PassReason::Launch).await.unwrap();

    assert_eq!(plan.icloud_deletions, 0);
    assert!(in_zone(&cloud, 1));
    assert_eq!(mac.get(1), Some(carried(1, "Prod", 1)));
}

// Phone B last synced with iCloud before Mac A edited and moved, then moved with no last pass. B never edited the
// record, so the copy A moved stands on the service and comes to B: B's older CloudKit copy is no edit of B's.
#[tokio::test]
async fn a_move_without_the_last_icloud_pass_takes_what_another_device_moved_over_an_older_copy() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.put(1, carried(1, "Prod (mac)", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    let moved = carried(1, "Prod (mac)", 1);
    assert_eq!(phone.get(1), Some(moved.clone()));
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(moved, MEMBER, Value::Null))
    );
}

// The same move with an edit B never sent: only what B changed since its own CloudKit copy goes up, beside the value
// A moved.
#[tokio::test]
async fn a_move_without_the_last_icloud_pass_sends_only_what_the_device_changed_since_its_own_copy() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.put(1, carried(1, "Prod (mac)", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.put(1, with(carried(1, "Prod", 1), "icon_name", json!("server")));

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    let merged = with(carried(1, "Prod (mac)", 1), "icon_name", json!("server"));
    assert_eq!(phone.get(1), Some(merged.clone()));
    assert_eq!(
        live(&server, 1).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(merged, MEMBER, Value::Null))
    );
}

// B deleted the record from its older copy while A edited it on iCloud and moved: as on iCloud itself, a content edit
// B never saw wins over B's deletion, and the record comes back to B.
#[tokio::test]
async fn a_move_without_the_last_icloud_pass_keeps_an_edit_another_device_moved_over_a_deletion_from_an_older_copy() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    let phone = Apple::on_icloud(&server, &cloud, "dev_phone").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    phone.icloud_pass().await;
    mac.put(1, carried(1, "Prod (mac)", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    phone.device.connections.remove(&id(1));

    phone.mover(true).move_to_service_without_icloud().await.unwrap();

    assert_eq!(phone.get(1), Some(carried(1, "Prod (mac)", 1)));
    assert_eq!(
        live(&server, 1).and_then(|fields| fields.get("name").cloned()),
        Some(json!("Prod (mac)"))
    );
}

// A second first upload that waited behind one that went through brings nothing: the bases the first one agreed stay,
// so an edit made between the two is not taken for a new arrival's and goes up.
#[tokio::test]
async fn a_first_upload_after_one_that_went_through_keeps_what_the_device_edited_since() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let web = on_the_service(&server).await;
    web.connections.put(&id(1), carried(1, "Server's", 1));
    web.sync().await;
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.icloud.stop_signal().stop();
    mac.mover(false).first_upload().await.unwrap();
    mac.put(1, carried(1, "Edited after the upload", 1));

    mac.mover(false).first_upload().await.unwrap();
    mac.device.sync().await;

    assert_eq!(mac.get(1), Some(carried(1, "Edited after the upload", 1)));
    assert_eq!(live(&server, 1), Some(carried(1, "Edited after the upload", 1)));
}

// A move back cut short leaves personal data resting until the person decides. Staying on TablePro Sync ends it: the
// row goes and personal sync goes on.
#[tokio::test]
async fn staying_on_tablepro_sync_over_a_move_back_cut_short_ends_it_and_personal_sync_goes_on() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    web.connections.remove(&id(1));
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    cloud.fail_record(&record_name(Kind::Connection, &id(1)).unwrap(), 4);
    let back = mac.mover(false).move_to_icloud(plan.icloud_deletions).await;

    let while_on_icloud = mac.mover(true).stay_on_service().await;
    mac.mover(false).stay_on_service().await.unwrap();
    mac.put(2, carried(2, "Edited once the person stayed", 2));
    mac.device.sync().await;

    assert!(back.is_err());
    assert_eq!(while_on_icloud.unwrap_err().code(), "sync.not_allowed");
    assert_eq!(mac.device.sync.move_row().await.unwrap(), None);
    assert_eq!(mac.device.sync.mode(), ServiceMode::Personal);
    assert_eq!(live(&server, 2), Some(carried(2, "Edited once the person stayed", 2)));
}

// More deletions than CloudKit takes in one operation: the plan's fetch and the move back's deletions go in calls it
// takes, and every record the person confirmed leaves the zone.
#[tokio::test]
async fn a_move_back_with_more_deletions_than_one_cloudkit_call_takes_deletes_them_all() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    for n in 1..=7 {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    for n in 1..=7 {
        web.connections.remove(&id(n));
    }
    web.sync().await;
    mac.device.sync().await;
    cloud.set_limits(200, 3, 2 << 20);

    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    mac.mover(false).move_to_icloud(plan.icloud_deletions).await.unwrap();

    assert_eq!(plan.icloud_deletions, 7);
    assert!(cloud.record_names(USER).is_empty());
}

// CloudKit as this device meets it while another device on iCloud sets the `name` field of `name`'s record to `value`
// right after this device's first fetch by name, before anything that follows it.
struct EditedAfterFirstFetch {
    inner: Arc<FakeCloudKit>,
    name: String,
    value: CloudKitValue,
    edited: std::sync::atomic::AtomicBool,
}

impl EditedAfterFirstFetch {
    fn edit(&self) {
        let Some(record) = self.inner.record(USER, &self.name) else {
            return;
        };
        let fields = record
            .fields
            .into_iter()
            .map(|mut field| {
                if field.name == "name" {
                    field.value = Some(self.value.clone());
                }
                field
            })
            .collect();
        self.inner.save_elsewhere(USER, &record.record_type, &self.name, fields);
    }
}

#[async_trait::async_trait]
impl CloudKitTransport for EditedAfterFirstFetch {
    async fn account_status(&self) -> Result<CloudKitAccount, CloudKitFailure> {
        self.inner.account_status().await
    }

    async fn ensure_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.inner.ensure_zone(account).await
    }

    async fn delete_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.inner.delete_zone(account).await
    }

    async fn fetch_changes(&self, account: String, token: Option<Vec<u8>>) -> Result<CloudKitChanges, CloudKitFailure> {
        self.inner.fetch_changes(account, token).await
    }

    async fn fetch_records(
        &self,
        account: String,
        names: Vec<String>,
    ) -> Result<Vec<CloudKitFetched>, CloudKitFailure> {
        let answers = self.inner.fetch_records(account, names).await?;
        if !self.edited.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.edit();
        }
        Ok(answers)
    }

    async fn modify(
        &self,
        account: String,
        saves: Vec<CloudKitRecord>,
        deletes: Vec<String>,
    ) -> Result<Vec<CloudKitOutcome>, CloudKitFailure> {
        self.inner.modify(account, saves, deletes).await
    }
}

// A device still on iCloud edits a record the move back is about to delete, after the move read the zone: each call
// reads its records again right before deleting them, so the edited copy stays on iCloud and the rest go. So does one
// edited into a copy this build cannot read.
#[tokio::test]
async fn a_record_edited_on_icloud_while_the_move_back_runs_stays_there() {
    for value in [
        CloudKitValue::Text("Edited on the phone".to_owned()),
        CloudKitValue::Int64(7),
    ] {
        let server = FakeServer::new();
        let cloud = Arc::new(FakeCloudKit::signed_in(USER));
        let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
        for n in 1..=2 {
            mac.put(n, carried(n, "Prod", i64::from(n)));
        }
        mac.icloud_pass().await;
        mac.mover(true).move_to_service().await.unwrap();
        let web = on_the_service(&server).await;
        for n in 1..=2 {
            web.connections.remove(&id(n));
        }
        web.sync().await;
        mac.device.sync().await;
        let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
        let phone = Arc::new(EditedAfterFirstFetch {
            inner: Arc::clone(&cloud),
            name: record_name(Kind::Connection, &id(1)).unwrap(),
            value: value.clone(),
            edited: std::sync::atomic::AtomicBool::new(false),
        });
        let mover = Mover::new(MoveParts {
            service: Arc::clone(&mac.device.sync),
            icloud: None,
            cloudkit: Some(phone as Arc<dyn CloudKitTransport>),
            files: Arc::clone(&mac.files) as Arc<dyn StateFiles>,
            icloud_account: Some(USER.to_owned()),
            allowed: Arc::new(|_| true),
            gate: Arc::default(),
        });

        mover.move_to_icloud(plan.icloud_deletions).await.unwrap();

        assert_eq!(plan.icloud_deletions, 2);
        assert!(
            in_zone(&cloud, 1),
            "the record edited on iCloud to {value:?} was deleted"
        );
        assert!(!in_zone(&cloud, 2));
    }
}

// CloudKit as this device calls it, each fetch by name and each deletion it answered, in order.
struct Recorded {
    inner: Arc<FakeCloudKit>,
    calls: std::sync::Mutex<Vec<(&'static str, Vec<String>)>>,
}

impl Recorded {
    fn note(&self, call: &'static str, names: Vec<String>) {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((call, names));
    }
}

#[async_trait::async_trait]
impl CloudKitTransport for Recorded {
    async fn account_status(&self) -> Result<CloudKitAccount, CloudKitFailure> {
        self.inner.account_status().await
    }

    async fn ensure_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.inner.ensure_zone(account).await
    }

    async fn delete_zone(&self, account: String) -> Result<(), CloudKitFailure> {
        self.inner.delete_zone(account).await
    }

    async fn fetch_changes(&self, account: String, token: Option<Vec<u8>>) -> Result<CloudKitChanges, CloudKitFailure> {
        self.inner.fetch_changes(account, token).await
    }

    async fn fetch_records(
        &self,
        account: String,
        names: Vec<String>,
    ) -> Result<Vec<CloudKitFetched>, CloudKitFailure> {
        let answers = self.inner.fetch_records(account, names.clone()).await?;
        self.note("fetch", names);
        Ok(answers)
    }

    async fn modify(
        &self,
        account: String,
        saves: Vec<CloudKitRecord>,
        deletes: Vec<String>,
    ) -> Result<Vec<CloudKitOutcome>, CloudKitFailure> {
        let outcomes = self.inner.modify(account, saves, deletes.clone()).await?;
        self.note("delete", deletes);
        Ok(outcomes)
    }
}

// CloudKit takes fewer names in a fetch than in a deletion: each deletion still follows a fetch of the same names right
// before it, so no record is deleted on a copy read before another call.
#[tokio::test]
async fn each_move_back_deletion_follows_a_fetch_of_its_own_names() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    for n in 1..=4 {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    let web = on_the_service(&server).await;
    for n in 1..=4 {
        web.connections.remove(&id(n));
    }
    web.sync().await;
    mac.device.sync().await;
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    cloud.set_fetch_limit(2);
    let recorded = Arc::new(Recorded {
        inner: Arc::clone(&cloud),
        calls: std::sync::Mutex::default(),
    });
    let mover = Mover::new(MoveParts {
        service: Arc::clone(&mac.device.sync),
        icloud: None,
        cloudkit: Some(Arc::clone(&recorded) as Arc<dyn CloudKitTransport>),
        files: Arc::clone(&mac.files) as Arc<dyn StateFiles>,
        icloud_account: Some(USER.to_owned()),
        allowed: Arc::new(|_| true),
        gate: Arc::default(),
    });

    mover.move_to_icloud(plan.icloud_deletions).await.unwrap();

    let calls = recorded
        .calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let deletions: Vec<usize> = (0..calls.len()).filter(|&at| calls[at].0 == "delete").collect();
    assert_eq!(plan.icloud_deletions, 4);
    assert!(!deletions.is_empty());
    for at in deletions {
        let (before, fetched) = &calls[at - 1];
        assert_eq!(*before, "fetch", "{calls:?}");
        assert!(calls[at].1.iter().all(|name| fetched.contains(name)), "{calls:?}");
    }
    assert!(cloud.record_names(USER).is_empty());
}

// TablePro Sync, then Off, then TablePro Sync again: the file kept this sign-in's bases, so the return goes on from
// them. A field only the Mac changed while off goes up, one only the server changed comes down, and a field both
// changed waits for the person with each side's value, the server's in the store until then. Keep Mine sends the Mac's.
#[tokio::test]
async fn tablepro_sync_chosen_again_after_off_keeps_the_edits_made_while_off() {
    use tablepro_sync::api::control::ConflictChoice;

    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.icloud.stop_signal().stop();
    for n in 1..=3 {
        mac.put(n, carried(n, "Prod", i64::from(n)));
    }
    mac.mover(false).first_upload().await.unwrap();
    // The app keeps TablePro Sync, which takes the finished upload's row, and later picks Off.
    mac.device.sync.clear_done_move().await.unwrap();
    let web = on_the_service(&server).await;
    mac.device.sync.set_mode(ServiceMode::TeamsOnly).await;
    let named = |n: u8, name: &str| with(carried(n, "Prod", i64::from(n)), "name", json!(name));
    mac.put(1, named(1, "Mac's while off"));
    mac.put(2, named(2, "Mac's while off"));
    mac.put(3, with(carried(3, "Prod", 3), "icon_name", json!("server")));
    web.connections.put(&id(2), named(2, "Web's"));
    web.connections.put(&id(3), named(3, "Web's"));
    web.sync().await;

    mac.mover(false).first_upload().await.unwrap();
    let conflicts = mac.device.sync.conflicts().await.unwrap();
    let name_of = |fields: Option<Value>| fields.and_then(|fields| fields.get("name").cloned());

    assert_eq!(name_of(live(&server, 1)), Some(json!("Mac's while off")));
    let both = with(named(3, "Web's"), "icon_name", json!("server"));
    assert_eq!(mac.get(3), Some(both.clone()));
    assert_eq!(
        live(&server, 3).map(|fields| with(fields, MEMBER, Value::Null)),
        Some(with(both, MEMBER, Value::Null))
    );
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].key.record_id, id(2));
    assert_eq!(conflicts[0].fields, ["name"]);
    assert_eq!(name_of(conflicts[0].mine.clone()), Some(json!("Mac's while off")));
    assert_eq!(name_of(conflicts[0].theirs.clone()), Some(json!("Web's")));
    assert_eq!(name_of(mac.get(2)), Some(json!("Web's")));
    assert_eq!(name_of(live(&server, 2)), Some(json!("Web's")));

    // Decide Later: a later pass that brings another field of the record keeps the question open.
    web.connections
        .put(&id(2), with(named(2, "Web's"), "icon_name", json!("server")));
    web.sync().await;
    mac.device.sync().await;
    let still = mac.device.sync.conflicts().await.unwrap();
    assert_eq!(still.len(), 1, "{still:?}");
    assert_eq!(name_of(still[0].mine.clone()), Some(json!("Mac's while off")));
    assert_eq!(name_of(live(&server, 2)), Some(json!("Web's")));

    mac.device
        .sync
        .resolve_conflict(still[0].key.clone(), still[0].digest, ConflictChoice::KeepMine)
        .await
        .unwrap();
    mac.device.sync().await;

    assert_eq!(name_of(mac.get(2)), Some(json!("Mac's while off")));
    assert_eq!(name_of(live(&server, 2)), Some(json!("Mac's while off")));
    assert_eq!(mac.device.sync.mode(), ServiceMode::Personal);
}

// After a move back to iCloud, what the service file agreed says nothing of the stores iCloud filled: TablePro Sync
// chosen later from Off is a first upload, so a record deleted on iCloud since comes back from the server rather than
// going as a deletion.
#[tokio::test]
async fn tablepro_sync_chosen_after_a_move_back_and_off_starts_over() {
    let server = FakeServer::new();
    let cloud = Arc::new(FakeCloudKit::signed_in(USER));
    let mac = Apple::on_icloud(&server, &cloud, "dev_mac").await;
    mac.put(1, carried(1, "Prod", 1));
    mac.icloud_pass().await;
    mac.mover(true).move_to_service().await.unwrap();
    mac.device.sync.clear_done_move().await.unwrap();
    let plan = mac.mover(false).plan_move_to_icloud().await.unwrap();
    mac.mover(false).move_to_icloud(plan.icloud_deletions).await.unwrap();
    mac.device.sync.clear_done_move().await.unwrap();
    mac.device.connections.remove(&id(1));

    mac.mover(false).first_upload().await.unwrap();

    assert_eq!(mac.get(1), Some(carried(1, "Prod", 1)));
    assert!(live(&server, 1).is_some());
}
