// The connection library's adapters over the core's own stores on the TablePro Sync path (0054, Adapters, Rules for
// both providers): two devices converge on every kind connections.json and the history database hold, what only one
// device holds stays there, and a Local only connection never reaches the server.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_core::TlsMode;
use tablepro_records::Kind;
use tablepro_records::record_id::uuid_id;
use tablepro_storage::{
    ConnectionColor, ConnectionGroup, ConnectionGroupName, ConnectionProject, ConnectionProjectName, ConnectionStore,
    ConnectionTagName, CredentialProfile, DatabaseEnvironment, FavouriteTable, LibraryWrite, SavedConnection,
    SavedQueryDatabase, SavedSshConfig, SocksProxy, SshProfile, StorageError, StoragePaths, TableRef, TableScope,
};
use tablepro_sync::adapters::library;
use tablepro_sync::api::control::{NewIdentityChoice, SyncCategories, SyncControl};
use tablepro_sync::api::ids::{KindName, ScopeName};
use tablepro_sync::api::{AdapterError, LocalChange, LocalRecords, RecordAdapter, StoreStamp};
use tablepro_sync_testing::FakeServer;
use tempfile::TempDir;
use uuid::Uuid;

use super::harness::{Device, DeviceBuilder, account, stored_personal};

struct Library {
    _dir: TempDir,
    store: ConnectionStore,
    history: SavedQueryDatabase,
}

impl Library {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        let store = ConnectionStore::new(&paths);
        let history = SavedQueryDatabase::open(&paths).await.unwrap();
        Self {
            _dir: dir,
            store,
            history,
        }
    }

    fn adapters(&self) -> Vec<Arc<dyn RecordAdapter>> {
        self.adapters_naming(library::DriverNames::Mac)
    }

    fn adapters_naming(&self, names: library::DriverNames) -> Vec<Arc<dyn RecordAdapter>> {
        library::adapters(
            &self.store,
            Some(&self.history),
            names,
            library::Provider::TableproSync,
            None,
        )
    }

    async fn device(&self, server: &Arc<FakeServer>, row: &str) -> Device {
        DeviceBuilder::new(server, row)
            .core_stores(self.adapters())
            .build()
            .await
    }

    // As Linux and Windows build it.
    async fn core_device(&self, server: &Arc<FakeServer>, row: &str) -> Device {
        DeviceBuilder::new(server, row)
            .core_stores(self.adapters_naming(library::DriverNames::Core))
            .build()
            .await
    }
}

impl Library {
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

const CONNECTION: u128 = 0x6F1C_2A9E_0B4D_4C8E_9A51_3D7E_2B1F_0C44;

fn connection(id: u128, name: &str) -> SavedConnection {
    serde_json::from_value(json!({
        "id": Uuid::from_u128(id),
        "name": name,
        "driver_id": "PostgreSQL",
        "host": "db.internal",
        "port": 5432,
        "database": "shop",
        "username": "app",
        "tls": {"mode": "verify_full"},
        "safe_mode": "alert_full",
        "external_access": "read_only",
        "ai_policy": "ask",
        "ssh": {"host": "bastion", "port": 22, "username": "ops", "auth": {"kind": "agent"},
            "jump_hosts": ["jump@edge:2222"]},
        "startup_sql": "SET search_path TO shop",
    }))
    .unwrap()
}

async fn seed(library: &Library) -> (Uuid, Uuid) {
    let store = &library.store;
    let group = store
        .create_group_blocking(ConnectionGroup {
            color: Some(ConnectionColor::Teal),
            ..ConnectionGroup::new(ConnectionGroupName::new("Work").unwrap(), None)
        })
        .unwrap();
    let tag = store
        .create_tag_blocking(ConnectionTagName::new("prod").unwrap(), ConnectionColor::Red)
        .unwrap();
    let project = store
        .create_project_blocking(ConnectionProject::new(ConnectionProjectName::new("Acme").unwrap()))
        .unwrap();
    store
        .move_groups_to_project_blocking(&[group.id], Some(project.id))
        .unwrap();
    let mut saved = connection(CONNECTION, "Shop");
    saved.group_id = Some(group.id);
    saved.tags = vec![tag.id];
    store.upsert_blocking(saved).unwrap();
    let profile: SshProfile = serde_json::from_value(json!({
        "id": Uuid::from_u128(7), "name": "edge", "host": "edge.example.com", "auth": {"kind": "agent"},
    }))
    .unwrap();
    let credentials: CredentialProfile = serde_json::from_value(json!({
        "id": Uuid::from_u128(8), "name": "ops", "username": "ops", "password": {"mode": "prompt"},
    }))
    .unwrap();
    // Profiles are written only through the checked library write, which writes the whole library.
    let over = store.read_library_blocking().unwrap().digest;
    store
        .replace_library_blocking(
            over.as_deref(),
            |list| {
                Ok::<_, StorageError>(LibraryWrite {
                    connections: list.connections.to_vec(),
                    groups: list.groups.to_vec(),
                    tags: list.tags.to_vec(),
                    favorites: list.favorites.to_vec(),
                    projects: list.projects.to_vec(),
                    ssh_profiles: vec![profile],
                    credential_profiles: vec![credentials],
                    removing: Vec::new(),
                })
            },
            |_| true,
        )
        .unwrap();
    let folders = library.history.table_folders();
    let folder = folders
        .create(
            TableScope {
                connection_id: Uuid::from_u128(CONNECTION),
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
                connection_id: Uuid::from_u128(CONNECTION),
                database: "shop".to_owned(),
                schema: "public".to_owned(),
                name: "orders".to_owned(),
            }],
            folder.id,
        )
        .await
        .unwrap();
    let favourites = library.history.favourites();
    favourites
        .add_table(&FavouriteTable {
            connection_id: Uuid::from_u128(CONNECTION),
            database: Some("shop".to_owned()),
            schema: None,
            name: "orders".to_owned(),
        })
        .await
        .unwrap();
    favourites
        .set_database(Uuid::from_u128(CONNECTION), "shop", DatabaseEnvironment::Production)
        .await
        .unwrap();
    (group.id, folder.id)
}

