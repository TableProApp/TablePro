// A move between a team and My Queries through the host the apps open: who carries My Queries is the provider's to say,
// and the engines run their own passes (0157).

#![expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing here"
)]

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::json;
use tablepro_account::{
    Account, AccountHosts, AccountSettings, AccountStatus, AppClient, BrowserLauncher, CallbackPage, DeviceDescription,
    Endpoints, FixedServer, InstallId, MachineId, RefreshTokenVault, ServerSettings, SignedIn, SingleVault,
    SyncProvider, Url,
};
use tablepro_core::credentials::SecretError;
use tablepro_keys::encoding::{AccountId, Origin, TeamId};
use tablepro_records::Kind;
use tablepro_session::runtime::Tasks;
use tablepro_storage::{
    SavedQueryDatabase, StoragePaths, TeamLibraryDeparted, TeamLibraryKind, TeamLibraryOwner, TeamLibraryStore,
};
use tablepro_sync::api::control::{PassReason, SyncCategories, SyncPhase};
use tablepro_sync::api::ids::{ScopeName, typeid};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{BaseRow, Row, RowKey, RowRange, ScopeRow, StateIdentity, StateStore, Table};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveState, QueryMoveStatus, TeamItemRef, TeamLibraryControl,
};
use tablepro_sync::api::transport::DeletedReason;
use tablepro_sync::api::{DeviceRowId, HostDeviceStore, StateFiles, SyncError, TransportError};
use tablepro_sync::engine::EngineEvents;
use tablepro_sync::http::{HttpTransport, SignIn, SignedInAs};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::service::ScopeOwner;
use tablepro_sync_testing::{FakeCloudKit, FakeDeviceStore, FakeServer};
use uuid::Uuid;

use super::{HostAccount, HostConfig, OpenParts, Platform};
use crate::engines::ServiceLink;
use crate::service::SyncHost;
use crate::team_library::TeamLibraryHost;

#[path = "live_tests.rs"]
mod live_tests;

const API: &str = "https://sync.example.com/v2";
const ORIGIN: &str = "https://sync.example.com";
const ICLOUD: &str = "_user";

struct Nothing;

#[async_trait]
impl RefreshTokenVault for Nothing {
    async fn load_refresh_token(&self) -> Result<Option<SecretString>, SecretError> {
        Ok(None)
    }

    async fn store_refresh_token(&self, _: &SecretString) -> Result<(), SecretError> {
        Ok(())
    }

