// The connection library's adapters over the core's own stores on the CloudKit path (0054, Adapters): what a Mac and
// an iOS build write reads into the stores and sends nothing back, an edit goes up as the one member it changed, and
// what a connection the library does not hold owns stays on the device.

use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_records::record_id::{column_layout_category, shortened, uuid_id};
use tablepro_records::record_id::{favourite_database, favourite_table, table_folder_item};
use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{
    ConnectionProject, ConnectionProjectName, ConnectionStore, DatabaseEnvironment, FavouriteTable, SavedConnection,
    SavedQueryDatabase, SavedQueryWrite, StoragePaths, TableRef, TableScope,
};
use tablepro_sync::adapters::library::{self, StoreStanding};
use tablepro_sync::adapters::saved_queries::SavedQueryAdapter;
use tablepro_sync::adapters::settings::{ConnectionStanding, SettingsAdapter};
use tablepro_sync::api::cloudkit::CloudKitTransport;
use tablepro_sync::api::control::{NewIdentityChoice, PassReason, SyncControl};
use tablepro_sync::api::state::StateFiles;
use tablepro_sync::api::{AdapterError, HostSettings, RecordAdapter, SettingsDocument};
use tablepro_sync::cloudkit::fetch::{Categories, FetchReport, Fetcher};
use tablepro_sync::cloudkit::modify::{CloudKitSync, PushReport, Pusher, Waits};
use tablepro_sync::engine::{Clock, StopSignal};
use tempfile::TempDir;
use uuid::Uuid;

use crate::support::{A, B, C, D, Rig, USER};

#[derive(Default)]
struct MacSettings(Mutex<Vec<SettingsDocument>>);

#[async_trait]
impl HostSettings for MacSettings {
    fn kind(&self) -> Kind {
        Kind::MacosSettings
    }

    async fn categories(&self) -> Result<Vec<SettingsDocument>, AdapterError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn apply(&self, category: String, document: Option<Value>) -> Result<(), AdapterError> {
        let mut held = self.0.lock().unwrap();
        held.retain(|settings| settings.category != category);
        if let Some(document) = document {
            held.push(SettingsDocument {
                category,
                document: Some(document),
            });
        }
        Ok(())
    }
}

struct Shelf {
    rig: Rig,
    _dir: TempDir,
    store: ConnectionStore,
    history: SavedQueryDatabase,
    settings: Arc<MacSettings>,
}

impl Shelf {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        Self {
            rig: Rig::new().await,
            store: ConnectionStore::new(&paths),
            history: SavedQueryDatabase::open(&paths).await.unwrap(),
            settings: Arc::new(MacSettings::default()),
            _dir: dir,
        }
    }

    // As the app's hosts build them, so settings and saved queries read their owner's standing from this library.
    fn adapters(&self) -> Vec<Arc<dyn RecordAdapter>> {
        let standing = Arc::new(StoreStanding(self.store.clone())) as Arc<dyn ConnectionStanding>;
        let mut adapters: Vec<Arc<dyn RecordAdapter>> = vec![Arc::new(SettingsAdapter::new(
            Arc::clone(&self.settings) as Arc<dyn HostSettings>,
            Some(Arc::clone(&standing)),
        ))];
        adapters.extend(library::adapters(
            &self.store,
            Some(&self.history),
            library::DriverNames::Mac,
            library::Provider::ICloud,
            None,
        ));
        adapters.extend(SavedQueryAdapter::all(&self.history, Some(standing)));
        adapters
    }

    fn fetcher<'a>(&'a self, adapters: &'a [Arc<dyn RecordAdapter>]) -> Fetcher<'a> {
        Fetcher::new(
            self.rig.cloud.as_ref(),
            self.rig.state.as_ref(),
            adapters,
            Categories::new(Kind::ALL),
        )
        .unwrap()
    }

    async fn fetch(&self) -> FetchReport {
        let adapters = self.adapters();
        self.fetcher(&adapters).fetch().await.unwrap()
    }

    async fn push(&self) -> PushReport {
        let adapters = self.adapters();
        let fetcher = self.fetcher(&adapters);
        let mut waits = Waits::default();
        Pusher::new(&fetcher, &StopSignal::new(), self.rig.clock.now_ms())
            .push(&mut waits, None)
            .await
            .unwrap()
    }
}