#[tokio::test]
async fn two_devices_converge_on_every_kind_of_the_library_and_only_its_own_state_stays_apart() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    seed(&mac_library).await;

    mac.sync().await;
    mini.sync().await;
    let mini_list = mini_library.store.list_blocking().unwrap();

    // The devices agree on every record as it goes up; a hop the store names no id or sign-in for reads back with
    // the id and the agent the Mac gives it, which writes the same record.
    for (mine, theirs) in mac_library.adapters().iter().zip(mini_library.adapters()) {
        let read = |adapter: &Arc<dyn RecordAdapter>| {
            let adapter = Arc::clone(adapter);
            async move {
                let mut records = adapter.records(ScopeName::Personal).await.unwrap().records;
                records.sort_by(|left, right| left.record_id.cmp(&right.record_id));
                records
                    .into_iter()
                    .map(|record| (record.record_id, record.fields))
                    .collect::<Vec<_>>()
            }
        };
        let (held, pulled) = (read(mine).await, read(&theirs).await);
        assert!(!held.is_empty(), "{}", mine.kind().as_str());
        assert_eq!(pulled, held, "{}", mine.kind().as_str());
    }
    assert_eq!(
        mini_list.connections[0].device.origin,
        tablepro_storage::ConnectionOrigin::Known(tablepro_storage::KnownOrigin::Synced)
    );
}

#[tokio::test]
async fn an_edit_and_a_deletion_on_one_device_land_on_the_other_and_nothing_else_goes_up() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    seed(&mac_library).await;
    mac.sync().await;
    mini.sync().await;
    let settled = mini.sync().await;

    mac_library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.name = "Shop 2".to_owned())
        .unwrap();
    mac.sync().await;
    mini.sync().await;
    let renamed = mini_library.store.list_blocking().unwrap().connections[0].name.clone();
    mini_library.store.remove_blocking(Uuid::from_u128(CONNECTION)).unwrap();
    mini.sync().await;
    mac.sync().await;

    assert_eq!(settled.pushed, 0);
    assert_eq!(renamed, "Shop 2");
    assert!(mac_library.store.list_blocking().unwrap().connections.is_empty());
}

#[tokio::test]
async fn a_local_only_connection_and_its_folders_never_reach_the_server() {
    let server = FakeServer::new();
    let mac_library = Library::new().await;
    let mac = mac_library.device(&server, "dev_mac").await;
    seed(&mac_library).await;
    mac_library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.device.local_only = true)
        .unwrap();

    mac.sync().await;

    let id = uuid_id(Uuid::from_u128(CONNECTION));
    assert!(stored_personal(&server, "connection", &id).is_none());
    assert!(
        stored_personal(
            &server,
            "group",
            &uuid_id(mac_library.store.list_blocking().unwrap().groups[0].id)
        )
        .is_some()
    );
    let folders = mac_library.history.table_folders().contents().await.unwrap();
    assert!(stored_personal(&server, Kind::TableFolder.as_str(), &uuid_id(folders.folders[0].id)).is_none());
}

#[tokio::test]
async fn a_required_an_earlier_ios_build_wrote_sends_nothing_over_the_preferred_the_server_holds() {
    let server = FakeServer::new();
    let (mac_library, ios_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let ios = ios_library.device(&server, "dev_ios").await;
    let mut saved = connection(CONNECTION, "Shop");
    saved.tls.mode = tablepro_core::TlsMode::Prefer;
    mac_library.store.upsert_blocking(saved).unwrap();
    mac.sync().await;
    ios.sync().await;

    ios_library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.tls.mode = tablepro_core::TlsMode::Require;
            saved.device.tls_mode_unsettled = true;
        })
        .unwrap();
    let pushed = ios.sync().await.pushed;

    let stored: Value = stored_personal(&server, "connection", &uuid_id(Uuid::from_u128(CONNECTION)))
        .unwrap()
        .fields
        .unwrap();
    assert_eq!(pushed, 0);
    assert_eq!(stored["ssl_config"]["mode"], json!("Preferred"));
}

#[tokio::test]
async fn a_copy_kept_local_only_takes_neither_a_pulled_edit_nor_a_pulled_deletion() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    mac.sync().await;
    mini.sync().await;
    let id = Uuid::from_u128(CONNECTION);
    mini_library
        .store
        .update_blocking(id, |saved| saved.device.local_only = true)
        .unwrap();

    mac_library
        .store
        .update_blocking(id, |saved| saved.name = "Shop 2".to_owned())
        .unwrap();
    mac.sync().await;
    mini.sync().await;
    let after_edit = mini_library.store.list_blocking().unwrap().connections[0].name.clone();
    mac_library.store.remove_blocking(id).unwrap();
    mac.sync().await;
    mini.sync().await;

    assert_eq!(after_edit, "Shop");
    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 1);
}

// The connection adapter, with the person renaming the connection after the pull read the store and before it writes.
struct RenamedMidPull {
    inner: Arc<dyn RecordAdapter>,
    store: ConnectionStore,
    armed: AtomicBool,
    local_only: bool,
}

#[async_trait]
impl RecordAdapter for RenamedMidPull {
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
        self.inner.records(scope).await
    }

    fn deleted_elsewhere(&self, record_ids: &[String]) {
        self.inner.deleted_elsewhere(record_ids);
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            let local_only = self.local_only;
            self.store
                .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
                    if local_only {
                        saved.device.local_only = true;
                    } else {
                        saved.name = "Mine".to_owned();
                    }
                })
                .unwrap();
        }
        self.inner.apply(scope, changes).await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.inner.tombstones_pushed(scope, record_ids).await
    }
}

async fn racing_device(server: &Arc<FakeServer>, library: &Library, local_only: bool) -> (Device, Arc<RenamedMidPull>) {
    let racing = Arc::new(RenamedMidPull {
        inner: library.adapters().remove(0),
        store: library.store.clone(),
        armed: AtomicBool::new(false),
        local_only,
    });
    let mut adapters: Vec<Arc<dyn RecordAdapter>> = vec![Arc::clone(&racing) as Arc<dyn RecordAdapter>];
    adapters.extend(library.adapters().into_iter().skip(1));
    let device = DeviceBuilder::new(server, "dev_mini")
        .core_stores(adapters)
        .build()
        .await;
    (device, racing)
}

