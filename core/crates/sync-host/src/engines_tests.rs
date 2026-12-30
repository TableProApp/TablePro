use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tablepro_records::Kind;
use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{ChangeJournal, QueryHistory, SavedQueryDatabase, SavedQueryWrite, StoragePaths};
use tablepro_sync::adapters::library::Provider;
use tablepro_sync::adapters::settings::ConnectionStanding;
use tablepro_sync::adapters::store_journal::StoreJournal;
use tablepro_sync::api::state::Standing;
use tablepro_sync::api::{HostDeviceStore, RecordAdapter, StateFiles};
use tablepro_sync::engine::{EngineEvents, Journal, Wake};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::FakeDeviceStore;
use uuid::Uuid;

use super::{Hosts, ServiceEngine, ServiceLink, ServiceSlot};

struct Quiet;

impl EngineEvents for Quiet {
    fn status_changed(&self) {}

    fn keys_changed(&self) {}

    fn approvals_changed(&self) {}
}

struct Syncs;

impl ConnectionStanding for Syncs {
    fn standing(&self, _connection: Uuid) -> Standing {
        Standing::Syncs
    }
}

fn kinds(adapters: &[Arc<dyn RecordAdapter>]) -> Vec<Kind> {
    adapters.iter().map(|adapter| adapter.kind()).collect()
}

#[tokio::test]
async fn the_query_stores_kinds_sync_their_writes_reach_the_engine_and_history_waits_for_the_standing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let history = QueryHistory::open(&paths).await.unwrap();
    let saved = SavedQueryDatabase::open(&paths).await.unwrap();
    let store_journal = StoreJournal::new();
    history.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
    saved.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
    let device_store = Arc::new(FakeDeviceStore::new());
    let hosts = |standing: Option<Arc<dyn ConnectionStanding>>| Hosts {
        files: Arc::new(SqliteStateFiles::at(
            dir.path().join("sync"),
            Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        )) as Arc<dyn StateFiles>,
        device_store: Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        settings: None,
        events: Arc::new(Quiet),
        library: None,
        names: tablepro_sync::adapters::library::DriverNames::Mac,
        publisher: None,
        history: Some(history.clone()),
        saved_queries: Some(saved.clone()),
        standing,
        store_journal: Arc::clone(&store_journal),
        team_library: None,
        secrets: None,
        carrier: tablepro_sync::engine::QueryCarrier::icloud(),
    };
    let journal = Journal::new(Wake::new());
    let id = Uuid::new_v4();

    let unknown = kinds(&hosts(None).adapters(Provider::TableproSync, None));
    let known = kinds(&hosts(Some(Arc::new(Syncs))).adapters(Provider::TableproSync, None));
    let _listening = hosts(None).listen(Arc::new(journal.clone()));
    saved
        .saved_queries()
        .write(&SavedQueryWrite {
            queries: vec![SavedQuery {
                id,
                name: "Daily".to_owned(),
                query: "SELECT 1".to_owned(),
                connection_id: None,
                connection_name: String::new(),
                keyword: None,
                folder_id: None,
                order: 0,
                created_at: SystemTime::UNIX_EPOCH + Duration::from_secs(1),
                updated_at: SystemTime::UNIX_EPOCH + Duration::from_secs(1),
            }],
            ..SavedQueryWrite::default()
        })
        .await
        .unwrap();

    assert_eq!(unknown, [Kind::SavedQuery, Kind::SavedQueryFolder]);
    assert_eq!(known, [Kind::SavedQuery, Kind::SavedQueryFolder, Kind::HistoryEntry]);
    let named = journal.take();
    assert!(named[&Kind::SavedQuery].contains(&id.hyphenated().to_string().to_uppercase()));
}

