// A Mac with Team Library attached: its engine, its Team Library store on disk and the sign-in it was opened with.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_storage::{SavedQueryDatabase, StoragePaths, TeamLibraryOwner, TeamLibraryStore};
use tablepro_sync::adapters::saved_queries::SavedQueryAdapter;
use tablepro_sync::adapters::settings::ConnectionStanding;
use tablepro_sync::adapters::team_library::TeamLibraryAdapter;
use tablepro_sync::api::adapter::{LocalChange, LocalRecords, RecordAdapter, StoreStamp};
use tablepro_sync::api::cloudkit::CloudKitTransport;
use tablepro_sync::api::control::{ConflictChoice, PassReason, SyncControl};
use tablepro_sync::api::error::{AdapterError, SyncError};
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{Standing, StateFiles, StateStore};
use tablepro_sync::api::team_library::{SignInGuard, TeamFolder, TeamItemRef, TeamLibraryPolicy, TeamQuery};
use tablepro_sync::cloudkit::fetch::Categories;
use tablepro_sync::cloudkit::modify::{CloudKitParts, CloudKitSync};
use tablepro_sync::engine::{Clock, Journal, QueryCarrier, StopSignal, SystemClock, Wake};
use tablepro_sync_testing::service::ScopeOwner;
use tablepro_sync_testing::{FakeCloudKit, FakeServer, MemoryStateFiles};
use uuid::Uuid;

use crate::harness::{ACCOUNT, Crashing, Device, DeviceBuilder, account};

pub fn team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00AA))
}

pub fn scope() -> ScopeName {
    ScopeName::Team(team())
}

pub fn owner() -> ScopeOwner {
    ScopeOwner::Team(team())
}

pub fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

pub fn lower(n: u128) -> String {
    uuid(n).hyphenated().to_string()
}

pub struct Toggle(AtomicBool);

impl SignInGuard for Toggle {
    fn holds(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

// Whether each connection of the device syncs; one it does not list is one it does not have.
#[derive(Default)]
pub struct Standings(Mutex<HashMap<Uuid, Standing>>);

impl Standings {
    pub fn set(&self, connection: Uuid, standing: Standing) {
        self.0.lock().unwrap().insert(connection, standing);
    }
}

impl ConnectionStanding for Standings {
    fn standing(&self, connection: Uuid) -> Standing {
        self.0
            .lock()
            .unwrap()
            .get(&connection)
            .copied()
            .unwrap_or(Standing::Unknown)
    }

    fn gone(&self, connection: Uuid) -> bool {
        !self.0.lock().unwrap().contains_key(&connection)
    }
}

// Runs once, as a pull is about to take something out of My Queries. The write fails when it answers false.
pub type OnRemoval = Arc<Mutex<Option<Box<dyn FnOnce() -> bool + Send>>>>;

// My Queries whose file refuses a kind's writes while told to, as a full disk does.
struct Refusing {
    inner: Arc<dyn RecordAdapter>,
    refused: Arc<Mutex<Option<Kind>>>,
    on_removal: OnRemoval,
}

#[async_trait]
impl RecordAdapter for Refusing {
    fn kind(&self) -> Kind {
        self.inner.kind()
    }

    fn store(&self) -> &str {
        self.inner.store()
    }

    fn connection_gone(&self, connection: Uuid) -> bool {
        self.inner.connection_gone(connection)
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        self.inner.identity().await
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        self.inner.records(scope).await
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        let writes = changes.iter().any(|change| matches!(change, LocalChange::Put { .. }));
        let removes = changes
            .iter()
            .any(|change| matches!(change, LocalChange::Delete { .. }));
        let on_removal = self.on_removal.lock().unwrap().take_if(|_| removes);
        let fails = on_removal.is_some_and(|run| !run());
        // What it spawned runs up to its first wait.
        tokio::task::yield_now().await;
        if fails || (writes && *self.refused.lock().unwrap() == Some(self.inner.kind())) {
            return Err(AdapterError::Store {
                store: "saved_queries.db".to_owned(),
                detail: "disk full".to_owned(),
            });
        }
        self.inner.apply(scope, changes).await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.inner.tombstones_pushed(scope, record_ids).await
    }
}

pub struct Icloud {
    sync: CloudKitSync,
    cloud: Arc<FakeCloudKit>,
    files: Arc<MemoryStateFiles>,
}

pub struct Mac {
    pub device: Device,
    pub store: TeamLibraryStore,
    // My Queries.
    pub saved: SavedQueryDatabase,
    pub standings: Arc<Standings>,
    // The kind of My Queries whose writes fail.
    pub refuse_personal: Arc<Mutex<Option<Kind>>>,
    pub on_removal: OnRemoval,
    pub sign_in: Arc<Toggle>,
    // What the managed policy says of this sign-in's server.
    pub policy_allows: Arc<AtomicBool>,
    pub paths: StoragePaths,
    pub icloud: Option<Icloud>,
    // What asks for its next pass, which the tests run themselves.
    pub icloud_journal: Journal,
    pub icloud_asked: Wake,
}

pub fn team_server(role: Role) -> Arc<FakeServer> {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), role)]);
    server
}