#[tokio::test]
async fn a_pull_never_writes_over_an_edit_made_while_it_merged() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    mac.sync().await;
    let (mini, racing) = racing_device(&server, &mini_library, false).await;
    mini.sync().await;

    mac_library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.color = Some(ConnectionColor::Red)
        })
        .unwrap();
    mac.sync().await;
    racing.armed.store(true, Ordering::SeqCst);
    let raced = mini.pass().await;
    mini.sync().await;
    mac.sync().await;

    let mine = mini_library.store.list_blocking().unwrap().connections[0].clone();
    let theirs = mac_library.store.list_blocking().unwrap().connections[0].clone();
    assert!(raced.is_err());
    assert_eq!((mine.name.as_str(), mine.color), ("Mine", Some(ConnectionColor::Red)));
    assert_eq!(
        (theirs.name.as_str(), theirs.color),
        ("Mine", Some(ConnectionColor::Red))
    );
}

#[tokio::test]
async fn a_pulled_deletion_spares_a_connection_kept_local_only_while_it_merged() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    mac.sync().await;
    let (mini, racing) = racing_device(&server, &mini_library, true).await;
    mini.sync().await;

    mac_library.store.remove_blocking(Uuid::from_u128(CONNECTION)).unwrap();
    mac.sync().await;
    racing.armed.store(true, Ordering::SeqCst);
    let raced = mini.pass().await;
    mini.sync().await;

    assert!(raced.is_err());
    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 1);
    assert!(mini_library.left_behind().is_empty());
}

#[tokio::test]
async fn a_folder_no_store_can_hold_is_held_by_id_and_never_deleted() {
    let server = FakeServer::new();
    let mac_library = Library::new().await;
    let mac = mac_library.device(&server, "dev_mac").await;
    let other = Device::new(&server, "dev_other").await;
    let folder = uuid_id(Uuid::from_u128(9));
    let item = tablepro_records::record_id::table_folder_item(Uuid::from_u128(CONNECTION), "shop", None, "orders");
    other
        .push_sealed(
            "table_folder",
            &folder,
            Some(json!({"name": "Billing", "database": "shop"})),
        )
        .await;
    other
        .push_sealed(
            "table_folder_item",
            &item,
            Some(
                json!({"connection_id": uuid_id(Uuid::from_u128(CONNECTION)), "database": "shop",
                "name": "invoices", "folder_id": folder}),
            ),
        )
        .await;

    mac.sync().await;
    mac.sync().await;

    let folders = mac_library.history.table_folders().contents().await.unwrap();
    assert!(folders.folders.is_empty() && folders.items.is_empty());
    assert!(
        stored_personal(&server, "table_folder", &folder)
            .unwrap()
            .deleted
            .is_none()
    );
    assert!(
        stored_personal(&server, "table_folder_item", &item)
            .unwrap()
            .deleted
            .is_none()
    );
}

fn other_connection(safe_mode: &str) -> Value {
    json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432, "database": "shop",
        "username": "app", "safe_mode_level": safe_mode})
}

// 0114: the person's own devices write the personal scope, so a looser level lands on pull, over one a newer build
// named too.
#[tokio::test]
async fn a_looser_level_pulled_over_one_a_newer_build_named_lands_on_pull() {
    let server = FakeServer::new();
    let mac_library = Library::new().await;
    let mac = mac_library.device(&server, "dev_mac").await;
    let newer = Device::new(&server, "dev_newer").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    newer.connections.put(&id, other_connection("approveEach"));
    newer.sync().await;
    mac.sync().await;
    let enforced = mac_library.store.list_blocking().unwrap().connections[0].safe_mode;

    newer.connections.put(&id, other_connection("silent"));
    newer.sync().await;
    mac.sync().await;

    assert_eq!(enforced, tablepro_core::SafeModeLevel::Alert);
    assert_eq!(
        mac_library.store.list_blocking().unwrap().connections[0].safe_mode,
        tablepro_core::SafeModeLevel::Silent
    );
    assert!(mac.waiting().await.is_empty());
}

fn tunnelled(name: &str, link: Option<&str>) -> Value {
    let mut fields = json!({"name": name, "type": "PostgreSQL", "host": "db.internal", "port": 5432,
        "database": "shop", "username": "app",
        "ssh_config": {"enabled": true, "host": "bastion", "port": 22, "username": "ops", "auth_method": "SSH Agent"}});
    if let Some(link) = link {
        fields["ssh_profile_id"] = json!(link);
    }
    fields
}

#[tokio::test]
async fn a_pulled_profile_link_lands_with_a_later_edit() {
    let server = FakeServer::new();
    let mac_library = Library::new().await;
    let mac = mac_library.device(&server, "dev_mac").await;
    let other = Device::new(&server, "dev_other").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    let link = uuid_id(Uuid::from_u128(7));
    other.connections.put(&id, tunnelled("Shop", None));
    other.sync().await;
    mac.sync().await;

    other.connections.put(&id, tunnelled("Shop", Some(&link)));
    other.sync().await;
    mac.sync().await;
    other.connections.put(&id, tunnelled("Shop 2", Some(&link)));
    other.sync().await;
    mac.sync().await;

    let saved = mac_library.store.list_blocking().unwrap().connections[0].clone();
    assert_eq!(saved.name, "Shop 2");
    assert_eq!(saved.details.ssh_profile_id, Some(Uuid::from_u128(7)));
    assert!(mac.waiting().await.is_empty());
}

fn project(store: &ConnectionStore, name: &str) -> Uuid {
    store
        .create_project_blocking(ConnectionProject::new(ConnectionProjectName::new(name).unwrap()))
        .unwrap()
        .id
}

fn effective(store: &ConnectionStore) -> Option<Uuid> {
    let list = store.list_blocking().unwrap();
    list.effective_project(&list.connections[0])
}