#[tokio::test]
async fn the_library_s_kinds_sync_with_its_standing_and_its_writes_reach_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let history = QueryHistory::open(&paths).await.unwrap();
    let saved = SavedQueryDatabase::open(&paths).await.unwrap();
    let store = tablepro_storage::ConnectionStore::new(&paths);
    let store_journal = StoreJournal::new();
    store.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
    let device_store = Arc::new(FakeDeviceStore::new());
    let hosts = Hosts {
        files: Arc::new(SqliteStateFiles::at(
            dir.path().join("sync"),
            Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        )) as Arc<dyn StateFiles>,
        device_store: Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        settings: None,
        events: Arc::new(Quiet),
        library: Some(store.clone()),
        names: tablepro_sync::adapters::library::DriverNames::Core,
        publisher: None,
        history: Some(history),
        saved_queries: Some(saved),
        standing: Some(Arc::new(tablepro_sync::adapters::library::StoreStanding(store.clone()))),
        store_journal,
        team_library: None,
        secrets: None,
        carrier: tablepro_sync::engine::QueryCarrier::icloud(),
    };
    let journal = Journal::new(Wake::new());

    let found = kinds(&hosts.adapters(Provider::ICloud, None));
    let _listening = hosts.listen(Arc::new(journal.clone()));
    let tag = store
        .create_tag_blocking(
            tablepro_storage::ConnectionTagName::new("prod").unwrap(),
            tablepro_storage::ConnectionColor::Red,
        )
        .unwrap();

    for kind in [
        Kind::Connection,
        Kind::Group,
        Kind::Tag,
        Kind::ConnectionProject,
        Kind::SshProfile,
        Kind::CredentialProfile,
        Kind::TableFolder,
        Kind::TableFolderItem,
        Kind::FavouriteTable,
        Kind::FavouriteDatabase,
        Kind::SavedQuery,
        Kind::HistoryEntry,
    ] {
        assert!(found.contains(&kind), "{kind:?} in {found:?}");
    }
    let named = journal.take();
    assert!(named[&Kind::Tag].contains(&tag.id.hyphenated().to_string().to_uppercase()));
}

// On iOS the history's file stays locked until the person unlocks the device, and saved queries still sync meanwhile.
#[tokio::test]
async fn saved_queries_sync_without_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let saved = SavedQueryDatabase::open(&paths).await.unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let hosts = Hosts {
        files: Arc::new(SqliteStateFiles::at(
            dir.path().join("sync"),
            Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        )) as Arc<dyn StateFiles>,
        device_store: Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        settings: None,
        events: Arc::new(Quiet),
        library: None,
        names: tablepro_sync::adapters::library::DriverNames::Mac,
        publisher: None,
        history: None,
        saved_queries: Some(saved),
        standing: Some(Arc::new(Syncs)),
        store_journal: StoreJournal::new(),
        team_library: None,
        secrets: None,
        carrier: tablepro_sync::engine::QueryCarrier::icloud(),
    };

    let found = kinds(&hosts.adapters(Provider::ICloud, None));

    assert_eq!(found, [Kind::SavedQuery, Kind::SavedQueryFolder]);
    assert!(
        !paths.history_database().exists(),
        "the saved queries opened the history"
    );
}

// Each engine's journal hears the stores once and leaves with its engine, so an engine started again, or a provider
// switched, never leaves the old one listening.
#[tokio::test]
async fn an_engine_s_journal_hears_the_stores_once_and_leaves_with_its_engine() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let history = QueryHistory::open(&paths).await.unwrap();
    let store_journal = StoreJournal::new();
    history.set_journal(Some(Arc::clone(&store_journal) as Arc<dyn ChangeJournal>));
    let device_store = Arc::new(FakeDeviceStore::new());
    let hosts = Hosts {
        files: Arc::new(SqliteStateFiles::at(
            dir.path().join("sync"),
            Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        )) as Arc<dyn StateFiles>,
        device_store: Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        settings: None,
        events: Arc::new(Quiet),
        library: None,
        names: tablepro_sync::adapters::library::DriverNames::Mac,
        publisher: None,
        history: Some(history),
        saved_queries: None,
        standing: Some(Arc::new(Syncs)),
        store_journal: Arc::clone(&store_journal),
        team_library: None,
        secrets: None,
        carrier: tablepro_sync::engine::QueryCarrier::icloud(),
    };
    let transport: Arc<dyn tablepro_sync::api::CloudKitTransport> =
        Arc::new(tablepro_sync_testing::FakeCloudKit::signed_in("_a"));
    let categories = tablepro_sync::api::control::SyncCategories::default();

    let first = super::IcloudEngine::start(&hosts, transport.clone(), &categories, None, None);
    let second = super::IcloudEngine::start(&hosts, transport, &categories, None, None);
    let both = store_journal.listeners();
    drop(first);
    let left = store_journal.listeners();
    drop(second);

    assert_eq!(both, 2);
    assert_eq!(left, 1);
    assert_eq!(store_journal.listeners(), 0);
}