fn mac_tunnel() -> Value {
    json!({
        "agent_socket_path": "", "auth_method": "SSH Agent", "enabled": true, "host": "bastion",
        "jump_hosts": [{"auth_method": "SSH Agent", "host": "edge", "id": "9E5B6C0B-1C11-4C5B-9C8B-8E3C2C1A0B01",
            "private_key_path": "", "username": "a"}],
        "port": 22, "private_key_path": "", "remote_file_access": "readOnlyCopy", "remote_file_path": "",
        "totp_algorithm": "SHA1", "totp_digits": 6, "totp_mode": "none", "totp_period": 30, "username": "ops",
    })
}

fn mac_connection() -> Value {
    json!({
        "name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432, "database": "shop",
        "username": "app", "color": "Blue", "safe_mode_level": "alertFull", "sort_order": 3, "is_favorite": true,
        "group_id": B, "tag_ids": [C], "ai_policy": "askEachTime", "startup_commands": "SET search_path TO shop",
        "ssh_config": mac_tunnel(),
        "ssl_config": {"ca_certificate_path": "", "client_certificate_path": "", "client_key_path": "",
            "mode": "Preferred"},
        "schema_version": 1,
    })
}

// Every kind a Mac writes, as it writes it.
fn save_mac_library(rig: &Rig) {
    rig.save_elsewhere(Kind::Connection, A, &mac_connection());
    rig.save_elsewhere(
        Kind::Group,
        B,
        &json!({"name": "Work", "color": "None", "sort_order": 0, "schema_version": 1}),
    );
    rig.save_elsewhere(
        Kind::Tag,
        C,
        &json!({"name": "prod", "color": "Red", "is_preset": false, "schema_version": 1}),
    );
    rig.save_elsewhere(
        Kind::SshProfile,
        D,
        &json!({
            "name": "edge", "host": "edge.example.com", "username": "", "auth_method": "Password",
            "private_key_path": "", "agent_socket_path": "", "totp_mode": "none", "totp_algorithm": "SHA1",
            "totp_digits": 6, "totp_period": 30, "schema_version": 1,
        }),
    );
    rig.save_elsewhere(
        Kind::CredentialProfile,
        B,
        &json!({"name": "ops", "username": "ops", "password_mode": "stored", "sort_order": 0, "schema_version": 1}),
    );
    rig.save_elsewhere(
        Kind::TableFolder,
        D,
        &json!({"connection_id": A, "database": "shop", "name": "Billing", "created_at": 1_000, "updated_at": 2_000,
            "schema_version": 1}),
    );
    let connection = Uuid::parse_str(A).unwrap();
    rig.save_elsewhere(
        Kind::FavouriteTable,
        &favourite_table(connection, Some("shop"), None, "orders").id,
        &json!({"connection_id": A, "database": "shop", "name": "orders", "schema_version": 1}),
    );
    rig.save_elsewhere(
        Kind::FavouriteDatabase,
        &favourite_database(connection, "shop"),
        &json!({"connection_id": A, "database": "shop", "environment": "production", "schema_version": 1}),
    );
    let item = table_folder_item(Uuid::parse_str(A).unwrap(), "shop", None, "orders");
    rig.save_elsewhere(
        Kind::TableFolderItem,
        &item,
        &json!({"connection_id": A, "database": "shop", "name": "orders", "folder_id": D, "schema_version": 1}),
    );
}