// A project and a connection's moves between projects land on the other device, out of every project too.
#[tokio::test]
async fn a_project_and_a_connection_s_moves_between_projects_land_on_the_other_device() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    let (acme, globex) = (
        project(&mac_library.store, "Acme"),
        project(&mac_library.store, "Globex"),
    );
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    let id = Uuid::from_u128(CONNECTION);
    mac_library
        .store
        .move_connections_to_project_blocking(&[id], Some(acme))
        .unwrap();

    mac.sync().await;
    mini.sync().await;
    let pulled = mini_library.store.list_blocking().unwrap();
    let in_acme = effective(&mini_library.store);
    mac_library
        .store
        .move_connections_to_project_blocking(&[id], Some(globex))
        .unwrap();
    mac.sync().await;
    mini.sync().await;
    let in_globex = effective(&mini_library.store);
    mac_library
        .store
        .move_connections_to_project_blocking(&[id], None)
        .unwrap();
    mac.sync().await;
    mini.sync().await;

    let names: Vec<&str> = pulled
        .projects_in_order()
        .into_iter()
        .map(|project| project.name.as_str())
        .collect();
    assert_eq!(names, ["Acme", "Globex"]);
    assert_eq!(in_acme, Some(acme));
    assert_eq!(in_globex, Some(globex));
    assert_eq!(effective(&mini_library.store), None);
    assert_eq!(mini.sync().await.pushed, 0);
}

// A project deleted on one device leaves its connections in no project on the other, and nothing goes back up.
#[tokio::test]
async fn a_deleted_project_leaves_its_connections_in_no_project_on_the_other_device() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    let acme = project(&mac_library.store, "Acme");
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    mac_library
        .store
        .move_connections_to_project_blocking(&[Uuid::from_u128(CONNECTION)], Some(acme))
        .unwrap();
    mac.sync().await;
    mini.sync().await;
    let before = effective(&mini_library.store);

    mac_library.store.delete_project_blocking(acme).unwrap();
    mac.sync().await;
    mini.sync().await;

    assert_eq!(before, Some(acme));
    assert!(mini_library.store.list_blocking().unwrap().projects.is_empty());
    assert_eq!(effective(&mini_library.store), None);
    assert_eq!(mini.sync().await.pushed, 0);
}

// A device that never touches the project sends only what it changed, so its edit leaves the project as it was: a
// build before projects keeps the member as one it does not read, and its push is the same patch.
#[tokio::test]
async fn an_edit_from_a_device_that_never_touches_the_project_leaves_it() {
    let server = FakeServer::new();
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(&server, "dev_mac").await;
    let mini = mini_library.device(&server, "dev_mini").await;
    let acme = project(&mac_library.store, "Acme");
    mac_library
        .store
        .upsert_blocking(connection(CONNECTION, "Shop"))
        .unwrap();
    let id = Uuid::from_u128(CONNECTION);
    mac_library
        .store
        .move_connections_to_project_blocking(&[id], Some(acme))
        .unwrap();
    mac.sync().await;
    mini.sync().await;

    mini_library
        .store
        .update_blocking(id, |saved| saved.name = "Shop 2".to_owned())
        .unwrap();
    mini.sync().await;
    mac.sync().await;

    let list = mac_library.store.list_blocking().unwrap();
    assert_eq!(list.connections[0].name, "Shop 2");
    assert_eq!(effective(&mac_library.store), Some(acme));
}

const MAC_FILE: &str = "/Users/ana/sales.duckdb";

fn mac_duckdb(database: &str) -> Value {
    json!({"name": "Sales", "type": "DuckDB", "host": "localhost", "port": 0, "database": database, "username": "",
        "additional_fields": [{"id": "duckdbFilePath", "value": MAC_FILE}]})
}

// An iPhone opens the path in `database`, so a push of the file this device opens there would move the iPhone's too.
#[tokio::test]
async fn a_duckdb_connection_a_mac_made_opens_its_file_here_and_nothing_goes_back() {
    for database in ["/var/mobile/sales.duckdb", ""] {
        let server = FakeServer::new();
        let library = Library::new().await;
        let linux = library.core_device(&server, "dev_linux").await;
        let mac = Device::new(&server, "dev_mac").await;
        let id = uuid_id(Uuid::from_u128(CONNECTION));
        mac.connections.put(&id, mac_duckdb(database));
        mac.sync().await;
        let written = stored_personal(&server, "connection", &id).unwrap().fields;

        let first = linux.sync().await.pushed;
        let again = linux.sync().await.pushed;
        // A device that moved accounts or lost its state meets the record with no base to compare it with.
        let without_base = library
            .core_device(&server, "dev_linux_again")
            .await
            .sync()
            .await
            .pushed;

        assert_eq!(library.store.list_blocking().unwrap().connections[0].database, MAC_FILE);
        assert_eq!((first, again, without_base), (0, 0, 0));
        assert_eq!(stored_personal(&server, "connection", &id).unwrap().fields, written);

        let elsewhere = FakeServer::new();
        library.core_device(&elsewhere, "dev_linux").await.sync().await;

        let uploaded = stored_personal(&elsewhere, "connection", &id).unwrap().fields.unwrap();
        assert_eq!(uploaded["database"], json!(database));
    }
}

#[tokio::test]
async fn a_duckdb_file_changed_here_moves_every_device() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    mac.connections.put(&id, mac_duckdb("/var/mobile/sales.duckdb"));
    mac.sync().await;
    linux.sync().await;

    library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.set_database_file("/srv/sales.duckdb".to_owned());
        })
        .unwrap();
    linux.sync().await;

    let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
    assert_eq!(fields["database"], json!("/srv/sales.duckdb"));
    assert_eq!(
        fields["additional_fields"],
        json!([{"id": "duckdbFilePath", "value": "/srv/sales.duckdb"}])
    );
}

fn mac_libsql(kind: &str, fields: Value) -> Value {
    json!({"name": "Shop", "type": kind, "host": "localhost", "port": 0, "database": "", "username": "",
        "ssl_config": {"mode": "Disabled", "ca_certificate_path": "", "client_certificate_path": "",
            "client_key_path": ""},
        "additional_fields": fields, "future_member": {"kept": true}})
}

fn url_field(url: &str) -> Value {
    json!([{"id": "databaseUrl", "value": url}, {"id": "libsqlMode", "value": "remote"}])
}

fn server_of(saved: &SavedConnection) -> (&str, &str, u16, TlsMode) {
    (&saved.driver_id, &saved.host, saved.port, saved.tls.mode)
}