#[tokio::test]
async fn a_start_that_failed_for_a_reason_that_stays_is_not_tried_again() {
    let slot = ServiceSlot::new(
        Err(tablepro_sync::api::TransportError::SignedOut.into()),
        None,
        None,
        tablepro_sync::api::control::SyncCategories::default(),
    );

    let first = slot.engine().await.err().map(|error| error.code());
    let again = slot.engine().await.err().map(|error| error.code());

    assert_eq!(first, Some("sync.signed_out"));
    assert_eq!(again, Some("sync.signed_out"));
    assert!(
        !slot.waits_for_a_call(),
        "a wake starts nothing for a failure that stays"
    );
}

// The event stream follows the app in and out of the front, and goes with the service (core ADR 0159).
#[tokio::test(flavor = "multi_thread")]
async fn a_service_holds_its_stream_only_in_front_and_none_once_closed() {
    let dir = tempfile::tempdir().unwrap();
    let server = tablepro_sync_testing::FakeServer::new();
    server.set_streams(tablepro_sync_testing::service::Streams::On);
    let account = tablepro_keys::encoding::AccountId::from_wire("019A6B2E-8F3C-7D41-B2A5-6C0E9F14D7B8").unwrap();
    let row = tablepro_sync::api::ids::DeviceRowId("dev_phone".to_owned());
    let categories = tablepro_sync::api::control::SyncCategories::default();
    let device_store = Arc::new(FakeDeviceStore::new()) as Arc<dyn HostDeviceStore>;
    let hosts = Hosts {
        files: Arc::new(SqliteStateFiles::at(dir.path().join("sync"), Arc::clone(&device_store))),
        device_store,
        settings: None,
        events: Arc::new(Quiet),
        library: None,
        names: tablepro_sync::adapters::library::DriverNames::Mac,
        publisher: None,
        history: None,
        saved_queries: None,
        standing: Some(Arc::new(Syncs)),
        store_journal: StoreJournal::new(),
        team_library: None,
        secrets: None,
        carrier: tablepro_sync::engine::QueryCarrier::icloud(),
    };
    let link = ServiceLink {
        origin: tablepro_keys::encoding::Origin::parse("https://sync.example.com").unwrap(),
        sign_in: "sign-in".to_owned(),
        account,
        device_row: row.clone(),
        transport: Arc::new(server.client(account, row)),
        binding: None,
    };
    let engine = ServiceEngine::start(
        &hosts,
        link,
        categories.clone(),
        tablepro_sync::service::ServiceMode::Personal,
        None,
    )
    .await;
    let slot = ServiceSlot::new(engine, None, None, categories);
    let becomes = async |streams: usize| {
        for _ in 0..500 {
            if server.open_streams() == streams {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    };

    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = server.streams_asked_at().len();
    slot.set_in_front(true);
    let in_front = becomes(1).await;
    slot.set_in_front(false);
    let behind = becomes(0).await;
    slot.set_in_front(true);
    let again = becomes(1).await;
    slot.close().await;

    assert_eq!(before, 0);
    assert!(in_front && behind && again);
    assert_eq!(server.open_streams(), 0);
}