#[tokio::test]
async fn a_mac_library_reads_into_the_stores_and_a_push_after_it_sends_nothing() {
    let shelf = Shelf::new().await;
    save_mac_library(&shelf.rig);

    shelf.fetch().await;
    let pushed = shelf.push().await;
    let list = shelf.store.list_blocking().unwrap();
    let folders = shelf.history.table_folders().contents().await.unwrap();

    assert_eq!(pushed.queued, 0, "{pushed:?}");
    assert_eq!(list.connections.len(), 1);
    assert_eq!(list.connections[0].name, "Shop");
    assert_eq!(
        list.connections[0].ssh.as_ref().map(|ssh| ssh.host.as_str()),
        Some("bastion")
    );
    assert!(list.is_favorite(list.connections[0].id));
    assert_eq!((list.groups.len(), list.tags.len()), (1, 1));
    assert_eq!((list.ssh_profiles.len(), list.credential_profiles.len()), (1, 1));
    assert_eq!((folders.folders.len(), folders.items.len()), (1, 1));
    let favourites = shelf.history.favourites().contents().await.unwrap();
    assert_eq!((favourites.tables.len(), favourites.databases.len()), (1, 1));
}

#[tokio::test]
async fn a_copy_an_ios_build_wrote_reads_in_and_sends_nothing_back() {
    let shelf = Shelf::new().await;
    let ios = json!({
        "name": "Orders", "type": "MySQL", "host": "db", "port": 3306, "database": "shop", "username": "app",
        "color": "Red", "safe_mode_level": "off", "sort_order": 0, "is_favorite": false, "schema_version": 1,
        "ssl_config": {"ca_certificate_path": "", "client_certificate_path": "", "client_key_path": "",
            "mode": "Disabled"},
    });
    shelf.rig.save_elsewhere(Kind::Connection, A, &ios);

    shelf.fetch().await;
    let pushed = shelf.push().await;

    assert_eq!(shelf.store.list_blocking().unwrap().connections.len(), 1);
    assert_eq!(pushed.queued, 0, "{pushed:?}");
    assert_eq!(
        shelf.rig.zone_fields(Kind::Connection, A).unwrap()["safe_mode_level"],
        json!("off")
    );
}

// The Apple apps read the two paths themselves: the Mac opens one and iOS the other.
#[tokio::test]
async fn an_apple_store_keeps_a_duckdb_record_s_two_paths_apart() {
    let shelf = Shelf::new().await;
    let sales = json!({
        "name": "Sales", "type": "DuckDB", "host": "localhost", "port": 0, "database": "/var/mobile/sales.duckdb",
        "username": "", "safe_mode_level": "silent", "sort_order": 0, "is_favorite": false, "schema_version": 1,
        "additional_fields": [{"id": "duckdbFilePath", "value": "/Users/ana/sales.duckdb"}],
    });
    shelf.rig.save_elsewhere(Kind::Connection, A, &sales);

    shelf.fetch().await;
    let pushed = shelf.push().await;

    let saved = shelf.store.list_blocking().unwrap().connections[0].clone();
    assert_eq!(saved.database, "/var/mobile/sales.duckdb");
    assert_eq!(
        saved
            .details
            .additional_fields
            .get("duckdbFilePath")
            .map(String::as_str),
        Some("/Users/ana/sales.duckdb")
    );
    assert_eq!(pushed.queued, 0, "{pushed:?}");
}