#[tokio::test]
async fn a_libsql_connection_a_mac_made_opens_its_url_here_and_nothing_goes_back() {
    let turso = ("libsql", "shop-ada.turso.io", 443, TlsMode::VerifyFull);
    let untouched = |name| (name, "localhost", 0, TlsMode::Disable);
    for (kind, fields, opened) in [
        ("Turso", url_field("libsql://shop-ada.turso.io"), turso),
        ("libSQL", url_field("https://shop-ada.turso.io/"), turso),
        (
            "libSQL",
            url_field("http://127.0.0.1:8080"),
            ("libsql", "127.0.0.1", 8080, TlsMode::Disable),
        ),
        // The Mac dials these as TLS, or not at all, so no plain connection may stand in.
        (
            "libSQL",
            url_field("libsql://127.0.0.1:8080?tls=0"),
            untouched("libSQL"),
        ),
        ("libSQL", url_field("ws://127.0.0.1:8080"), untouched("libSQL")),
        (
            "Turso",
            url_field("libsql://shop-ada.turso.io?authToken=t"),
            untouched("Turso"),
        ),
        (
            "Turso",
            json!([{"id": "libsqlMode", "value": "remote"}]),
            untouched("Turso"),
        ),
        (
            "libSQL",
            json!([{"id": "databaseUrl", "value": "https://shop-ada.turso.io"},
                {"id": "libsqlFilePath", "value": "/Users/ana/shop.db"}, {"id": "libsqlMode", "value": "local"}]),
            untouched("libSQL"),
        ),
    ] {
        let server = FakeServer::new();
        let library = Library::new().await;
        let linux = library.core_device(&server, "dev_linux").await;
        let mac = Device::new(&server, "dev_mac").await;
        let id = uuid_id(Uuid::from_u128(CONNECTION));
        mac.connections.put(&id, mac_libsql(kind, fields.clone()));
        mac.sync().await;
        let written = stored_personal(&server, "connection", &id).unwrap().fields;

        let first = linux.sync().await.pushed;
        let again = linux.sync().await.pushed;
        let without_base = library
            .core_device(&server, "dev_linux_again")
            .await
            .sync()
            .await
            .pushed;

        assert_eq!(server_of(&held(&library)), opened, "{fields}");
        assert_eq!((first, again, without_base), (0, 0, 0), "{fields}");
        assert_eq!(stored_personal(&server, "connection", &id).unwrap().fields, written);

        library
            .store
            .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.name = "Shop 2".to_owned())
            .unwrap();
        linux.sync().await;

        let mut renamed = written.unwrap();
        renamed["name"] = json!("Shop 2");
        assert_eq!(
            stored_personal(&server, "connection", &id).unwrap().fields,
            Some(renamed),
            "{fields}"
        );
    }
}

#[tokio::test]
async fn a_libsql_server_changed_here_moves_the_mac_s_url() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    mac.connections
        .put(&id, mac_libsql("Turso", url_field("libsql://shop-ada.turso.io")));
    mac.sync().await;
    linux.sync().await;

    library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.host = "db.example.com".to_owned();
            saved.port = 8443;
        })
        .unwrap();
    linux.sync().await;

    let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
    assert_eq!(fields["additional_fields"], url_field("https://db.example.com:8443"));
    assert_eq!(fields["type"], json!("Turso"));
    assert_eq!(fields["ssl_config"]["mode"], json!("Verify Identity"));
}

#[tokio::test]
async fn a_libsql_url_changed_on_the_mac_brings_its_own_tls_here() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    for (url, opened) in [
        ("http://127.0.0.1:8080", ("libsql", "127.0.0.1", 8080, TlsMode::Disable)),
        (
            "https://shop-ada.turso.io",
            ("libsql", "shop-ada.turso.io", 443, TlsMode::VerifyFull),
        ),
    ] {
        mac.connections.put(&id, mac_libsql("libSQL", url_field(url)));
        mac.sync().await;
        linux.sync().await;

        assert_eq!(server_of(&held(&library)), opened);
        assert_eq!(linux.sync().await.pushed, 0);
    }
}

#[tokio::test]
async fn a_libsql_connection_made_here_gets_a_url_the_mac_opens() {
    let tunnel = |enabled| SavedSshConfig {
        enabled,
        ..connection(CONNECTION, "Shop").ssh.unwrap()
    };
    for (tls, ssh, url) in [
        (TlsMode::VerifyFull, None, json!("https://db.example.com:8080")),
        (TlsMode::Disable, None, json!("http://db.example.com:8080")),
        (
            TlsMode::VerifyFull,
            Some(tunnel(true)),
            json!("https://db.example.com:8080"),
        ),
        // The Mac would send the token in the clear where the tunnel hides it here.
        (TlsMode::Disable, Some(tunnel(true)), Value::Null),
    ] {
        let server = FakeServer::new();
        let (library, other) = (Library::new().await, Library::new().await);
        let linux = library.core_device(&server, "dev_linux").await;
        let windows = other.core_device(&server, "dev_windows").await;
        let mut saved = SavedConnection {
            driver_id: "libsql".to_owned(),
            host: "db.example.com".to_owned(),
            port: 8080,
            ssh,
            ..connection(CONNECTION, "Shop")
        };
        saved.tls.mode = tls;
        library.store.upsert_blocking(saved).unwrap();
        linux.sync().await;
        windows.sync().await;

        let id = uuid_id(Uuid::from_u128(CONNECTION));
        let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
        assert_eq!(fields["type"], json!("libSQL"));
        assert_eq!(fields["additional_fields"][0]["value"], url);
        for library in [&library, &other] {
            assert_eq!(server_of(&held(library)), ("libsql", "db.example.com", 8080, tls));
        }
        assert_eq!((linux.sync().await.pushed, windows.sync().await.pushed), (0, 0));
    }
}