fn store_at(paths: &StoragePaths) -> TeamLibraryStore {
    TeamLibraryStore::new(
        paths,
        TeamLibraryOwner {
            origin: "https://sync.example.com/v2".to_owned(),
            account_id: ACCOUNT.to_owned(),
        },
    )
}

impl Mac {
    pub async fn new(server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> Self {
        Self::open(server, row, dir, None, None).await
    }

    // A Mac with personal sync off: the service carries its teams only.
    pub async fn sync_off(server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> Self {
        Self::open(server, row, dir, None, Some(QueryCarrier::this_computer(false))).await
    }

    // Another person's Mac, whose My Queries stay on it.
    pub async fn teammate(server: &Arc<FakeServer>, who: AccountId, row: &str, dir: &std::path::Path) -> Self {
        let carrier = Some(QueryCarrier::this_computer(false));
        Self::open_as(who, server, row, dir, None, carrier).await
    }

    // A Mac whose personal provider is iCloud, whose own engine syncs My Queries.
    pub async fn on_icloud(
        server: &Arc<FakeServer>,
        cloud: &Arc<FakeCloudKit>,
        row: &str,
        dir: &std::path::Path,
    ) -> Self {
        let files = Arc::new(MemoryStateFiles::new());
        Self::over_icloud(server, (Arc::clone(cloud), files), row, dir, None).await
    }

    async fn over_icloud(
        server: &Arc<FakeServer>,
        (cloud, files): (Arc<FakeCloudKit>, Arc<MemoryStateFiles>),
        row: &str,
        dir: &std::path::Path,
        state: Option<Arc<dyn StateStore>>,
    ) -> Self {
        let carrier = QueryCarrier::icloud();
        let mut mac = Self::open(server, row, dir, state, Some(carrier.clone())).await;
        let connections = Arc::clone(&mac.standings) as Arc<dyn ConnectionStanding>;
        let sync = CloudKitSync::new(CloudKitParts {
            transport: Arc::clone(&cloud) as Arc<dyn CloudKitTransport>,
            files: Arc::clone(&files) as Arc<dyn StateFiles>,
            adapters: SavedQueryAdapter::all(&mac.saved, Some(connections)),
            categories: Categories::new([Kind::SavedQuery, Kind::SavedQueryFolder]),
            clock: Arc::new(SystemClock) as Arc<dyn Clock>,
            stop: StopSignal::new(),
            journal: mac.icloud_journal.clone(),
            events: None,
            last_account: None,
            carrier,
        });
        mac.icloud = Some(Icloud { sync, cloud, files });
        mac
    }

    // The person unticks My Queries in iCloud's categories.
    pub fn untick_my_queries(&self) {
        if let Some(icloud) = &self.icloud {
            icloud.sync.set_categories(Categories::new([]));
        }
    }

    // Nothing to do on a Mac that is not on iCloud.
    pub async fn icloud_pass(&self) -> Result<(), SyncError> {
        match &self.icloud {
            Some(icloud) => icloud.sync.run_pass(PassReason::Person).await.map(|_| ()),
            None => Ok(()),
        }
    }

    // A Mac whose state file is SQLite on disk, as the apps open it.
    pub async fn on_disk(server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> (Self, std::path::PathBuf) {
        let store = Arc::new(tablepro_sync_testing::FakeDeviceStore::new());
        let files = crate::harness::files_at(&dir.join("sync"), &store);
        let path = files.path(&crate::harness::identity(row));
        let state = crate::harness::open_on_disk(&dir.join("sync"), row, &store).await;
        (Self::open(server, row, dir, Some(state), None).await, path)
    }

    // A Mac whose state file takes no question while the flag is set, as when the app dies between its two files.
    pub async fn cut_between_files(
        server: &Arc<FakeServer>,
        cloud: Option<&Arc<FakeCloudKit>>,
        row: &str,
        dir: &std::path::Path,
    ) -> (Self, Arc<AtomicBool>) {
        let state = MemoryStateFiles::new()
            .open(crate::harness::identity(row))
            .await
            .unwrap();
        let state = Crashing::new(state);
        let cut = Arc::clone(&state.asks_nothing);
        let mac = match cloud {
            Some(cloud) => {
                let icloud = (Arc::clone(cloud), Arc::new(MemoryStateFiles::new()));
                Self::over_icloud(server, icloud, row, dir, Some(state)).await
            }
            None => Self::open(server, row, dir, Some(state), None).await,
        };
        (mac, cut)
    }

    // A Mac whose state file loses its next commit while the flag is set, as when the app dies before it.
    pub async fn dying(server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> (Self, Arc<AtomicBool>) {
        let state = MemoryStateFiles::new()
            .open(crate::harness::identity(row))
            .await
            .unwrap();
        let state = Crashing::new(state);
        let dies = Arc::clone(&state.armed);
        (Self::open(server, row, dir, Some(state), None).await, dies)
    }

    pub async fn crashing(server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> (Self, Arc<Crashing>) {
        let state = MemoryStateFiles::new()
            .open(crate::harness::identity(row))
            .await
            .unwrap();
        let state = Crashing::new(state);
        let shared = Arc::clone(&state) as Arc<dyn StateStore>;
        (Self::open(server, row, dir, Some(shared), None).await, state)
    }

    // A Mac whose app dies once its state file dropped a team's rows, while the flag is set.
    pub async fn dying_before_purge(
        server: &Arc<FakeServer>,
        row: &str,
        dir: &std::path::Path,
    ) -> (Self, Arc<AtomicBool>) {
        let state = MemoryStateFiles::new()
            .open(crate::harness::identity(row))
            .await
            .unwrap();
        let state = Crashing::new(state);
        let dies = Arc::clone(&state.purges_nothing);
        (Self::open(server, row, dir, Some(state), None).await, dies)
    }

    // The same device after a quit: its state file and its store's file, a new engine over them.
    pub async fn reopen(self, server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> Self {
        let state = Arc::clone(&self.device.state);
        let icloud = (self.icloud.as_ref()).map(|held| (Arc::clone(&held.cloud), Arc::clone(&held.files)));
        drop(self);
        match icloud {
            Some(icloud) => Self::over_icloud(server, icloud, row, dir, Some(state)).await,
            None => Self::open(server, row, dir, Some(state), None).await,
        }
    }

    // The same, once the person turned personal sync off.
    pub async fn reopen_with_sync_off(self, server: &Arc<FakeServer>, row: &str, dir: &std::path::Path) -> Self {
        self.reopen_carried_by(QueryCarrier::this_computer(false), server, row, dir)
            .await
    }

    pub async fn reopen_carried_by(
        self,
        carrier: QueryCarrier,
        server: &Arc<FakeServer>,
        row: &str,
        dir: &std::path::Path,
    ) -> Self {
        let state = Arc::clone(&self.device.state);
        drop(self);
        Self::open(server, row, dir, Some(state), Some(carrier)).await
    }

    async fn open(
        server: &Arc<FakeServer>,
        row: &str,
        dir: &std::path::Path,
        state: Option<Arc<dyn StateStore>>,
        carrier: Option<QueryCarrier>,
    ) -> Self {
        Self::open_as(account(), server, row, dir, state, carrier).await
    }

    async fn open_as(
        who: AccountId,
        server: &Arc<FakeServer>,
        row: &str,
        dir: &std::path::Path,
        state: Option<Arc<dyn StateStore>>,
        carrier: Option<QueryCarrier>,
    ) -> Self {
        let paths = StoragePaths::under(&dir.join(row), "tablepro", "app.tablepro.TablePro");
        let store = store_at(&paths);
        let mut builder = DeviceBuilder::new(server, row);
        builder.signed_in_as = who;
        if let Some(carrier) = carrier {
            builder = builder.teams_only(carrier);
        }
        for adapter in TeamLibraryAdapter::all(&store) {
            builder = builder.extra_adapter(adapter);
        }
        let saved = SavedQueryDatabase::open(&paths).await.unwrap();
        let standings = Arc::<Standings>::default();
        let refuse_personal = Arc::<Mutex<Option<Kind>>>::default();
        let on_removal = OnRemoval::default();
        let connections = Arc::clone(&standings) as Arc<dyn ConnectionStanding>;
        for inner in SavedQueryAdapter::all(&saved, Some(connections)) {
            builder = builder.extra_adapter(Arc::new(Refusing {
                inner,
                refused: Arc::clone(&refuse_personal),
                on_removal: Arc::clone(&on_removal),
            }));
        }
        if let Some(state) = state {
            builder = builder.state(state);
        }
        let device = builder.build().await;
        let icloud_asked = Wake::new();
        let sign_in = Arc::new(Toggle(AtomicBool::new(true)));
        let policy_allows = Arc::new(AtomicBool::new(true));
        let allows = Arc::clone(&policy_allows);
        let policy = TeamLibraryPolicy {
            gate: Arc::default(),
            allowed: Arc::new(move || allows.load(Ordering::SeqCst)),
        };
        device
            .sync
            .attach_team_library(store.clone(), Arc::clone(&sign_in) as Arc<dyn SignInGuard>, policy)
            .await
            .unwrap();
        Self {
            device,
            store,
            saved,
            standings,
            refuse_personal,
            on_removal,
            sign_in,
            policy_allows,
            paths,
            icloud: None,
            icloud_journal: Journal::new(icloud_asked.clone()),
            icloud_asked,
        }
    }

    pub fn sign_out(&self) {
        self.sign_in.0.store(false, Ordering::SeqCst);
    }

    pub fn items(&self, kind: TeamLibraryKind) -> Vec<(String, Value)> {
        self.store
            .team_blocking(&scope().wire())
            .unwrap()
            .map(|team| {
                team.items
                    .into_iter()
                    .filter(|item| item.kind == kind)
                    .map(|item| (item.id, item.fields))
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub fn folder(n: u128, name: &str, parent: Option<u128>) -> TeamFolder {
    TeamFolder {
        id: uuid(n),
        name: name.to_owned(),
        parent: parent.map(uuid),
        sort_order: 0,
    }
}

pub fn query(n: u128, name: &str, folder: Option<u128>) -> TeamQuery {
    TeamQuery {
        id: uuid(n),
        name: name.to_owned(),
        query: "select 1".to_owned(),
        keyword: None,
        folder: folder.map(uuid),
        connection: None,
        sort_order: 0,
    }
}

pub fn query_fields(name: &str, folder: Option<String>) -> Value {
    let mut fields = json!({"name": name, "query": "select 1", "sort_order": 0});
    if let (Some(folder), Value::Object(members)) = (folder, &mut fields) {
        members.insert("folder_client_id".to_owned(), Value::from(folder));
    }
    fields
}

pub fn item(kind: TeamLibraryKind, id: String) -> TeamItemRef {
    TeamItemRef { kind, id }
}

// Keep Mine or Keep Theirs on the conflict the sheet shows for `key`.
pub async fn resolve(mac: &Mac, key: RecordKey, keep: ConflictChoice) {
    let open = mac.device.sync.conflicts().await.unwrap();
    let shown = open.iter().find(|conflict| conflict.key == key).unwrap();
    mac.device.sync.resolve_conflict(key, shown.digest, keep).await.unwrap();
}

pub fn server_fields(server: &FakeServer, kind: &str, id: &str) -> Option<Value> {
    server.stored(owner(), kind, id).and_then(|record| record.fields)
}