#[tokio::test]
async fn a_rename_goes_up_as_the_one_member_it_changed() {
    let shelf = Shelf::new().await;
    save_mac_library(&shelf.rig);
    shelf.fetch().await;
    let before = shelf.rig.zone_fields(Kind::Connection, A).unwrap();
    let id = shelf.store.list_blocking().unwrap().connections[0].id;

    shelf
        .store
        .update_blocking(id, |saved| saved.name = "Shop 2".to_owned())
        .unwrap();
    let pushed = shelf.push().await;
    let mut after = shelf.rig.zone_fields(Kind::Connection, A).unwrap();

    assert_eq!(pushed.queued, 1, "{pushed:?}");
    assert_eq!(after["name"], json!("Shop 2"));
    after["name"] = before["name"].clone();
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_folder_without_its_connection_is_held_by_id_and_the_zone_keeps_it() {
    let shelf = Shelf::new().await;
    shelf.rig.save_elsewhere(
        Kind::TableFolder,
        D,
        &json!({"database": "shop", "name": "Billing", "created_at": 1_000, "updated_at": 2_000, "schema_version": 1}),
    );

    shelf.fetch().await;
    let pushed = shelf.push().await;

    assert!(
        shelf
            .history
            .table_folders()
            .contents()
            .await
            .unwrap()
            .folders
            .is_empty()
    );
    assert_eq!(pushed.queued, 0, "{pushed:?}");
    assert!(shelf.rig.zone_fields(Kind::TableFolder, D).is_some());
}

#[tokio::test]
async fn a_favourite_the_mac_keeps_under_its_alias_too_meets_both_records_and_its_alias_deletion() {
    let shelf = Shelf::new().await;
    let ids = favourite_table(Uuid::parse_str(A).unwrap(), Some("shop"), None, "a|b");
    let alias = ids.alias.clone().unwrap();
    let fields = json!({"connection_id": A, "database": "shop", "name": "a|b", "schema_version": 1});
    shelf.rig.save_elsewhere(Kind::FavouriteTable, &ids.id, &fields);
    shelf.rig.save_elsewhere(Kind::FavouriteTable, &alias, &fields);

    shelf.fetch().await;
    let pushed = shelf.push().await;
    let held = shelf.history.favourites().contents().await.unwrap().tables.len();
    shelf.rig.delete_elsewhere(Kind::FavouriteTable, &alias);
    shelf.fetch().await;

    assert_eq!(pushed.queued, 0, "{pushed:?}");
    assert_eq!(held, 1);
    assert!(shelf.history.favourites().contents().await.unwrap().tables.is_empty());
}

// iCloud's Production holds neither the project type nor either member's field yet, so a project and the project a
// group is filed in stay on the device: nothing goes up for them, and a group the Mac saves again keeps its project.
#[tokio::test]
async fn projects_stay_on_the_device_until_icloud_holds_them_and_a_pull_keeps_the_filing() {
    let shelf = Shelf::new().await;
    save_mac_library(&shelf.rig);
    shelf.fetch().await;
    let project = shelf
        .store
        .create_project_blocking(ConnectionProject::new(ConnectionProjectName::new("Acme").unwrap()))
        .unwrap();
    let group = shelf.store.list_blocking().unwrap().groups[0].id;
    shelf
        .store
        .move_groups_to_project_blocking(&[group], Some(project.id))
        .unwrap();

    let pushed = shelf.push().await;
    shelf.rig.save_elsewhere(
        Kind::Group,
        B,
        &json!({"name": "Work 2", "color": "None", "sort_order": 0, "schema_version": 1}),
    );
    shelf.fetch().await;

    assert_eq!(pushed.queued, 0, "{pushed:?}");
    assert!(
        shelf
            .rig
            .zone_fields(Kind::ConnectionProject, &uuid_id(project.id))
            .is_none()
    );
    let list = shelf.store.list_blocking().unwrap();
    assert_eq!(list.groups[0].name.as_str(), "Work 2");
    assert_eq!(list.effective_group_project(group), Some(project.id));
}

// A connection a link opened: the app gives it a fresh id and never saves it.
const LINK: &str = "0C3B6E2A-7D41-4F8B-9E25-5A1D3C7B9F60";

fn saved_connection(id: Uuid, name: &str) -> SavedConnection {
    serde_json::from_value(json!({
        "id": id, "name": name, "driver_id": "PostgreSQL", "host": "db.internal", "port": 5432, "database": "shop",
        "username": "app", "tls": {"mode": "verify_full"}, "safe_mode": "alert_full", "external_access": "read_only",
        "ai_policy": "ask",
    }))
    .unwrap()
}

// What a session on `owner` leaves in the stores, with the kind and id each one goes up as.
async fn use_session(shelf: &Shelf, owner: Uuid) -> Vec<(Kind, String)> {
    let layout = column_layout_category(owner, Some("shop"), Some("public"), "orders");
    shelf
        .settings
        .apply(layout.clone(), Some(json!({"columnWidths": {"id": 80}})))
        .await
        .unwrap();
    let favourites = shelf.history.favourites();
    favourites
        .add_table(&FavouriteTable {
            connection_id: owner,
            database: Some("shop".to_owned()),
            schema: None,
            name: "orders".to_owned(),
        })
        .await
        .unwrap();
    favourites
        .set_database(owner, "shop", DatabaseEnvironment::Production)
        .await
        .unwrap();
    let folders = shelf.history.table_folders();
    let folder = folders
        .create(
            TableScope {
                connection_id: owner,
                database: "shop".to_owned(),
                schema: "public".to_owned(),
            },
            "Billing",
        )
        .await
        .unwrap();
    folders
        .file(
            &[TableRef {
                connection_id: owner,
                database: "shop".to_owned(),
                schema: "public".to_owned(),
                name: "orders".to_owned(),
            }],
            folder.id,
        )
        .await
        .unwrap();
    let query = Uuid::from_u128(0x5A);
    shelf
        .history
        .saved_queries()
        .write(&SavedQueryWrite {
            queries: vec![SavedQuery {
                id: query,
                name: "Orders".to_owned(),
                query: "SELECT * FROM orders".to_owned(),
                connection_id: Some(owner),
                connection_name: "shop".to_owned(),
                keyword: None,
                folder_id: None,
                order: 0,
                created_at: SystemTime::UNIX_EPOCH,
                updated_at: SystemTime::UNIX_EPOCH,
            }],
            ..SavedQueryWrite::default()
        })
        .await
        .unwrap();
    vec![
        (Kind::MacosSettings, shortened(Kind::MacosSettings, layout)),
        (
            Kind::FavouriteTable,
            favourite_table(owner, Some("shop"), None, "orders").id,
        ),
        (Kind::FavouriteDatabase, favourite_database(owner, "shop")),
        (Kind::TableFolder, uuid_id(folder.id)),
        (
            Kind::TableFolderItem,
            table_folder_item(owner, "shop", Some("public"), "orders"),
        ),
        (Kind::SavedQuery, uuid_id(query)),
    ]
}

// #4423: the library, not a list of session-only ids, says what syncs, so a connection saved mid-session sends its
// records on the next push.
#[tokio::test]
async fn records_of_a_connection_the_library_does_not_hold_stay_on_the_device_until_it_is_saved() {
    let shelf = Shelf::new().await;
    let link = Uuid::parse_str(LINK).unwrap();
    // The library holds another connection, so the link's owner is missing from a list that was read, not loading.
    shelf
        .store
        .upsert_blocking(saved_connection(Uuid::parse_str(A).unwrap(), "Shop"))
        .unwrap();
    shelf.push().await;
    let records = use_session(&shelf, link).await;

    let unsaved = shelf.push().await;
    let leaked: Vec<&(Kind, String)> = records
        .iter()
        .filter(|(kind, id)| shelf.rig.zone_fields(*kind, id).is_some())
        .collect();
    shelf.store.upsert_blocking(saved_connection(link, "Link")).unwrap();
    let saved = shelf.push().await;

    assert_eq!(unsaved.queued, 0, "{unsaved:?}");
    assert!(leaked.is_empty(), "{leaked:?}");
    assert_eq!(saved.queued, records.len() + 1, "{saved:?}");
    for (kind, id) in &records {
        assert!(shelf.rig.zone_fields(*kind, id).is_some(), "{}", kind.as_str());
    }
    assert!(shelf.rig.zone_fields(Kind::Connection, &uuid_id(link)).is_some());
}

impl Shelf {
    fn sync(&self, last_account: Option<&str>) -> CloudKitSync {
        self.rig.sync_of(
            Arc::clone(&self.rig.cloud) as Arc<dyn CloudKitTransport>,
            Arc::clone(&self.rig.files) as Arc<dyn StateFiles>,
            self.adapters(),
            last_account,
        )
    }

    fn held(&self) -> Vec<Uuid> {
        let list = self.store.list_blocking().unwrap();
        list.connections.iter().map(|saved| saved.id).collect()
    }

    // The connections whose secrets and leftovers on this device go.
    fn left_behind(&self) -> Vec<Uuid> {
        let deleted = self.store.read_library_blocking().unwrap().deleted_elsewhere;
        assert_eq!(
            self.store.has_secrets_to_delete_blocking().unwrap(),
            !deleted.is_empty(),
            "the secrets go with the rest or stay with it"
        );
        deleted
    }
}

fn save_two(rig: &Rig) {
    for (id, name) in [(A, "Shop"), (C, "Kept")] {
        rig.save_elsewhere(
            Kind::Connection,
            id,
            &json!({"name": name, "type": "PostgreSQL", "host": "db.internal", "port": 5432, "schema_version": 1}),
        );
    }
}

#[tokio::test]
async fn a_deletion_the_zone_names_leaves_nothing_on_this_device() {
    let shelf = Shelf::new().await;
    save_two(&shelf.rig);
    shelf.fetch().await;

    shelf.rig.delete_elsewhere(Kind::Connection, A);
    shelf.fetch().await;

    assert_eq!(shelf.held(), [Uuid::parse_str(C).unwrap()]);
    assert_eq!(shelf.left_behind(), [Uuid::parse_str(A).unwrap()]);
}

// A record a full fetch no longer lists leaves the library, but nothing says a person deleted it.
#[tokio::test]
async fn a_connection_a_full_fetch_no_longer_lists_keeps_what_this_device_has_for_it() {
    let shelf = Shelf::new().await;
    // An older record the zone still holds: this is the zone the connections came from.
    shelf.rig.save_elsewhere(Kind::Group, B, &json!({"name": "oldest"}));
    save_two(&shelf.rig);
    shelf.fetch().await;

    shelf.rig.delete_elsewhere(Kind::Connection, A);
    shelf.rig.cloud.expire_tokens(USER);
    let report = shelf.fetch().await;

    assert!(report.full);
    assert_eq!(shelf.held(), [Uuid::parse_str(C).unwrap()]);
    assert!(shelf.left_behind().is_empty());
}

#[tokio::test]
async fn a_zone_the_person_removed_deletes_no_connection_here() {
    let shelf = Shelf::new().await;
    save_two(&shelf.rig);
    let sync = shelf.sync(None);
    sync.run_pass(PassReason::Launch).await.unwrap();

    shelf.rig.cloud.remove_zone_by_user(USER);
    let _ = sync.run_pass(PassReason::Poll).await;

    assert_eq!(shelf.held().len(), 2);
    assert!(shelf.left_behind().is_empty());
}

#[tokio::test]
async fn start_empty_on_another_icloud_account_is_no_deletion() {
    let shelf = Shelf::new().await;
    save_two(&shelf.rig);
    let sync = shelf.sync(None);
    sync.run_pass(PassReason::Launch).await.unwrap();

    shelf.rig.cloud.switch_account(Some("_9a8b7c"));
    sync.run_pass(PassReason::AccountChanged).await.unwrap();
    let plan = sync.plan_new_identity().await.unwrap();
    sync.choose_for_new_identity(NewIdentityChoice::StartEmpty, plan.account)
        .await
        .unwrap();

    assert!(shelf.held().is_empty());
    assert!(shelf.left_behind().is_empty());
}