#[tokio::test]
async fn a_tunnel_turned_on_here_takes_a_plain_url_from_the_mac_and_turned_off_gives_it_back() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    let plain = url_field("http://db.example.com:8080");
    mac.connections.put(&id, mac_libsql("libSQL", plain.clone()));
    mac.sync().await;
    linux.sync().await;
    for turn_on in [
        (|saved| saved.ssh = connection(CONNECTION, "Shop").ssh) as fn(&mut SavedConnection),
        |saved| saved.device.socks_proxy = Some(local_proxy()),
    ] {
        let edit = |change: fn(&mut SavedConnection)| {
            library
                .store
                .update_blocking(Uuid::from_u128(CONNECTION), change)
                .unwrap()
        };
        edit(turn_on);
        linux.sync().await;
        let on = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
        edit(|saved| {
            saved.ssh = None;
            saved.device.socks_proxy = None;
        });
        linux.sync().await;
        let off = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();

        assert_eq!(
            on["additional_fields"],
            json!([{"id": "libsqlMode", "value": "remote"}])
        );
        assert_eq!(off["additional_fields"], plain);
    }
}

// This device's proxy joins a pulled record late, and must not read as an edit of it.
#[tokio::test]
async fn a_pull_onto_a_device_with_its_own_proxy_sends_nothing_back() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    mac.connections
        .put(&id, mac_libsql("libSQL", url_field("https://db.example.com:8080")));
    mac.sync().await;
    linux.sync().await;
    library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.device.socks_proxy = Some(local_proxy())
        })
        .unwrap();
    let mut without_url = mac_libsql("libSQL", json!([{"id": "libsqlMode", "value": "remote"}]));
    without_url["host"] = json!("db.example.com");
    without_url["port"] = json!(8080);

    for record in [
        mac_libsql("libSQL", url_field("http://db.example.com:8080")),
        without_url,
    ] {
        mac.connections.put(&id, record.clone());
        mac.sync().await;
        let written = stored_personal(&server, "connection", &id).unwrap().fields;

        let pushed = (linux.sync().await.pushed, linux.sync().await.pushed);

        assert_eq!(pushed, (0, 0), "{record}");
        assert_eq!(
            server_of(&held(&library)),
            ("libsql", "db.example.com", 8080, TlsMode::Disable),
            "{record}"
        );
        assert_eq!(
            stored_personal(&server, "connection", &id).unwrap().fields,
            written,
            "{record}"
        );
    }
}

#[tokio::test]
async fn a_weaker_check_picked_here_stays_with_its_server_when_the_mac_moves_the_url() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    mac.connections
        .put(&id, mac_libsql("libSQL", url_field("https://db.example.com")));
    mac.sync().await;
    linux.sync().await;
    library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.tls.mode = TlsMode::Require)
        .unwrap();
    linux.sync().await;
    mac.sync().await;
    let kept = held(&library).tls.mode;

    let mut moved = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
    moved["additional_fields"] = url_field("https://shop-ada.turso.io");
    mac.connections.put(&id, moved);
    mac.sync().await;
    linux.sync().await;

    assert_eq!(kept, TlsMode::Require);
    assert_eq!(
        server_of(&held(&library)),
        ("libsql", "shop-ada.turso.io", 443, TlsMode::VerifyFull)
    );
}

fn local_proxy() -> SocksProxy {
    SocksProxy {
        host: "127.0.0.1".to_owned(),
        port: 1080,
        username: String::new(),
    }
}

fn mac_server(kind: &str, port: u16) -> Value {
    json!({"name": "Shop", "type": kind, "host": "db.internal", "port": port, "database": "shop", "username": "app"})
}

#[tokio::test]
async fn an_engine_that_runs_on_another_s_driver_opens_here_and_keeps_its_type() {
    for (kind, driver, port) in [("MariaDB", "mysql", 3306), ("ScyllaDB", "cassandra", 9042)] {
        let server = FakeServer::new();
        let library = Library::new().await;
        let linux = library.core_device(&server, "dev_linux").await;
        let mac = Device::new(&server, "dev_mac").await;
        let id = uuid_id(Uuid::from_u128(CONNECTION));
        mac.connections.put(&id, mac_server(kind, port));
        mac.sync().await;

        let pushed = (linux.sync().await.pushed, linux.sync().await.pushed);
        let opened = held(&library).driver_id;
        library
            .store
            .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
                saved.host = "db2.internal".to_owned()
            })
            .unwrap();
        linux.sync().await;
        let moved = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
        library
            .store
            .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
                saved.driver_id = "postgres".to_owned()
            })
            .unwrap();
        linux.sync().await;
        let changed = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();

        assert_eq!((pushed, opened.as_str()), ((0, 0), driver));
        assert_eq!((&moved["type"], &moved["host"]), (&json!(kind), &json!("db2.internal")));
        assert_eq!(changed["type"], json!("PostgreSQL"));
    }
}

// An earlier test build stored the Mac's name as the driver id, which no driver here has.
#[tokio::test]
async fn a_connection_stored_under_the_mac_s_engine_name_opens_after_its_next_change() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let mac = Device::new(&server, "dev_mac").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    mac.connections.put(&id, mac_server("MariaDB", 3306));
    mac.sync().await;
    linux.sync().await;
    library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
            saved.driver_id = "MariaDB".to_owned()
        })
        .unwrap();
    linux.sync().await;

    let mut renamed = mac_server("MariaDB", 3306);
    renamed["name"] = json!("Store");
    mac.connections.put(&id, renamed);
    mac.sync().await;
    linux.sync().await;

    assert_eq!(held(&library).driver_id, "mysql");
    let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
    assert_eq!(fields["type"], json!("MariaDB"));
}

fn duckdb(file: &str) -> SavedConnection {
    SavedConnection {
        driver_id: "duckdb".to_owned(),
        host: String::new(),
        port: 0,
        database: file.to_owned(),
        username: String::new(),
        ssh: None,
        ..connection(CONNECTION, "Sales")
    }
}

fn held(library: &Library) -> SavedConnection {
    library.store.list_blocking().unwrap().connections[0].clone()
}