    async fn delete_refresh_token(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

#[async_trait]
impl BrowserLauncher for Nothing {
    async fn open(&self, _: &Url) -> Result<(), String> {
        Ok(())
    }
}

impl EngineEvents for Nothing {
    fn status_changed(&self) {}

    fn keys_changed(&self) {}

    fn approvals_changed(&self) {}
}

fn who() -> AccountId {
    AccountId(Uuid::from_u128(7))
}

fn row() -> DeviceRowId {
    DeviceRowId(typeid("dev_", Uuid::from_u128(8)))
}

struct Bound;

#[async_trait]
impl SignIn for Bound {
    async fn signed_in_as(&self) -> Result<SignedInAs, TransportError> {
        Ok(SignedInAs {
            api: API.to_owned(),
            origin: ORIGIN.to_owned(),
            sign_in: "sign-in".to_owned(),
            account_id: Some(typeid("acct_", who().0)),
            device_id: Some(row().0),
            session_id: Some("session".to_owned()),
        })
    }

    async fn signed_in(&self) -> Result<tablepro_sync::http::SignedIn, TransportError> {
        Err(TransportError::SignedOut)
    }

    async fn rejected(&self, _: &SecretString) {}

    async fn device_removed(&self, _: &SecretString) {}
}

fn account(dir: &std::path::Path) -> Account {
    let machine_id = MachineId::derive("0123456789abcdef0123456789abcdef").unwrap();
    let settings = AccountSettings {
        client: AppClient::MACOS,
        server: ServerSettings::Fixed(FixedServer {
            endpoints: Endpoints::new("http://127.0.0.1:1", "http://127.0.0.1:1/v2").unwrap(),
            keys: tablepro_account::fakes::keys().unwrap(),
            issuer: tablepro_account::fakes::ISSUER.to_owned(),
        }),
        device: DeviceDescription {
            name: "Lab".to_owned(),
            app_version: "1.0.0".to_owned(),
            os_version: "macOS".to_owned(),
        },
        install_id: InstallId::derive(&machine_id, b"501", None),
        machine_id,
        account_file: dir.join("account.json"),
        callback_page: CallbackPage {
            finished: String::new(),
            unknown: String::new(),
        },
        legacy_entitlement_file: None,
    };
    let hosts = AccountHosts {
        vaults: Arc::new(SingleVault(Arc::new(Nothing))),
        browser: Arc::new(Nothing),
        web_authenticator: None,
    };
    let signed_in = AccountStatus::SignedIn(Box::new(SignedIn {
        entitlement: None,
        problem: None,
        remembered: true,
        session_id: Some("session".to_owned()),
        method: None,
    }));
    Account::open(settings, hosts, tokio::sync::watch::Sender::new(signed_in)).unwrap()
}

fn team() -> TeamId {
    TeamId(Uuid::from_u128(0xAA))
}

fn query() -> TeamItemRef {
    TeamItemRef {
        kind: TeamLibraryKind::Query,
        id: Uuid::from_u128(3).to_string(),
    }
}

// One Mac's files, a team server and iCloud, which outlive each open of sync.
struct Rig {
    dir: tempfile::TempDir,
    paths: StoragePaths,
    files: Arc<SqliteStateFiles>,
    device_store: Arc<FakeDeviceStore>,
    saved: SavedQueryDatabase,
    server: Arc<FakeServer>,
    cloud: Arc<FakeCloudKit>,
}

impl Rig {
    // The team has one query.
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        let device_store = Arc::new(FakeDeviceStore::new());
        let server = FakeServer::new();
        server.add_team(team(), &[(who(), Role::Editor)]);
        let fields = json!({"name": "Revenue", "query": "select 1", "sort_order": 0});
        server.plant(ScopeOwner::Team(team()), Kind::LibraryQuery, &query().id, fields);
        Self {
            files: Arc::new(SqliteStateFiles::at(
                dir.path().join("sync"),
                Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
            )),
            saved: SavedQueryDatabase::open(&paths).await.unwrap(),
            cloud: Arc::new(FakeCloudKit::signed_in(ICLOUD)),
            paths,
            device_store,
            server,
            dir,
        }
    }

    async fn open(&self, provider: SyncProvider, icloud_account: Option<&str>) -> Arc<SyncHost> {
        self.open_with(provider, icloud_account, true).await
    }

    // `service`: TablePro Sync starts too.
    async fn open_with(&self, provider: SyncProvider, icloud_account: Option<&str>, service: bool) -> Arc<SyncHost> {
        let account = account(self.dir.path());
        let http = HttpTransport::open(Arc::new(Bound), account.http_client())
            .await
            .unwrap();
        let row = row();
        let held = HostAccount { account, handle: None };
        let parts = OpenParts {
            config: HostConfig {
                platform: Platform::Macos,
                provider,
                icloud_account: icloud_account.map(str::to_owned),
                service_account: None,
                route_publisher: None,
            },
            categories: Ok(SyncCategories {
                off: Vec::new(),
                passwords: true,
            }),
            account: Some(held.clone()),
            files: Some(Arc::clone(&self.files) as Arc<dyn StateFiles>),
            connections: None,
            cloudkit: Some(Arc::clone(&self.cloud) as _),
            settings: None,
            device_store: Some(Arc::clone(&self.device_store) as Arc<dyn HostDeviceStore>),
            legacy_mirror: None,
            library: None,
            history: None,
            saved_queries: Some(self.saved.clone()),
            link: if service {
                Ok(ServiceLink {
                    origin: Origin::parse(ORIGIN).unwrap(),
                    sign_in: "sign-in".to_owned(),
                    account: who(),
                    device_row: row.clone(),
                    transport: Arc::new(self.server.client(who(), row)),
                    binding: Some(http.binding().clone()),
                })
            } else {
                Err(SyncError::NotAllowed { what: "sync offline" })
            },
            session: Some("session".to_owned()),
            events: Arc::new(Nothing),
            team_library: Some(TeamLibraryHost {
                paths: self.paths.clone(),
                account: held,
            }),
            secrets: None,
            kept: None,
        };
        SyncHost::open(Tasks::new(tokio::runtime::Handle::current()), parts).await
    }

    async fn close(&self, host: Arc<SyncHost>) {
        host.close().await.unwrap();
        drop(host);
    }

    fn store(&self) -> TeamLibraryStore {
        let owner = TeamLibraryOwner {
            origin: ORIGIN.to_owned(),
            account_id: who().to_wire(),
        };
        TeamLibraryStore::new(&self.paths, owner)
    }

    async fn icloud_file(&self) -> Arc<dyn StateStore> {
        let identity = StateIdentity::ICloud {
            user_record_name: ICLOUD.to_owned(),
        };
        self.files.open(identity).await.unwrap()
    }

    async fn icloud_bases(&self) -> Vec<BaseRow> {
        let mut txn = self.icloud_file().await.begin().await.unwrap();
        let rows = txn.scan(&RowRange::Scope(Table::Bases, ScopeName::Personal)).await;
        rows.unwrap()
            .into_iter()
            .filter_map(|row| match row {
                Row::Base(base) => Some(base),
                _ => None,
            })
            .collect()
    }

    // As when the app dies after the pass took the queries of `bases` from their store, and before the commit that
    // follows.
    async fn cut_the_pass_short(&self, bases: Vec<BaseRow>) {
        let state = self.icloud_file().await;
        let mut txn = state.begin().await.unwrap();
        for base in bases {
            let removal = BaseRow {
                deleted: Some(DeletedReason::User),
                fields: None,
                ..base.clone()
            };
            txn.delete(&RowKey::ZoneDeletion(base.key.clone())).await.unwrap();
            txn.put(Row::PendingBase(removal)).await.unwrap();
            txn.put(Row::Base(base)).await.unwrap();
        }
        txn.commit().await.unwrap();
    }

    // As a file restored from a backup does.
    async fn owe_a_refill(&self) {
        let state = self.icloud_file().await;
        let mut txn = state.begin().await.unwrap();
        for row in txn
            .scan(&RowRange::Scope(Table::Scopes, ScopeName::Personal))
            .await
            .unwrap()
        {
            if let Row::Scope(scope) = row {
                txn.put(Row::Scope(ScopeRow { refill: true, ..scope })).await.unwrap();
            }
        }
        txn.commit().await.unwrap();
    }

    fn in_team(&self) -> bool {
        self.server
            .stored(ScopeOwner::Team(team()), "library_query", &query().id)
            .is_some_and(|record| record.deleted.is_none())
    }

    async fn mine(&self) -> usize {
        self.saved.saved_queries().contents().await.unwrap().queries.len()
    }

    fn watched(&self) -> usize {
        self.store().departed_blocking().unwrap().len()
    }
}

async fn until<F: Future<Output = bool>>(what: &str, mut holds: impl FnMut() -> F) {
    for _ in 0..200 {
        if holds().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

// As soon as the first pull of the team ended.
async fn move_to_mine(host: &SyncHost) -> u32 {
    let sync = Arc::clone(&host.engine().await.unwrap().sync);
    until("the team was pulled", async || {
        sync.team_library_item(team(), query())
            .await
            .is_ok_and(|item| item.is_some())
    })
    .await;
    let request = QueryMove {
        from: LibraryPlace::Team(team()),
        to: LibraryPlace::Personal,
        folder: None,
        items: vec![query()],
    };
    sync.move_queries(request).await.unwrap().moved
}

async fn moves(host: &SyncHost) -> Vec<QueryMoveStatus> {
    host.engine().await.unwrap().sync.query_moves().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn with_sync_off_a_query_leaves_the_team_at_once() {
    let rig = Rig::new().await;
    let host = rig.open(SyncProvider::Off, None).await;

    let moved = move_to_mine(&host).await;
    until("the team's copy went", async || !rig.in_team()).await;
    until("nothing is watched", async || rig.watched() == 0).await;

    assert_eq!((moved, rig.mine().await), (1, 1));
    assert!(moves(&host).await.is_empty());
    assert!(rig.cloud.record_names(ICLOUD).is_empty());
    rig.close(host).await;
}

// The iCloud engine starts its own passes, and the move ends on what one of them says.
#[tokio::test(flavor = "multi_thread")]
async fn on_icloud_a_query_leaves_the_team_once_a_pass_took_it_there() {
    let rig = Rig::new().await;
    let host = rig.open(SyncProvider::ICloud, None).await;

    move_to_mine(&host).await;
    until("the team's copy went", async || !rig.in_team()).await;
    let in_icloud = rig.cloud.record_names(ICLOUD).len();
    until("nothing is watched", async || rig.watched() == 0).await;

    assert_eq!((in_icloud, rig.mine().await), (1, 1));
    assert!(moves(&host).await.is_empty());
    rig.close(host).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_icloud_never_took_ends_once_sync_is_off() {
    let rig = Rig::new().await;
    rig.cloud.switch_account(None);
    let host = rig.open(SyncProvider::ICloud, None).await;
    let moved = move_to_mine(&host).await;
    let waits = (moves(&host).await.remove(0).state, rig.in_team());
    rig.close(host).await;

    let host = rig.open(SyncProvider::Off, None).await;
    until("the team's copy went", async || !rig.in_team()).await;
    until("nothing is watched", async || rig.watched() == 0).await;

    let code = "sync.team_library.not_in_icloud".to_owned();
    assert_eq!((moved, waits), (0, (QueryMoveState::Blocked { code }, true)));
    assert_eq!(rig.mine().await, 1);
    rig.close(host).await;
}

// Off, this computer still has what iCloud agreed on, and the next iCloud pass takes off what was deleted there.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_stays_watched_while_sync_is_off_and_comes_back_when_icloud_lost_the_query() {
    let rig = Rig::new().await;
    let host = rig.open(SyncProvider::ICloud, None).await;
    move_to_mine(&host).await;
    until("the team's copy went", async || !rig.in_team()).await;
    until("nothing is watched", async || rig.watched() == 0).await;
    let fields = json!({"name": "Revenue", "query": "select 1", "sort_order": 0});
    let owner = ScopeOwner::Team(team());
    rig.server.plant(owner, Kind::LibraryQuery, &query().id, fields);
    rig.close(host).await;

    let host = rig.open(SyncProvider::Off, Some(ICLOUD)).await;
    move_to_mine(&host).await;
    until("the team's copy went", async || !rig.in_team()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let watched = rig.watched();
    rig.close(host).await;
    let name = rig.cloud.record_names(ICLOUD).remove(0);
    rig.cloud.delete_elsewhere(ICLOUD, &name);

    let host = rig.open(SyncProvider::ICloud, Some(ICLOUD)).await;
    until("the team has it again", async || rig.in_team()).await;
    until("nothing is watched", async || rig.watched() == 0).await;

    assert_eq!(watched, 1);
    assert_eq!(rig.mine().await, 0);
    let shown = moves(&host).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].state, QueryMoveState::CameBack);
    rig.close(host).await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IcloudFile {
    Whole,
    OwesARefill,
    CutShort,
}

// The team took the deletion. Then an iCloud pass takes the query off this computer, and the person turns iCloud off
// before the service runs again. A file that owes a refill, or that the pass left halfway, says nothing until iCloud is
// on again.
#[tokio::test(flavor = "multi_thread")]
async fn a_query_icloud_removed_before_it_was_turned_off_comes_back() {
    for left in [IcloudFile::Whole, IcloudFile::OwesARefill, IcloudFile::CutShort] {
        let rig = Rig::new().await;
        let host = rig.open(SyncProvider::ICloud, None).await;
        move_to_mine(&host).await;
        until("the team's copy went", async || !rig.in_team()).await;
        until("nothing is watched", async || rig.watched() == 0).await;
        rig.close(host).await;
        // As when the service went offline right after the team took it.
        let gone = TeamLibraryDeparted {
            kind: TeamLibraryKind::Query,
            id: query().id,
            from: Some(ScopeName::Team(team()).wire()),
            relies_on: None,
            fields: json!({"name": "Revenue", "query": "select 1", "sort_order": 0}),
        };
        rig.store()
            .update_ledger_blocking(|ledger| ledger.departed.push(gone))
            .unwrap();
        let bases = rig.icloud_bases().await;
        assert_eq!(bases.len(), 1);
        let name = rig.cloud.record_names(ICLOUD).remove(0);
        rig.cloud.delete_elsewhere(ICLOUD, &name);
        let host = rig.open_with(SyncProvider::ICloud, Some(ICLOUD), false).await;
        host.wake(PassReason::Person);
        // To the end of the pass, which commits after the store's write.
        until("iCloud removed it", async || {
            rig.mine().await == 0 && host.status().phase != SyncPhase::Syncing
        })
        .await;
        rig.close(host).await;
        match left {
            IcloudFile::Whole => {}
            IcloudFile::OwesARefill => rig.owe_a_refill().await,
            IcloudFile::CutShort => rig.cut_the_pass_short(bases).await,
        }

        let host = rig.open(SyncProvider::Off, Some(ICLOUD)).await;
        if left != IcloudFile::Whole {
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!((rig.watched(), rig.in_team()), (1, false), "{left:?}");
            rig.close(host).await;
            let host = rig.open(SyncProvider::ICloud, Some(ICLOUD)).await;
            until("the team has it again", async || rig.in_team()).await;
            rig.close(host).await;
        } else {
            until("the team has it again", async || rig.in_team()).await;
            rig.close(host).await;
        }

        assert_eq!((rig.watched(), rig.mine().await), (0, 0), "{left:?}");
    }
}