#[tokio::test]
async fn file_access_allowed_on_one_device_never_reaches_the_file_another_moved_to() {
    let id = Uuid::from_u128(CONNECTION);
    for allowed_first in [true, false] {
        let server = FakeServer::new();
        let (linux_library, windows_library) = (Library::new().await, Library::new().await);
        let linux = linux_library.core_device(&server, "dev_linux").await;
        let windows = windows_library.core_device(&server, "dev_windows").await;
        linux_library
            .store
            .upsert_blocking(duckdb("/srv/sales.duckdb"))
            .unwrap();
        linux.sync().await;
        windows.sync().await;

        linux_library
            .store
            .allow_file_access_blocking(id, "/srv/sales.duckdb")
            .unwrap()
            .unwrap();
        windows_library
            .store
            .update_blocking(id, |saved| saved.set_database_file("/srv/other.duckdb".to_owned()))
            .unwrap();
        let (first, then) = if allowed_first {
            (&linux, &windows)
        } else {
            (&windows, &linux)
        };
        for device in [first, then, first] {
            device.sync().await;
        }

        for library in [&linux_library, &windows_library] {
            let saved = held(library);
            assert_eq!(saved.database, "/srv/other.duckdb", "allowed first: {allowed_first}");
            assert!(!saved.allows_file_access(), "allowed first: {allowed_first}");
        }
    }
}

// A Mac-made connection names its file in `duckdbFilePath`, which a move changes and access given elsewhere leaves.
#[tokio::test]
async fn a_mac_made_connection_moved_on_one_device_and_allowed_on_another_keeps_the_move() {
    let raw = Uuid::from_u128(CONNECTION);
    let id = uuid_id(raw);
    for allowed_first in [true, false] {
        let server = FakeServer::new();
        let mac = Device::new(&server, "dev_mac").await;
        let (linux_library, windows_library) = (Library::new().await, Library::new().await);
        let linux = linux_library.core_device(&server, "dev_linux").await;
        let windows = windows_library.core_device(&server, "dev_windows").await;
        mac.connections.put(&id, mac_duckdb("/var/mobile/sales.duckdb"));
        mac.sync().await;
        linux.sync().await;
        windows.sync().await;

        linux_library
            .store
            .allow_file_access_blocking(raw, MAC_FILE)
            .unwrap()
            .unwrap();
        windows_library
            .store
            .update_blocking(raw, |saved| saved.set_database_file("/srv/moved.duckdb".to_owned()))
            .unwrap();
        let (first, then) = if allowed_first {
            (&linux, &windows)
        } else {
            (&windows, &linux)
        };
        for device in [first, then, first] {
            device.sync().await;
        }

        for library in [&linux_library, &windows_library] {
            let saved = held(library);
            assert_eq!(saved.database, "/srv/moved.duckdb", "allowed first: {allowed_first}");
            assert!(!saved.allows_file_access(), "allowed first: {allowed_first}");
        }
        let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
        let entry = |key: &str| {
            fields["additional_fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == key)
                .map(|entry| entry["value"].clone())
        };
        assert_eq!(entry("duckdbFilePath"), Some(json!("/srv/moved.duckdb")));
        assert_eq!(
            (entry("duckdbAllowFileAccess"), entry("duckdbFileAccessPath")),
            (Some(json!("true")), Some(json!(MAC_FILE))),
            "the access stays with the file it was given for"
        );
    }
}

// A released build writes `database` alone and keeps the fields it does not know.
#[tokio::test]
async fn file_access_is_shared_for_its_file_and_ends_when_a_released_build_moves_the_connection() {
    let server = FakeServer::new();
    let library = Library::new().await;
    let linux = library.core_device(&server, "dev_linux").await;
    let released = Device::new(&server, "dev_released").await;
    let id = uuid_id(Uuid::from_u128(CONNECTION));
    let mut record = mac_duckdb("/srv/sales.duckdb");
    record["additional_fields"] = json!([
        {"id": "duckdbAllowFileAccess", "value": "true"},
        {"id": "duckdbFileAccessPath", "value": "/srv/sales.duckdb"},
    ]);
    released.connections.put(&id, record.clone());
    released.sync().await;
    linux.sync().await;
    assert!(held(&library).allows_file_access(), "for the same file");

    record["database"] = json!("/srv/other.duckdb");
    released.connections.put(&id, record);
    released.sync().await;
    linux.sync().await;

    assert_eq!(held(&library).database, "/srv/other.duckdb");
    assert!(!held(&library).allows_file_access());
}

fn mac_record(kind: &str, port: u16, fields: Value) -> Value {
    json!({"name": "Shop", "type": kind, "host": "db.internal", "port": port, "database": "", "username": "app",
        "ssl_config": {"mode": "Disabled", "ca_certificate_path": "", "client_certificate_path": "",
            "client_key_path": ""},
        "additional_fields": fields, "future_member": {"kept": true}})
}

#[tokio::test]
async fn a_connection_a_mac_made_opens_here_with_the_tls_its_own_fields_ask_for_and_nothing_goes_back() {
    let field = |id: &str, value: &str| json!([{"id": id, "value": value}]);
    for (kind, port, fields, opened) in [
        (
            "MongoDB",
            27017,
            field("mongoUseSrv", "true"),
            ("mongodb", TlsMode::Require, "app"),
        ),
        (
            "Kafka",
            9092,
            field("kafkaSecurityProtocol", "SASL_SSL"),
            ("kafka", TlsMode::VerifyFull, "app"),
        ),
        (
            "etcd",
            2379,
            field("etcdTlsMode", "Required"),
            ("etcd", TlsMode::Require, "app"),
        ),
        (
            "Elasticsearch",
            443,
            field("esHosts", "https://db.internal"),
            ("elasticsearch", TlsMode::VerifyFull, "app"),
        ),
        (
            "MariaDB",
            3306,
            field("awsAuth", "profile"),
            ("mysql", TlsMode::Require, "app"),
        ),
    ] {
        let server = FakeServer::new();
        let library = Library::new().await;
        let windows = library.core_device(&server, "dev_windows").await;
        let mac = Device::new(&server, "dev_mac").await;
        let id = uuid_id(Uuid::from_u128(CONNECTION));
        mac.connections.put(&id, mac_record(kind, port, fields));
        mac.sync().await;
        let written = stored_personal(&server, "connection", &id).unwrap().fields;

        let first = windows.sync().await.pushed;
        let without_base = library
            .core_device(&server, "dev_windows_again")
            .await
            .sync()
            .await
            .pushed;
        let saved = held(&library);
        library
            .store
            .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.name = "Shop 2".to_owned())
            .unwrap();
        windows.sync().await;

        assert_eq!(
            (saved.driver_id.as_str(), saved.tls.mode, saved.username.as_str()),
            opened,
            "{kind}"
        );
        assert_eq!((first, without_base), (0, 0), "{kind}");
        let mut renamed = written.unwrap();
        renamed["name"] = json!("Shop 2");
        assert_eq!(
            stored_personal(&server, "connection", &id).unwrap().fields,
            Some(renamed),
            "{kind}"
        );
    }
}

#[tokio::test]
async fn tls_chosen_here_reaches_the_field_the_mac_reads() {
    for (kind, port, was, now) in [
        ("etcd", 2379, ("etcdTlsMode", "Disabled"), "VerifyIdentity"),
        ("Kafka", 9092, ("kafkaSecurityProtocol", "SASL_PLAINTEXT"), "SASL_SSL"),
    ] {
        let server = FakeServer::new();
        let library = Library::new().await;
        let windows = library.core_device(&server, "dev_windows").await;
        let mac = Device::new(&server, "dev_mac").await;
        let id = uuid_id(Uuid::from_u128(CONNECTION));
        mac.connections
            .put(&id, mac_record(kind, port, json!([{"id": was.0, "value": was.1}])));
        mac.sync().await;
        windows.sync().await;

        library
            .store
            .update_blocking(Uuid::from_u128(CONNECTION), |saved| {
                saved.tls.mode = TlsMode::VerifyFull
            })
            .unwrap();
        windows.sync().await;

        let fields = stored_personal(&server, "connection", &id).unwrap().fields.unwrap();
        assert_eq!(
            fields["additional_fields"],
            json!([{"id": was.0, "value": now}]),
            "{kind}"
        );
        assert_eq!(fields["type"], json!(kind));
    }
}

// Two devices that hold the same two connections.
async fn two_devices(server: &Arc<FakeServer>) -> (Library, Device, Library, Device) {
    let (mac_library, mini_library) = (Library::new().await, Library::new().await);
    let mac = mac_library.device(server, "dev_mac").await;
    let mini = mini_library.device(server, "dev_mini").await;
    for (id, name) in [(CONNECTION, "Shop"), (2, "Kept")] {
        mac_library.store.upsert_blocking(connection(id, name)).unwrap();
    }
    mac.sync().await;
    mini.sync().await;
    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 2);
    (mac_library, mac, mini_library, mini)
}

#[tokio::test]
async fn a_connection_deleted_on_another_device_leaves_nothing_on_this_one() {
    let server = FakeServer::new();
    let (mac_library, mac, mini_library, mini) = two_devices(&server).await;
    let deleted = Uuid::from_u128(CONNECTION);

    mac_library.store.remove_blocking(deleted).unwrap();
    mac.sync().await;
    mini.sync().await;
    let waiting = mini_library.left_behind();
    mini_library
        .store
        .forget_deleted_elsewhere_blocking(&waiting, None, |_| true)
        .unwrap();

    assert_eq!(waiting, [deleted]);
    assert!(mini_library.left_behind().is_empty());
    assert!(
        mac_library
            .store
            .read_library_blocking()
            .unwrap()
            .deleted_elsewhere
            .is_empty(),
        "the device that deleted it cleans up itself"
    );
}

// The records leave this device with the last account, which still has them.
#[tokio::test]
async fn start_empty_on_another_account_is_no_deletion() {
    let server = FakeServer::new();
    let library = Library::new().await;
    library.store.upsert_blocking(connection(CONNECTION, "Shop")).unwrap();
    let mini = DeviceBuilder::new(&server, "dev_mini")
        .core_stores(library.adapters())
        .follows(1)
        .build()
        .await;
    mini.sync().await;

    let plan = mini.sync.plan_new_identity().await.unwrap();
    mini.sync
        .choose_for_new_identity(NewIdentityChoice::StartEmpty, plan.account)
        .await
        .unwrap();
    mini.sync().await;

    assert!(library.store.list_blocking().unwrap().connections.is_empty());
    assert!(library.left_behind().is_empty());
}

#[tokio::test]
async fn a_server_that_lost_the_personal_data_deletes_no_connection_here() {
    let server = FakeServer::new();
    let (_mac_library, _mac, mini_library, mini) = two_devices(&server).await;

    server.purge_personal(account());
    server.expire_cursors();
    mini.sync().await;

    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 2);
    assert!(mini_library.left_behind().is_empty());
}

#[tokio::test]
async fn a_deletion_reaches_no_device_that_syncs_no_connections() {
    let server = FakeServer::new();
    let (mac_library, mac, mini_library, mini) = two_devices(&server).await;
    mini.sync
        .set_categories(SyncCategories {
            off: vec![KindName::of(Kind::Connection)],
            passwords: true,
        })
        .await
        .unwrap();

    mac_library.store.remove_blocking(Uuid::from_u128(CONNECTION)).unwrap();
    mac.sync().await;
    mini.sync().await;

    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 2);
    assert!(mini_library.left_behind().is_empty());
}

// The other device stops syncing it, which sends nothing, so this one keeps its copy and all that is with it.
#[tokio::test]
async fn a_connection_made_local_only_on_another_device_stays_here() {
    let server = FakeServer::new();
    let (mac_library, mac, mini_library, mini) = two_devices(&server).await;

    mac_library
        .store
        .update_blocking(Uuid::from_u128(CONNECTION), |saved| saved.device.local_only = true)
        .unwrap();
    mac.sync().await;
    mini.sync().await;

    assert_eq!(mini_library.store.list_blocking().unwrap().connections.len(), 2);
    assert!(mini_library.left_behind().is_empty());
}

// The next page never arrives, so nothing the pass read of it reaches the store.
#[tokio::test]
async fn a_pull_cut_short_deletes_nothing_until_it_lands() {
    let server = FakeServer::new();
    let (mac_library, mac, mini_library, mini) = two_devices(&server).await;
    let deleted = Uuid::from_u128(CONNECTION);
    mac_library.store.remove_blocking(deleted).unwrap();
    mac.sync().await;

    mini.wire.cut_next_pull(ScopeName::Personal);
    let _ = mini.pass().await;
    let after_the_cut = (
        mini_library.store.list_blocking().unwrap().connections.len(),
        mini_library.left_behind(),
    );
    mini.sync().await;

    assert_eq!(after_the_cut, (2, Vec::new()));
    assert_eq!(mini_library.left_behind(), [deleted]);
}
