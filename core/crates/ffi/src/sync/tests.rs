use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use secrecy::{ExposeSecret as _, SecretString};
use tablepro_account::TeamMember;
use tablepro_keys::encoding::{AccountId, Origin, TeamId, Version};
use tablepro_session::runtime::Tasks;
use tablepro_sync::SyncError;
use tablepro_sync::api::ids::typeid;
use tablepro_sync::api::key_flows::{
    MemberKeyStatus, MemberKeys, NextVersionWait, ReviewedMember, ShownAs, TeamKeys, VaultKey, VaultKeyEnd,
    VaultKeyWait,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::KeyVersionState;
use tablepro_sync::api::transport::{ClearedKeyDevice, RowKeyDevice};
use tablepro_sync::api::{
    DeviceRowId, DpopKey, Proof, PullRequest, PulledPage, PushAnswer, PushBatch, ScopeName, ScopesAnswer,
    ServiceTransport, StateFiles, Transport, TransportError,
};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_host::engines::ServiceLink;
use tablepro_sync_host::names::{Names, Person};
use tablepro_sync_testing::{FakeCloudKit, FakeDeviceStore, FakeServer};
use uuid::Uuid;

use super::keys::{
    GenesisOutcomeTag, KeyNoticeInfo, KeyNoticeKindTag, KeyStateInfo, ShownAsInfo, TeamRoleTag, VaultKeyEndInfo,
    VaultKeyInfo, VaultKeyWaitInfo, reviewed_member_info, team_keys_info, vault_key_info,
};
use super::open::OpenParts;
use super::service::{
    PassReasonTag, SyncCategoriesArg, SyncConfig, SyncListener, SyncPhaseTag, SyncPlatformTag, SyncService,
};
use super::vaults::team_people;
use crate::account::SyncProviderTag;
use crate::error::CoreError;
use crate::runtime;

// Counts the signals, and can hold the thread of its first call until the test lets go, saying when it is held.
#[derive(Default)]
struct Listener {
    status: AtomicUsize,
    keys: AtomicUsize,
    approvals: AtomicUsize,
    returned: AtomicUsize,
    held: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

impl SyncListener for Listener {
    fn status_changed(&self) {
        self.status.fetch_add(1, Ordering::SeqCst);
        let held = self.held.lock().unwrap().take();
        if let Some((entered, release)) = held {
            let _ = entered.send(());
            let _ = release.recv();
        }
        self.returned.fetch_add(1, Ordering::SeqCst);
    }

    fn keys_changed(&self) {
        self.keys.fetch_add(1, Ordering::SeqCst);
    }

    fn approvals_changed(&self) {
        self.approvals.fetch_add(1, Ordering::SeqCst);
    }
}

fn config(provider: SyncProviderTag) -> SyncConfig {
    SyncConfig {
        platform: SyncPlatformTag::Macos,
        provider,
        categories: SyncCategoriesArg::default(),
        icloud_account: None,
        service_account: None,
        route_publisher: None,
    }
}

struct Opened {
    service: Arc<SyncService>,
    _dir: tempfile::TempDir,
}

async fn open(tasks: &Tasks, parts: impl FnOnce(OpenParts) -> OpenParts) -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let parts = parts(OpenParts {
        config: config(SyncProviderTag::Off),
        account: None,
        files: Some(files as Arc<dyn StateFiles>),
        connections: None,
        cloudkit: None,
        settings: None,
        device_store: Some(device_store as Arc<dyn tablepro_sync::api::HostDeviceStore>),
        legacy_mirror: None,
        library: None,
        history: None,
        saved_queries: None,
        link: Err(tablepro_sync::api::TransportError::SignedOut.into()),
        session: None,
        listener: Arc::new(Listener::default()),
        team_library: None,
        secrets: None,
        handover: None,
        deleted_secrets: None,
    });
    let opener = tasks.clone();
    let service = tasks
        .spawn_task(async move { SyncService::open(opener, parts).await })
        .await
        .unwrap();
    Opened { service, _dir: dir }
}

fn link(server: &Arc<FakeServer>, account: AccountId) -> ServiceLink {
    let device_row = DeviceRowId("dev_01k8d6wpggfd68tbhz818p4ww4".to_owned());
    ServiceLink {
        origin: Origin::parse("https://sync.example.com").unwrap(),
        sign_in: "sync.example.com".to_owned(),
        account,
        device_row: device_row.clone(),
        transport: Arc::new(server.client(account, device_row)),
        binding: None,
    }
}

fn code(error: &CoreError) -> &str {
    error.code()
}

// A sync step-up carries its challenge where an account step-up does, so a host reads it from one place; the sync
// field keeps it too (#4616).
#[test]
fn a_sync_step_up_carries_its_challenge_where_an_account_step_up_does() {
    use tablepro_sync::api::transport::{StepUpChallenge, TransportError};

    let error = CoreError::from(SyncError::Transport(TransportError::StepUpRequired(StepUpChallenge {
        acr_values: vec!["urn:tablepro:acr:passkey".to_owned()],
        max_age_secs: 300,
    })));
    let other = CoreError::from(SyncError::Transport(TransportError::SignedOut));

    let CoreError::Failed { info } = error else {
        panic!("a step-up is a failure");
    };
    let CoreError::Failed { info: other } = other else {
        panic!("a sign-out is a failure");
    };
    assert_eq!(info.code, "sync.step_up_required");
    let carried = info.step_up.expect("the challenge");
    assert_eq!(carried.acr_values, ["urn:tablepro:acr:passkey"]);
    assert_eq!(carried.max_age_secs, Some(300));
    assert!(matches!(
        info.sync,
        Some(super::service::SyncFailureInfo::StepUp { .. })
    ));
    assert_eq!(other.step_up, None);
}

#[tokio::test]
async fn without_an_account_tablepro_sync_reports_unavailable_and_its_calls_say_signed_out() {
    let tasks = runtime::tasks().unwrap();
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        ..parts
    })
    .await;

    let status = opened.service.status();
    let keys = opened.service.key_state().await.unwrap_err();
    let pass = opened.service.sync_now(PassReasonTag::Person).await.unwrap_err();

    assert_eq!(status.phase, SyncPhaseTag::Unavailable);
    assert_eq!(status.provider, Some(SyncProviderTag::TableproSync));
    assert_eq!(status.problem.as_deref(), Some("sync.signed_out"));
    assert_eq!(code(&keys), "sync.signed_out");
    assert_eq!(code(&pass), "sync.signed_out");
}

#[tokio::test]
async fn with_sync_off_and_no_sign_in_the_status_is_off_and_nothing_runs() {
    let tasks = runtime::tasks().unwrap();
    let opened = open(&tasks, |parts| parts).await;

    let status = opened.service.status();
    let pass = opened.service.sync_now(PassReasonTag::Person).await;
    let approvals = opened.service.approvals().await.unwrap();
    let conflicts = opened.service.conflicts().await.unwrap();

    assert_eq!(status.phase, SyncPhaseTag::Off);
    assert_eq!(status.provider, Some(SyncProviderTag::Off));
    assert!(pass.is_ok(), "{pass:?}");
    assert!(approvals.is_empty());
    assert!(conflicts.is_empty());
    assert!(opened.service.scope_statuses().is_empty());
}

// Team scopes and the key objects use TablePro Sync whatever the personal provider is (core ADR 0054, Providers).
#[tokio::test]
async fn with_sync_off_a_sign_in_still_syncs_teams_and_its_keys() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account, Role::Owner)]);
    let opened = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, account)),
        ..parts
    })
    .await;

    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let keys = opened.service.key_state().await.unwrap();
    let scopes = opened.service.scope_statuses();
    let team_keys = opened.service.team_keys(ScopeName::Team(team).wire()).await.unwrap();
    let conflicts = opened.service.conflicts().await.unwrap();
    let personal_approval = opened
        .service
        .decide_approval(
            super::service::SyncRecordRef {
                scope: "personal".to_owned(),
                kind: "connection".to_owned(),
                record_id: "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44".to_owned(),
            },
            "host".to_owned(),
            "00".repeat(32),
            true,
        )
        .await
        .unwrap_err();

    assert_eq!(opened.service.status().phase, SyncPhaseTag::Off);
    assert_eq!(keys, KeyStateInfo::NoKeys);
    assert!(
        scopes.iter().any(|scope| scope.scope == ScopeName::Team(team).wire()),
        "{scopes:?}"
    );
    assert_eq!(team_keys.members.len(), 1, "{team_keys:?}");
    assert!(conflicts.is_empty());
    assert_eq!(
        code(&personal_approval),
        "sync.not_allowed",
        "personal data has no engine while sync is off"
    );
}

// Core ADR 0044, Freshness is polling: the pass a wake brings finds the new team long before the 60 s poll.
#[tokio::test]
async fn a_wake_runs_tablepro_sync_s_next_pass_before_the_poll() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let opened = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, account)),
        ..parts
    })
    .await;
    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account, Role::Owner)]);
    let wire = ScopeName::Team(team).wire();
    let listed = |service: &SyncService| service.scope_statuses().iter().any(|scope| scope.scope == wire);
    let before = listed(&opened.service);

    opened.service.wake(PassReasonTag::Foreground);
    let mut after = false;
    for _ in 0..100 {
        after = listed(&opened.service);
        if after {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert!(!before);
    assert!(after, "the wake ran no pass within 5 s");
}

// A key screen's pass runs the engine that holds the keys whatever the personal provider is, and reads the server.
#[tokio::test]
async fn a_key_screen_s_pass_reads_the_server_with_sync_off() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account, Role::Owner)]);
    let opened = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, account)),
        ..parts
    })
    .await;

    opened.service.sync_keys_now().await.unwrap();
    let scopes = opened.service.scope_statuses();
    for _ in 0..20 {
        server.fail_next(tablepro_sync::api::TransportError::Network {
            detail: "connection timed out".to_owned(),
        });
    }
    let offline = opened.service.sync_keys_now().await.unwrap_err();

    assert!(
        scopes.iter().any(|scope| scope.scope == ScopeName::Team(team).wire()),
        "{scopes:?}"
    );
    assert_eq!(code(&offline), "sync.network");
}

// A team with no key yet never holds back the personal pass or the service, and lists its member (core ADR 0056).
#[tokio::test]
async fn an_owner_whose_team_has_no_key_yet_still_syncs_personal_data() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account, Role::Owner)]);
    let opened = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, account)),
        ..parts
    })
    .await;

    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let draft = opened.service.begin_genesis().await.unwrap();
    let words = typed(&draft);
    opened.service.finish_genesis(draft.draft, words).await.unwrap();
    let moved = opened.service.choose_provider(SyncProviderTag::TableproSync).await;
    let passed = opened.service.sync_now(PassReasonTag::Person).await;
    let conflicts = opened.service.conflicts().await;
    let team_keys = opened.service.team_keys(ScopeName::Team(team).wire()).await;
    let status = opened.service.status();

    assert!(moved.is_ok(), "{:?}", moved.map_err(|error| code(&error).to_owned()));
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
    assert!(
        conflicts.is_ok(),
        "{:?}",
        conflicts.map_err(|error| code(&error).to_owned())
    );
    assert_ne!(status.phase, SyncPhaseTag::Unavailable, "{status:?}");
    assert_eq!(status.problem, None, "{status:?}");
    let team_keys = team_keys.map_err(|error| code(&error).to_owned()).unwrap();
    assert_eq!(team_keys.members.len(), 1, "{team_keys:?}");
}

// A service over one Mac's state files, as the app opens each in turn.
fn on_one_mac(
    files: &Arc<dyn StateFiles>,
    device_store: &Arc<FakeDeviceStore>,
    link: ServiceLink,
    provider: SyncProviderTag,
) -> impl FnOnce(OpenParts) -> OpenParts {
    let (files, device_store) = (Arc::clone(files), Arc::clone(device_store));
    move |parts| OpenParts {
        config: config(provider),
        files: Some(files),
        device_store: Some(device_store as Arc<dyn tablepro_sync::api::HostDeviceStore>),
        link: Ok(link),
        ..parts
    }
}

// The first upload, as the Mac makes it on the service it opened Off: keys, then personal data onto TablePro Sync.
async fn first_upload(service: &SyncService) {
    service.sync_now(PassReasonTag::Launch).await.unwrap();
    let draft = service.begin_genesis().await.unwrap();
    let words = typed(&draft);
    service.finish_genesis(draft.draft, words).await.unwrap();
    service.choose_provider(SyncProviderTag::TableproSync).await.unwrap();
}

// E2E F7: the app opens TablePro Sync's service on the state file before it lets the Off one go. The new one waits
// for the file instead of reporting the service unavailable, and starts by itself once the Off one closes.
#[tokio::test]
async fn the_service_opened_after_a_first_upload_starts_once_the_one_before_closes() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let off = open(
        &tasks,
        on_one_mac(&files, &device_store, link(&server, account), SyncProviderTag::Off),
    )
    .await;
    first_upload(&off.service).await;

    let moved = open(
        &tasks,
        on_one_mac(
            &files,
            &device_store,
            link(&server, account),
            SyncProviderTag::TableproSync,
        ),
    )
    .await;
    let waiting = moved.service.status();
    drop(off);
    let mut status = moved.service.status();
    for _ in 0..100 {
        if !matches!(status.phase, SyncPhaseTag::Waiting { .. }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        status = moved.service.status();
    }
    let passed = moved.service.sync_now(PassReasonTag::Person).await;
    let conflicts = moved.service.conflicts().await;

    assert!(matches!(waiting.phase, SyncPhaseTag::Waiting { .. }), "{waiting:?}");
    assert_eq!(waiting.problem.as_deref(), Some("sync.state.busy"));
    assert!(
        !matches!(status.phase, SyncPhaseTag::Waiting { .. } | SyncPhaseTag::Unavailable),
        "{status:?}"
    );
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
    assert!(
        conflicts.is_ok(),
        "{:?}",
        conflicts.map_err(|error| code(&error).to_owned())
    );
}

// E2E F21: relaunched while its server was out of reach, a Mac said "Sync Is Unavailable" and "Last synced: Never".
// Its engine starts and its pass fails as the network does, and it shows when it last synced.
#[tokio::test]
async fn a_relaunch_with_the_server_out_of_reach_keeps_the_last_sync() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let off = open(
        &tasks,
        on_one_mac(&files, &device_store, link(&server, account), SyncProviderTag::Off),
    )
    .await;
    first_upload(&off.service).await;
    drop(off);
    let synced = open(
        &tasks,
        on_one_mac(
            &files,
            &device_store,
            link(&server, account),
            SyncProviderTag::TableproSync,
        ),
    )
    .await;
    synced.service.sync_now(PassReasonTag::Person).await.unwrap();
    let last = synced.service.status().last_synced_ms;
    drop(synced);

    for _ in 0..20 {
        server.fail_next(tablepro_sync::api::TransportError::Network {
            detail: "connection timed out".to_owned(),
        });
    }
    let relaunched = open(
        &tasks,
        on_one_mac(
            &files,
            &device_store,
            link(&server, account),
            SyncProviderTag::TableproSync,
        ),
    )
    .await;
    let failed = relaunched.service.sync_now(PassReasonTag::Person).await.unwrap_err();
    let status = relaunched.service.status();

    assert!(last.is_some());
    assert_eq!(code(&failed), "sync.network");
    assert_eq!(status.problem.as_deref(), Some("sync.network"), "{status:?}");
    assert_ne!(status.phase, SyncPhaseTag::Unavailable, "{status:?}");
    assert_eq!(status.last_synced_ms, last);
}

// The move's first pass, asked for while the Off service is still closing, waits for it instead of failing.
#[tokio::test]
async fn a_pass_asked_for_while_the_service_before_closes_waits_for_it() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let off = open(
        &tasks,
        on_one_mac(&files, &device_store, link(&server, account), SyncProviderTag::Off),
    )
    .await;
    first_upload(&off.service).await;
    let moved = open(
        &tasks,
        on_one_mac(
            &files,
            &device_store,
            link(&server, account),
            SyncProviderTag::TableproSync,
        ),
    )
    .await;

    let closing = tasks.spawn_task(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(off);
    });
    let passed = moved.service.sync_now(PassReasonTag::Person).await;
    closing.await.unwrap();

    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// E2E F2: Off and back on the same account asked to Move My Data. The app closed the upload's service while a pass, here
// the one an edit wakes, was inside a commit, and TablePro Sync's service read the half-done commit as a restored file.
#[tokio::test]
async fn a_service_closed_during_a_commit_leaves_the_next_one_nothing_to_ask() {
    use tablepro_sync::api::device_store::DeviceItem;

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let paths = tablepro_storage::StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let saved = tablepro_storage::SavedQueryDatabase::open(&paths).await.unwrap();
    let mac = |provider| {
        let parts = on_one_mac(&files, &device_store, link(&server, account), provider);
        let saved = saved.clone();
        move |opened| OpenParts {
            saved_queries: Some(saved),
            ..parts(opened)
        }
    };
    let off = open(&tasks, mac(SyncProviderTag::Off)).await;
    first_upload(&off.service).await;
    off.service.sync_now(PassReasonTag::Person).await.unwrap();

    let held = device_store.hold_write(|item| matches!(item, DeviceItem::AnchorRoot { .. }), 1);
    saved
        .saved_queries()
        .write(&tablepro_storage::SavedQueryWrite {
            queries: vec![tablepro_storage::saved_queries::SavedQuery {
                id: Uuid::new_v4(),
                name: "Daily".to_owned(),
                query: "SELECT 1".to_owned(),
                connection_id: None,
                connection_name: String::new(),
                keyword: None,
                folder_id: None,
                order: 0,
                created_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1),
                updated_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1),
            }],
            ..tablepro_storage::SavedQueryWrite::default()
        })
        .await
        .unwrap();
    let reached = tokio::time::timeout(Duration::from_secs(30), held.landed).await;
    assert!(matches!(reached, Ok(Ok(()))), "the scheduler's pass committed nothing");
    let engine = off.service.host.slot().now().unwrap();
    let service = Arc::clone(&off.service);
    let closing = tasks.spawn_task(async move { service.close().await });
    engine.sync.stop_signal().stopped().await;
    // It takes the pass's lock, so the pass that held the write is gone.
    engine.sync.hold_for_account_choice().await.unwrap();
    let _ = held.release.send(());
    let closed = closing.await.unwrap();
    drop((engine, off));
    let moved = open(&tasks, mac(SyncProviderTag::TableproSync)).await;
    let waited = moved.service.host.slot().waits_for_file();
    let passed = moved.service.sync_now(PassReasonTag::Person).await;
    let asked = moved.service.plan_new_identity().await;
    let status = moved.service.status();

    assert!(closed.is_ok());
    assert!(!waited, "the closed service still held the file");
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
    assert_eq!(
        asked.map_err(|error| code(&error).to_owned()).err().as_deref(),
        Some("sync.not_allowed")
    );
    assert_ne!(status.phase, SyncPhaseTag::NewIdentity, "{status:?}");
}

// E2E F8: a second Mac signs in with sync off to an account whose first Mac set up keys. Its engine reads the scopes
// once it starts, with no pass asked for, and tells the app the key state moved to needing approval.
#[tokio::test]
async fn a_second_mac_signed_in_with_sync_off_learns_by_itself_that_it_needs_approval() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let first = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, account)),
        ..parts
    })
    .await;
    first_upload(&first.service).await;

    let listener = Arc::new(Listener::default());
    let second = open(&tasks, |parts| OpenParts {
        link: Ok(second_link(&server, account)),
        listener: Arc::clone(&listener) as Arc<dyn SyncListener>,
        ..parts
    })
    .await;
    let mut keys = second.service.key_state().await;
    for _ in 0..100 {
        if matches!(keys, Ok(KeyStateInfo::NeedsApproval { .. })) && listener.keys.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        keys = second.service.key_state().await;
    }

    let keys = keys.map_err(|error| code(&error).to_owned()).unwrap();
    assert!(matches!(keys, KeyStateInfo::NeedsApproval { .. }), "{keys:?}");
    assert!(listener.keys.load(Ordering::SeqCst) > 0);
}

// The same account on another device row, as a second Mac signed in to it.
fn second_link(server: &Arc<FakeServer>, account: AccountId) -> ServiceLink {
    let device_row = DeviceRowId("dev_01k8d6wpggfd68tbhz818p4ww5".to_owned());
    ServiceLink {
        origin: Origin::parse("https://sync.example.com").unwrap(),
        sign_in: "sync.example.com".to_owned(),
        account,
        device_row: device_row.clone(),
        transport: Arc::new(server.client(account, device_row)),
        binding: None,
    }
}

#[tokio::test]
async fn icloud_runs_without_an_account_and_gives_back_the_account_it_synced() {
    let tasks = runtime::tasks().unwrap();
    let cloudkit = Arc::new(FakeCloudKit::signed_in("_a"));
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::Icloud),
        cloudkit: Some(cloudkit.clone() as Arc<dyn tablepro_sync::api::CloudKitTransport>),
        ..parts
    })
    .await;

    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let status = opened.service.status();

    assert_eq!(status.provider, Some(SyncProviderTag::Icloud));
    assert_eq!(status.phase, SyncPhaseTag::Idle);
    assert_eq!(status.problem, None);
    assert!(status.last_pass_ms.is_some());
    assert_eq!(opened.service.icloud_account().as_deref(), Some("_a"));
    assert_eq!(
        code(&opened.service.key_state().await.unwrap_err()),
        "sync.signed_out",
        "with no sign-in the teams and the keys have no engine"
    );
}

#[tokio::test]
async fn icloud_without_its_transport_is_unavailable_and_keeps_the_account_the_app_gave() {
    let tasks = runtime::tasks().unwrap();
    let opened = open(&tasks, |parts| OpenParts {
        config: SyncConfig {
            icloud_account: Some("_kept".to_owned()),
            ..config(SyncProviderTag::Icloud)
        },
        ..parts
    })
    .await;

    let status = opened.service.status();

    assert_eq!(status.phase, SyncPhaseTag::Unavailable);
    assert_eq!(status.problem.as_deref(), Some("sync.not_allowed"));
    assert_eq!(opened.service.icloud_account().as_deref(), Some("_kept"));
}

// A listener that does not return holds back no pass: the engine signals into a task of the service's own.
#[tokio::test]
async fn a_pass_finishes_while_the_listener_is_still_running() {
    let tasks = runtime::tasks().unwrap();
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let listener = Arc::new(Listener {
        held: Mutex::new(Some((entered_tx, release_rx))),
        ..Listener::default()
    });
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::Icloud),
        cloudkit: Some(Arc::new(FakeCloudKit::signed_in("_a")) as Arc<dyn tablepro_sync::api::CloudKitTransport>),
        listener: listener.clone(),
        ..parts
    })
    .await;
    let service = Arc::clone(&opened.service);
    let pass = tasks.spawn_task(async move { service.sync_now(PassReasonTag::Person).await });

    let held = tasks
        .spawn_blocking_task(move || entered.recv_timeout(Duration::from_secs(30)))
        .await
        .unwrap();
    let passed = tokio::time::timeout(Duration::from_secs(30), pass).await;
    let returned_meanwhile = listener.returned.load(Ordering::SeqCst);
    release.send(()).unwrap();

    assert!(held.is_ok(), "the listener was never called");
    assert!(matches!(passed, Ok(Ok(Ok(())))), "{passed:?}");
    assert_eq!(returned_meanwhile, 0, "the pass ended only once the listener returned");
}

#[tokio::test]
async fn genesis_runs_through_the_service_over_the_engine_s_key_flows() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let listener = Arc::new(Listener::default());
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, account)),
        listener: listener.clone(),
        ..parts
    })
    .await;

    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let before = opened.service.key_state().await.unwrap();
    let draft = opened.service.begin_genesis().await.unwrap();
    let groups: Vec<String> = draft.text.expose_secret().split('-').map(str::to_lowercase).collect();
    let typed = draft
        .check
        .iter()
        .map(|index| SecretString::from(groups[usize::from(*index)].clone()))
        .collect();
    let wrong = opened
        .service
        .finish_genesis(draft.draft.clone(), vec![SecretString::from("x")])
        .await
        .unwrap_err();
    let outcome = opened.service.finish_genesis(draft.draft, typed).await.unwrap();
    let after = opened.service.key_state().await.unwrap();

    assert_eq!(before, KeyStateInfo::NoKeys);
    assert_eq!(code(&wrong), "sync.malformed");
    assert_eq!(outcome, GenesisOutcomeTag::Created);
    assert!(matches!(after, KeyStateInfo::Approved { av: 1, .. }), "{after:?}");
    assert_eq!(opened.service.status().problem, None);
}

fn typed(draft: &super::keys::RecoveryKeyDraftInfo) -> Vec<SecretString> {
    let groups: Vec<String> = draft.text.expose_secret().split('-').map(str::to_lowercase).collect();
    draft
        .check
        .iter()
        .map(|index| SecretString::from(groups[usize::from(*index)].clone()))
        .collect()
}

// A closed Replace sheet leaves no draft, so the current recovery key it held is dropped, and its zeroizing bytes
// with it; the draft cannot be finished afterwards, and discarding it again is no error.
#[tokio::test]
async fn a_discarded_replace_draft_is_gone_with_the_recovery_key_it_held() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let genesis = opened.service.begin_genesis().await.unwrap();
    opened
        .service
        .finish_genesis(genesis.draft.clone(), typed(&genesis))
        .await
        .unwrap();
    let replace = opened
        .service
        .begin_replace_recovery_key(genesis.text.clone())
        .await
        .unwrap();

    opened
        .service
        .discard_key_draft(replace.recovery.draft.clone())
        .unwrap();
    let again = opened.service.discard_key_draft(replace.recovery.draft.clone());
    let finished = opened
        .service
        .finish_replace_recovery_key(replace.recovery.draft.clone(), typed(&replace.recovery), Vec::new())
        .await
        .unwrap_err();
    let malformed = opened.service.discard_key_draft("not a draft".to_owned()).unwrap_err();
    let reset = opened.service.resume_reset("not a reset".to_owned()).await.unwrap_err();

    assert!(again.is_ok());
    assert_eq!(code(&finished), "sync.unknown");
    assert_eq!(code(&malformed), "sync.malformed");
    assert_eq!(code(&reset), "sync.malformed");
}

#[tokio::test]
async fn an_argument_the_engine_cannot_read_is_refused_before_any_call() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;

    let team = opened.service.team_keys("personal".to_owned()).await.unwrap_err();
    let account = opened
        .service
        .confirm_member(
            "team_01k8d6wk00f8xsr79e7x052rkk".to_owned(),
            "acct_01".to_owned(),
            ShownAsInfo {
                name: None,
                email: None,
            },
        )
        .await
        .unwrap_err();
    let kind = opened
        .service
        .record_host_changes("not a kind".to_owned(), Vec::new(), Vec::new())
        .await
        .unwrap_err();
    let unknown = opened
        .service
        .record_host_changes("x_future_kind".to_owned(), Vec::new(), Vec::new())
        .await
        .unwrap_err();

    let record = super::service::SyncRecordRef {
        scope: "personal".to_owned(),
        kind: "connection".to_owned(),
        record_id: "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44".to_owned(),
    };
    let short = opened
        .service
        .decide_approval(record.clone(), "host".to_owned(), "ab".to_owned(), true)
        .await
        .unwrap_err();
    let upper = opened
        .service
        .resolve_conflict(record, "AB".repeat(32), super::service::ConflictChoiceTag::KeepMine)
        .await
        .unwrap_err();

    assert_eq!(code(&short), "sync.malformed");
    assert_eq!(code(&upper), "sync.malformed");
    assert_eq!(code(&team), "sync.malformed");
    assert_eq!(code(&account), "sync.malformed");
    assert_eq!(code(&kind), "sync.malformed");
    assert_eq!(code(&unknown), "sync.unknown");
}

fn names(team: TeamId, member: AccountId) -> Names {
    let mut names = Names::default();
    names.insert_team(team, "Acme");
    names.insert_person(
        team,
        member,
        Person {
            name: Some("Ana".to_owned()),
            email: Some("ana@example.com".to_owned()),
        },
    );
    names
}

#[test]
fn a_team_s_rows_carry_the_names_the_account_could_read_and_none_for_the_rest() {
    let team = TeamId(Uuid::from_u128(7));
    let (ana, bo) = (AccountId(Uuid::from_u128(1)), AccountId(Uuid::from_u128(2)));
    let keys = TeamKeys {
        team,
        needs_update: false,
        next_waits_for: None,
        version: Some(Version::new(2).unwrap()),
        state: KeyVersionState::Ok,
        stopped_cause: None,
        rotation_due: false,
        holder: true,
        holders_known: true,
        roster_known: true,
        members: vec![
            MemberKeys {
                account: ana,
                role: Role::Owner,
                status: MemberKeyStatus::Holder,
                holder: true,
            },
            MemberKeys {
                account: bo,
                role: Role::Member,
                status: MemberKeyStatus::AwaitingConfirmation,
                holder: false,
            },
        ],
        stopped: Vec::new(),
    };

    let info = team_keys_info(keys, &names(team, ana), bo);

    assert_eq!(info.team, ScopeName::Team(team).wire());
    assert_eq!(info.team_name.as_deref(), Some("Acme"));
    assert_eq!(info.members[0].name.as_deref(), Some("Ana"));
    assert_eq!(info.members[0].email.as_deref(), Some("ana@example.com"));
    assert_eq!(
        (info.members[1].name.clone(), info.members[1].email.clone()),
        (None, None)
    );
}

// Someone who left is on no list any more. Whoever still is keeps the name the list has.
#[test]
fn a_key_that_waits_for_someone_who_left_names_them_as_they_were_compared() {
    let team = TeamId(Uuid::from_u128(7));
    let (ana, bo, cy) = [1, 2, 3].map(|n| AccountId(Uuid::from_u128(n))).into();
    let compared = |name: &str| ShownAs {
        name: Some(name.to_owned()),
        email: Some("before@example.com".to_owned()),
    };
    let mut names = names(team, ana);
    names.fall_back_to(vec![(ana, compared("Ana Before")), (bo, compared("Bo"))]);
    let waits_for = |account| {
        let keys = TeamKeys {
            team,
            version: Some(Version::new(2).unwrap()),
            state: KeyVersionState::Ok,
            stopped_cause: None,
            rotation_due: false,
            holder: true,
            holders_known: true,
            roster_known: true,
            members: Vec::new(),
            stopped: Vec::new(),
            needs_update: false,
            next_waits_for: Some(NextVersionWait {
                account,
                words_differ: false,
            }),
        };
        team_keys_info(keys, &names, cy).next_version_waits_for.unwrap().person
    };

    let (listed, left, unknown) = (waits_for(ana), waits_for(bo), waits_for(cy));
    assert_eq!(listed.name.as_deref(), Some("Ana"));
    assert_eq!((left.account, left.name.as_deref()), (bo.to_wire(), Some("Bo")));
    assert_eq!(unknown.name, None);
    let VaultKeyInfo::KeysChanged { person } = vault_key_info(VaultKey::KeysChanged { account: bo }, team, &names, cy)
    else {
        panic!("another state");
    };
    assert_eq!(person.name.as_deref(), Some("Bo"));
}

// The app offers people who share no vault with this account, and adds someone back to a first vault with their team role.
#[test]
fn a_team_s_people_come_with_their_team_role_and_seat_and_an_unread_list_is_none() {
    let team = TeamId(Uuid::from_u128(7));
    let (ana, bo) = (AccountId(Uuid::from_u128(1)), AccountId(Uuid::from_u128(2)));
    let member = |account: AccountId, name: Option<&str>, role: &str, has_seat| TeamMember {
        account_id: typeid("acct_", account.0),
        email: "someone@example.com".to_owned(),
        name: name.map(str::to_owned),
        role: role.to_owned(),
        has_seat,
    };
    let mut names = Names::default();
    let unread = team_people(team, &names, bo);
    names.list_members(
        team,
        vec![
            member(ana, Some("Ana"), "admin", true),
            member(bo, None, "billing", false),
        ],
    );

    let people = team_people(team, &names, bo).unwrap();

    assert_eq!(unread, None);
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].person.account, ana.to_wire());
    assert_eq!(people[0].person.name.as_deref(), Some("Ana"));
    assert_eq!((people[0].role, people[0].has_seat), (Some(TeamRoleTag::Admin), true));
    assert_eq!((people[1].role, people[1].has_seat), (None, false));
    assert!(people[1].person.is_self && !people[0].person.is_self);
}

#[test]
fn a_vault_s_key_names_who_moves_it_on() {
    let vault = TeamId(Uuid::from_u128(7));
    let (ana, bo) = (AccountId(Uuid::from_u128(1)), AccountId(Uuid::from_u128(2)));
    let names = names(vault, ana);
    let info = |key| vault_key_info(key, vault, &names, bo);

    let refused = info(VaultKey::Refused {
        ends: VaultKeyEnd::Opens { people: vec![ana] },
    });
    let VaultKeyInfo::Refused {
        ends: VaultKeyEndInfo::Opens { people },
    } = refused
    else {
        panic!("another state")
    };
    let by = people.into_iter().next().unwrap();
    assert_eq!(
        (by.account, by.name.as_deref(), by.is_self),
        (ana.to_wire(), Some("Ana"), false)
    );
    let alone = info(VaultKey::Unconfirmed {
        ends: VaultKeyEnd::Confirm {
            account: bo,
            by: vec![ana],
        },
    });
    let VaultKeyInfo::Unconfirmed {
        ends: VaultKeyEndInfo::Confirm { person, by },
    } = alone
    else {
        panic!("another state")
    };
    assert!(person.is_self && !by[0].is_self);
    let VaultKeyInfo::NoKey { by } = info(VaultKey::NoKey { by: bo }) else {
        panic!("another state")
    };
    assert_eq!((by.name, by.is_self), (None, true));
    let waits = info(VaultKey::Starting {
        wait: VaultKeyWait::CompareOwner { owner: ana },
    });
    assert!(
        matches!(&waits, VaultKeyInfo::Starting { wait: VaultKeyWaitInfo::CompareOwner { owner } } if !owner.is_self),
        "{waits:?}"
    );
}

#[test]
fn a_reviewed_member_names_its_team_and_reads_back_as_the_engine_s() {
    let team = TeamId(Uuid::from_u128(7));
    let ana = AccountId(Uuid::from_u128(1));
    let member = ReviewedMember {
        team,
        account: ana,
        confirmed_under_av: Version::new(3).unwrap(),
    };

    let info = reviewed_member_info(member, &names(team, ana), ana);
    let back = super::keys::reviewed_member_arg(&info).unwrap();

    assert_eq!(info.team_name.as_deref(), Some("Acme"));
    assert_eq!(info.name.as_deref(), Some("Ana"));
    assert!(info.is_self);
    assert_eq!(back, member);
    assert_eq!(
        super::keys::reviewed_member_arg(&super::keys::ReviewedMemberInfo {
            confirmed_under_av: 0,
            ..info
        }),
        Err(SyncError::Malformed { what: "version" })
    );
}

// The account's own replace reads as the person's own; a teammate's names the teammate, and every other notice stays as
// the engine raised it.
#[test]
fn an_own_recovery_key_replace_reads_as_the_account_s_own_and_a_teammate_s_names_the_teammate() {
    use tablepro_sync::api::key_flows::{KeyNotice, KeyNoticeKind, NoticeId};
    let (own, teammate) = (AccountId(Uuid::from_u128(1)), AccountId(Uuid::from_u128(2)));
    let notice = |kind| KeyNotice {
        id: NoticeId(Uuid::from_u128(9)),
        kind,
    };

    let mine = KeyNoticeInfo::of(notice(KeyNoticeKind::RecoveryKeyReplaced { account: own }), own);
    let theirs = KeyNoticeInfo::of(notice(KeyNoticeKind::RecoveryKeyReplaced { account: teammate }), own);
    let conflict = KeyNoticeInfo::of(
        notice(KeyNoticeKind::Conflict {
            scope: ScopeName::Personal,
        }),
        own,
    );

    assert_eq!(mine.kind, KeyNoticeKindTag::OwnRecoveryKeyReplaced);
    assert_eq!(mine.id, "00000000-0000-0000-0000-000000000009");
    assert_eq!(
        theirs.kind,
        KeyNoticeKindTag::RecoveryKeyReplaced {
            account: teammate.to_wire()
        }
    );
    assert_eq!(
        conflict.kind,
        KeyNoticeKindTag::Conflict {
            scope: "personal".to_owned()
        }
    );
}

#[test]
fn a_credential_to_rotate_names_its_connection_while_the_store_holds_it() {
    use tablepro_keys::envelope::{EnvelopeId, ParentKind, SecretKind};
    use tablepro_sync_host::keys::credential;

    use super::keys::CredentialToRotateInfo;

    let kept = Uuid::from_u128(5);
    let gone = Uuid::from_u128(6);
    let names = std::collections::HashMap::from([(kept, ("Prod".to_owned(), "postgresql".to_owned()))]);
    let id = |connection: Uuid, kind| {
        EnvelopeId::new(
            ParentKind::Connection,
            &tablepro_keys::encoding::uuid_to_wire(connection),
            kind,
        )
        .unwrap()
    };
    let profile = EnvelopeId::new(
        ParentKind::SshProfile,
        &tablepro_keys::encoding::uuid_to_wire(kept),
        SecretKind::SshPassword,
    )
    .unwrap();

    let named = CredentialToRotateInfo::from(credential(&id(kept, SecretKind::Password), &names));
    let missing = CredentialToRotateInfo::from(credential(&id(gone, SecretKind::Plugin("token".to_owned())), &names));
    let other = CredentialToRotateInfo::from(credential(&profile, &names));

    assert_eq!(named.connection_name.as_deref(), Some("Prod"));
    assert_eq!(named.connection_driver.as_deref(), Some("postgresql"));
    assert_eq!(named.field, "password");
    assert_eq!(named.connection, Some(tablepro_keys::encoding::uuid_to_wire(kept)));
    assert_eq!(
        (missing.connection_name.clone(), missing.connection_driver.clone()),
        (None, None)
    );
    assert_eq!(missing.field, "plugin.token");
    assert_eq!((other.connection.clone(), other.connection_name.clone()), (None, None));
    assert_eq!(other.parent_kind, "ssh_profile");
}

// An edit the app reported just before it quits reaches the Swift metadata before the quit goes on, and a mark the app
// still refuses when the quit sends it again is the quit call's failure.
#[tokio::test]
async fn the_quit_call_waits_for_the_downgrade_marks_and_says_when_one_failed() {
    let tasks = runtime::tasks().unwrap();
    let mirror = Arc::new(tablepro_sync_testing::FakeLegacyMirror::new());
    let opened = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::Icloud),
        cloudkit: Some(Arc::new(FakeCloudKit::signed_in("_a")) as Arc<dyn tablepro_sync::api::CloudKitTransport>),
        legacy_mirror: Some(mirror.clone() as Arc<dyn tablepro_sync::api::LegacyMirror>),
        ..parts
    })
    .await;
    let id = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44".to_owned();

    opened
        .service
        .record_host_changes("connection".to_owned(), vec![id.clone()], Vec::new())
        .await
        .unwrap();
    opened.service.flush_legacy_marks().await.unwrap();
    let marked = mirror.marks();
    // The mark the write sent and the one the quit sends again are both refused.
    mirror.fail_marks(2);
    opened
        .service
        .record_host_changes("connection".to_owned(), Vec::new(), vec![id])
        .await
        .unwrap();
    let refused = opened.service.flush_legacy_marks().await;
    let later = opened.service.flush_legacy_marks().await;

    assert!(marked >= 1, "no mark reached the Swift metadata");
    assert!(refused.is_err(), "{refused:?}");
    assert!(later.is_ok(), "{later:?}");
}

// Off to TablePro Sync is the first upload; the move back needs the count the person confirmed; a zone this device never
// used is not one to delete.
#[tokio::test]
async fn a_provider_change_runs_its_own_move_and_refuses_the_ones_that_need_the_person() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let off = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    let on = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        cloudkit: Some(Arc::new(FakeCloudKit::signed_in("_a")) as Arc<dyn tablepro_sync::api::CloudKitTransport>),
        ..parts
    })
    .await;

    let first = off.service.choose_provider(SyncProviderTag::TableproSync).await;
    let back = on.service.choose_provider(SyncProviderTag::Icloud).await.unwrap_err();
    let zone = on.service.delete_icloud_zone().await.unwrap_err();
    let same = on.service.choose_provider(SyncProviderTag::TableproSync).await;

    assert!(first.is_ok(), "{first:?}");
    assert_eq!(code(&back), "sync.not_allowed");
    assert_eq!(code(&zone), "sync.not_allowed");
    assert!(same.is_ok(), "{same:?}");
}

// E2E W4: the apps read the open move from their own threads, which are not the core's runtime. The read runs on it
// whatever the service holds, TablePro Sync's engine and file or no sign-in at all.
#[test]
fn the_open_move_is_read_from_a_thread_outside_the_runtime() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let on_service = futures::executor::block_on(open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    }));
    let off = futures::executor::block_on(open(&tasks, |parts| parts));

    let read = |service: Arc<SyncService>| {
        std::thread::spawn(move || futures::executor::block_on(service.open_move()))
            .join()
            .map(|read| read.map_err(|error| code(&error).to_owned()))
    };

    assert_eq!(read(Arc::clone(&on_service.service)).ok(), Some(Ok(None)));
    assert_eq!(read(Arc::clone(&off.service)).ok(), Some(Ok(None)));
}

// E2E F40: a last iCloud pass that cannot run fails the move with its iCloud code, and the person's go-ahead then moves
// with no iCloud call at all. A service opened for another provider has no iCloud to move from.
#[tokio::test]
async fn a_move_whose_last_icloud_pass_cannot_run_goes_ahead_without_icloud() {
    use tablepro_sync::api::cloudkit::{CloudKitFailure, CloudKitTransport};

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let cloudkit = Arc::new(FakeCloudKit::signed_in("_a"));
    cloudkit.switch_account(None);
    let opened = open(&tasks, |parts| OpenParts {
        config: SyncConfig {
            icloud_account: Some("_a".to_owned()),
            ..config(SyncProviderTag::Icloud)
        },
        cloudkit: Some(cloudkit.clone() as Arc<dyn CloudKitTransport>),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    let off = open(&tasks, |parts| OpenParts {
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    let launch = opened.service.sync_now(PassReasonTag::Launch).await;
    let draft = opened.service.begin_genesis().await.unwrap();
    let words = typed(&draft);
    opened.service.finish_genesis(draft.draft, words).await.unwrap();

    let with_last_pass = opened
        .service
        .choose_provider(SyncProviderTag::TableproSync)
        .await
        .unwrap_err();
    // Left for the first CloudKit call, so a move that made any takes it.
    cloudkit.fail_next(CloudKitFailure::Network);
    let without = opened.service.move_to_service_without_icloud().await;
    let from_off = off.service.move_to_service_without_icloud().await.unwrap_err();

    assert_eq!(
        launch.map_err(|error| code(&error).to_owned()),
        Err("sync.icloud.no_account".to_owned())
    );
    assert_eq!(code(&with_last_pass), "sync.icloud.no_account");
    assert!(
        without.is_ok(),
        "{:?}",
        without.map_err(|error| code(&error).to_owned())
    );
    assert_eq!(
        cloudkit.account_status().await,
        Err(CloudKitFailure::Network),
        "the move called CloudKit"
    );
    assert_eq!(
        Arc::clone(&opened.service).open_move().await.unwrap(),
        Some(super::moves::OpenMoveInfo {
            target: SyncProviderTag::TableproSync,
            done: true,
        })
    );
    assert_eq!(code(&from_off), "sync.not_allowed");
}

// The previous stable marks every write whatever the switch says, so a deletion with iCloud off still reaches the Swift
// metadata by the time the quit returns.
#[tokio::test]
async fn with_icloud_off_a_deletion_still_marks_the_swift_metadata_by_the_quit() {
    let tasks = runtime::tasks().unwrap();
    let mirror = Arc::new(tablepro_sync_testing::FakeLegacyMirror::new());
    let opened = open(&tasks, |parts| OpenParts {
        legacy_mirror: Some(mirror.clone() as Arc<dyn tablepro_sync::api::LegacyMirror>),
        ..parts
    })
    .await;
    let id = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44".to_owned();

    opened
        .service
        .record_host_changes("connection".to_owned(), Vec::new(), vec![id.clone()])
        .await
        .unwrap();
    opened.service.flush_legacy_marks().await.unwrap();

    let tombstones = mirror.metadata().tombstones;
    assert!(
        tombstones.iter().any(|tombstone| tombstone.record.id == id),
        "{tombstones:?}"
    );
}

// The previous stable marks every write, and the core's own stores are written by the app too, so a saved query
// written there with iCloud off reaches the Swift metadata by the time the quit returns.
#[tokio::test]
async fn with_icloud_off_a_core_store_write_marks_the_swift_metadata_by_the_quit() {
    let tasks = runtime::tasks().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = tablepro_storage::StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let saved = tablepro_storage::SavedQueryDatabase::open(&paths).await.unwrap();
    let mirror = Arc::new(tablepro_sync_testing::FakeLegacyMirror::new());
    let opened = open(&tasks, |parts| OpenParts {
        legacy_mirror: Some(mirror.clone() as Arc<dyn tablepro_sync::api::LegacyMirror>),
        saved_queries: Some(saved.clone()),
        ..parts
    })
    .await;
    let id = Uuid::new_v4();

    saved
        .saved_queries()
        .write(&tablepro_storage::SavedQueryWrite {
            queries: vec![tablepro_storage::saved_queries::SavedQuery {
                id,
                name: "Daily".to_owned(),
                query: "SELECT 1".to_owned(),
                connection_id: None,
                connection_name: String::new(),
                keyword: None,
                folder_id: None,
                order: 0,
                created_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1),
                updated_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1),
            }],
            ..tablepro_storage::SavedQueryWrite::default()
        })
        .await
        .unwrap();
    opened.service.flush_legacy_marks().await.unwrap();

    let dirty = mirror.metadata().dirty;
    let wire = id.hyphenated().to_string().to_uppercase();
    assert!(
        dirty
            .iter()
            .any(|record| record.record_type == "SQLFavorite" && record.id == wire),
        "{dirty:?}"
    );
}

// A profile that forces iCloud on a device already on TablePro Sync stops its personal sync there at once, at open and
// when the values change while the app runs, while its teams and key objects go on, until the person confirms the move
// back (core ADR 0055, Leaving a provider).
#[tokio::test]
async fn a_profile_that_forces_icloud_rests_personal_data_on_tablepro_sync_at_once() {
    use crate::account::AccountService;
    use crate::account::{ManagedPolicyArg, ManagedPolicyValues};
    use tablepro_sync::service::ServiceMode;

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let (held_dir, free_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let forced = ManagedPolicyValues {
        personal_sync_provider: Some(vec!["icloud".to_owned()]),
        ..ManagedPolicyValues::default()
    };
    let held = AccountService::holding(forced.clone(), tasks.clone(), held_dir.path());
    let free = AccountService::holding(ManagedPolicyValues::default(), tasks.clone(), free_dir.path());
    let at_open = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        account: Some(held),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    let running = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        account: Some(Arc::clone(&free)),
        link: Ok(link(&server, AccountId(Uuid::new_v4()))),
        ..parts
    })
    .await;
    let before = running.service.host.slot().now().unwrap().sync.mode();

    free.apply_policy(ManagedPolicyArg::Read { values: forced });
    let mut after = running.service.host.slot().now().unwrap().sync.mode();
    for _ in 0..100 {
        if after == ServiceMode::TeamsOnly {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        after = running.service.host.slot().now().unwrap().sync.mode();
    }

    assert_eq!(
        at_open.service.host.slot().now().unwrap().sync.mode(),
        ServiceMode::TeamsOnly
    );
    assert_eq!(before, ServiceMode::Personal);
    assert_eq!(after, ServiceMode::TeamsOnly);
}

// A restored file can hold an account-choice wait under the sign-in the app already keeps: the choice then answers
// and the engine's own file stays (Codex round 4).
#[tokio::test]
async fn a_choice_on_a_restored_wait_keeps_the_engine_s_own_file() {
    use tablepro_sync::api::state::{PushWait, Row, ScopeRow, StateIdentity};

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let signed_in = link(&server, account);
    let own = StateIdentity::Service {
        origin: signed_in.origin.clone(),
        sign_in: signed_in.sign_in.clone(),
        account,
        device_row: signed_in.device_row.clone(),
    };
    {
        let state = files.open(own.clone()).await.unwrap();
        let mut txn = state.begin().await.unwrap();
        txn.put(Row::Scope(ScopeRow {
            push_wait: Some(PushWait::AccountChoice { unsent: 0 }),
            ..ScopeRow::new(ScopeName::Personal)
        }))
        .await
        .unwrap();
        txn.commit().await.unwrap();
    }
    let kept = tablepro_sync_host::engines::identity_text(&own);
    let restored = open(&tasks, |parts| OpenParts {
        config: SyncConfig {
            service_account: kept.clone(),
            ..config(SyncProviderTag::TableproSync)
        },
        files: Some(Arc::clone(&files)),
        device_store: Some(device_store as Arc<dyn tablepro_sync::api::HostDeviceStore>),
        link: Ok(signed_in),
        ..parts
    })
    .await;

    let plan = restored.service.plan_new_identity().await.unwrap();
    let chosen = restored
        .service
        .choose_for_new_identity(super::service::NewIdentityChoiceTag::MoveMyData, plan.account)
        .await;

    assert!(chosen.is_ok(), "{chosen:?}");
    assert_eq!(restored.service.service_account(), kept);
}

// E2E F36: the server removed this Mac's row, the Mac signed itself out, and its next sign-in to the same account got a
// new row. The state file still named the removed row, so every call answered `sync.state.wrong_identity`. The start
// now takes the file over: the Mac syncs again and asks for approval as a new device, and the removed row's keys are
// gone.
#[tokio::test]
async fn a_sign_in_on_a_new_row_after_a_removal_starts_as_a_new_device() {
    use tablepro_sync::api::device_store::DeviceItem;

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let removed = link(&server, account);
    let removed_keys = DeviceItem::DeviceKeys {
        origin: removed.origin.clone(),
        account,
        device_row: removed.device_row.clone(),
    };
    let first = open(
        &tasks,
        on_one_mac(&files, &device_store, removed.clone(), SyncProviderTag::Off),
    )
    .await;
    first_upload(&first.service).await;
    let kept = first.service.service_account();
    drop(first);
    server.remove_row(&removed.device_row);
    let held_before = device_store.holds(&removed_keys);

    let again = open(&tasks, |parts| OpenParts {
        config: SyncConfig {
            service_account: kept.clone(),
            ..config(SyncProviderTag::TableproSync)
        },
        files: Some(Arc::clone(&files)),
        device_store: Some(device_store.clone() as Arc<dyn tablepro_sync::api::HostDeviceStore>),
        link: Ok(second_link(&server, account)),
        ..parts
    })
    .await;
    let passed = again.service.sync_now(PassReasonTag::Person).await;
    let mut keys = again.service.key_state().await;
    for _ in 0..100 {
        if matches!(keys, Ok(KeyStateInfo::NeedsApproval { .. })) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        keys = again.service.key_state().await;
    }
    let approvals = again.service.approvals().await;

    assert!(held_before);
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
    assert!(
        approvals.is_ok(),
        "{:?}",
        approvals.map_err(|error| code(&error).to_owned())
    );
    let keys = keys.map_err(|error| code(&error).to_owned()).unwrap();
    assert!(matches!(keys, KeyStateInfo::NeedsApproval { .. }), "{keys:?}");
    assert!(!device_store.holds(&removed_keys));
    assert_ne!(again.service.service_account(), kept);
}

// A sign-in to another account than the one whose file this device used last pushes nothing personal until the person
// picks Move my data or Start empty; a new sign-in of the same account is no switch (core ADR 0054, Another account or
// server).
#[tokio::test]
async fn another_account_on_tablepro_sync_waits_for_move_my_data_or_start_empty() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let (first_account, other_account) = (AccountId(Uuid::new_v4()), AccountId(Uuid::new_v4()));
    let first = open(&tasks, |parts| OpenParts {
        config: config(SyncProviderTag::TableproSync),
        link: Ok(link(&server, first_account)),
        ..parts
    })
    .await;
    let kept = first.service.service_account().unwrap();
    let following = || SyncConfig {
        service_account: Some(kept.clone()),
        ..config(SyncProviderTag::TableproSync)
    };
    let other = open(&tasks, |parts| OpenParts {
        config: following(),
        link: Ok(link(&server, other_account)),
        ..parts
    })
    .await;
    let same = open(&tasks, |parts| OpenParts {
        config: following(),
        link: Ok(link(&server, first_account)),
        ..parts
    })
    .await;

    // The wait is in the new file before any pass, so a quit right after the open asks again.
    let plan = other.service.plan_new_identity().await.unwrap();
    let _ = same.service.sync_now(PassReasonTag::Person).await;
    let none = same.service.plan_new_identity().await.unwrap_err();

    let kept_while_waiting = other.service.service_account();
    other
        .service
        .choose_for_new_identity(super::service::NewIdentityChoiceTag::MoveMyData, plan.account.clone())
        .await
        .unwrap();
    let kept_after = other.service.service_account();

    assert!(plan.account.ends_with(&other_account.to_wire()), "{plan:?}");
    assert_eq!(code(&none), "sync.not_allowed");
    // Until the person chooses, the app keeps the sign-in the new one follows, so every open asks again.
    assert_eq!(kept_while_waiting, Some(kept.clone()));
    assert_ne!(kept_after, Some(kept));
}

// Keys a Sign Out could not erase stay on the device until another account signs in, and that sign-in erases them as
// Sign Out would, with no revoke, since it proves nothing for that row (core ADR 0056, Erasing). The last account's
// file stays for the person's choice of what it held.
#[tokio::test]
async fn a_sign_in_to_another_account_erases_the_keys_the_last_one_left() {
    use tablepro_sync::api::device_store::DeviceItem;

    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let (first_account, other_account) = (AccountId(Uuid::new_v4()), AccountId(Uuid::new_v4()));
    let dir = tempfile::tempdir().unwrap();
    let device_store = Arc::new(FakeDeviceStore::new());
    let files: Arc<dyn StateFiles> = Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone()));
    let left = link(&server, first_account);
    let left_keys = [
        DeviceItem::DeviceKeys {
            origin: left.origin.clone(),
            account: first_account,
            device_row: left.device_row.clone(),
        },
        DeviceItem::AccountKeys {
            origin: left.origin.clone(),
            account: first_account,
            av: Version::FIRST,
        },
    ];
    let first = open(&tasks, on_one_mac(&files, &device_store, left, SyncProviderTag::Off)).await;
    first_upload(&first.service).await;
    let kept = first.service.service_account();
    // Signed out with its keys in place, as Sign Out Anyway leaves them.
    drop(first);
    let held_before = left_keys.iter().all(|item| device_store.holds(item));

    let other = open(&tasks, |parts| OpenParts {
        config: SyncConfig {
            service_account: kept,
            ..config(SyncProviderTag::TableproSync)
        },
        files: Some(Arc::clone(&files)),
        device_store: Some(device_store.clone() as Arc<dyn tablepro_sync::api::HostDeviceStore>),
        link: Ok(link(&server, other_account)),
        ..parts
    })
    .await;
    let plan = other.service.plan_new_identity().await;

    assert!(held_before);
    assert!(plan.is_ok(), "{:?}", plan.map_err(|error| code(&error).to_owned()));
    for item in &left_keys {
        assert!(!device_store.holds(item), "{item:?}");
    }
}

#[test]
fn a_waiting_record_crosses_with_its_values_as_json_text_and_a_removal_as_none() {
    use serde_json::json;
    use tablepro_records::Kind;
    use tablepro_sync::api::RecordKey;
    use tablepro_sync::api::control::{PendingApproval, RecordApproval};

    let record = RecordApproval {
        key: RecordKey::new(ScopeName::Personal, Kind::Connection, "C1"),
        name: Some("Prod".to_owned()),
        new_record: false,
        digest: [0xab; 32],
        fields: vec![
            PendingApproval {
                field: "/host".to_owned(),
                pulled: json!("db2.example.com"),
                digest: [1; 32],
                current: Some(json!("db.example.com")),
            },
            PendingApproval {
                field: "/startup_commands".to_owned(),
                pulled: serde_json::Value::Null,
                digest: [2; 32],
                current: Some(json!("SET a = 1")),
            },
        ],
    };

    let info = super::service::RecordApprovalInfo::from(record);

    assert_eq!(info.record.kind, "connection");
    assert_eq!(info.digest, "ab".repeat(32));
    assert_eq!(info.fields[0].pulled.as_deref(), Some("\"db2.example.com\""));
    assert_eq!(info.fields[0].current.as_deref(), Some("\"db.example.com\""));
    assert_eq!(info.fields[1].pulled, None);
    assert_eq!(info.fields[1].digest, "02".repeat(32));
}

#[tokio::test]
async fn the_app_hears_a_change_to_the_values_waiting_on_its_own_call() {
    use tablepro_sync::engine::EngineEvents;

    let tasks = runtime::tasks().unwrap();
    let listener = Arc::new(Listener::default());
    let signals = Arc::new(super::events::Signals::default());
    let _forwarding = super::events::forward(
        Arc::clone(&signals),
        Arc::clone(&listener) as Arc<dyn SyncListener>,
        &tasks,
    );

    signals.approvals_changed();
    for _ in 0..200 {
        if listener.approvals.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    assert_eq!(listener.approvals.load(Ordering::SeqCst), 1);
    assert_eq!(listener.status.load(Ordering::SeqCst), 0);
}

// One Mac's state files, which each service the app opens in turn runs over, and the iCloud account its file is of.
struct OneMac {
    files: Arc<SqliteStateFiles>,
    device_store: Arc<FakeDeviceStore>,
    cloudkit: Arc<FakeCloudKit>,
    _dir: tempfile::TempDir,
}

impl OneMac {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let device_store = Arc::new(FakeDeviceStore::new());
        Self {
            files: Arc::new(SqliteStateFiles::at(dir.path().join("sync"), device_store.clone())),
            device_store,
            cloudkit: Arc::new(FakeCloudKit::signed_in("_a")),
            _dir: dir,
        }
    }

    fn parts(&self, provider: SyncProviderTag, link: ServiceLink) -> impl FnOnce(OpenParts) -> OpenParts {
        let files = Arc::clone(&self.files) as Arc<dyn StateFiles>;
        let device_store = Arc::clone(&self.device_store);
        let cloudkit = Arc::clone(&self.cloudkit) as Arc<dyn tablepro_sync::api::CloudKitTransport>;
        move |parts| OpenParts {
            config: SyncConfig {
                icloud_account: Some("_a".to_owned()),
                ..config(provider)
            },
            files: Some(files),
            device_store: Some(device_store as Arc<dyn tablepro_sync::api::HostDeviceStore>),
            cloudkit: Some(cloudkit),
            link: Ok(link),
            ..parts
        }
    }

    fn icloud_file_exists(&self) -> bool {
        self.files
            .path(&tablepro_sync::api::state::StateIdentity::ICloud {
                user_record_name: "_a".to_owned(),
            })
            .exists()
    }
}

// A move from iCloud that stopped once iCloud stopped: the server takes no personal data past its grace, so the
// arrival cannot finish.
async fn a_move_that_stops_short(mac: &OneMac, tasks: &Tasks, server: &Arc<FakeServer>, account: AccountId) -> Opened {
    let opened = open(tasks, mac.parts(SyncProviderTag::Icloud, link(server, account))).await;
    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    server.set_lapsed(true);
    let stopped = opened
        .service
        .choose_provider(SyncProviderTag::TableproSync)
        .await
        .unwrap_err();
    server.set_lapsed(false);
    assert_eq!(code(&stopped), "sync.move_incomplete");
    assert_eq!(
        Arc::clone(&opened.service).open_move().await.unwrap(),
        Some(super::moves::OpenMoveInfo {
            target: SyncProviderTag::TableproSync,
            done: false,
        })
    );
    opened
}

// Off chosen over a move from iCloud that stopped short ends it: iCloud chosen again later syncs, and no move starts by
// itself as sync opens.
#[tokio::test]
async fn a_move_the_person_turned_sync_off_over_never_starts_again_by_itself() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let first = a_move_that_stops_short(&mac, &tasks, &server, account).await;

    first.service.choose_provider(SyncProviderTag::Off).await.unwrap();
    let after_off = Arc::clone(&first.service).open_move().await.unwrap();
    first.service.close().await.unwrap();
    drop(first);
    let again = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    let opened_with = Arc::clone(&again.service).open_move().await.unwrap();
    let passed = again.service.sync_now(PassReasonTag::Person).await;

    assert_eq!(after_off, None);
    assert_eq!(opened_with, None);
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// A build that did not end such a move at Off left it open. Sync opened Off ends it rather than going on with it as a
// first upload, which would send this device's data up and delete its iCloud file.
#[tokio::test]
async fn a_move_from_icloud_left_open_under_off_ends_as_sync_opens() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let first = a_move_that_stops_short(&mac, &tasks, &server, account).await;
    first.service.close().await.unwrap();
    drop(first);

    let off = open(&tasks, mac.parts(SyncProviderTag::Off, link(&server, account))).await;
    let opened_with = Arc::clone(&off.service).open_move().await.unwrap();
    off.service.close().await.unwrap();
    drop(off);
    let icloud = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    let passed = icloud.service.sync_now(PassReasonTag::Person).await;

    assert_eq!(opened_with, None);
    assert!(mac.icloud_file_exists());
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// The state files of one Mac, each open of the iCloud file holding it a moment before it answers, as the downgrade
// marks hold it while they read their owners.
struct SlowICloudFile(Arc<SqliteStateFiles>);

#[async_trait::async_trait]
impl StateFiles for SlowICloudFile {
    async fn open(
        &self,
        identity: tablepro_sync::api::state::StateIdentity,
    ) -> Result<Arc<dyn tablepro_sync::api::state::StateStore>, tablepro_sync::api::StateError> {
        let icloud = matches!(identity, tablepro_sync::api::state::StateIdentity::ICloud { .. });
        let opened = self.0.open(identity).await?;
        if icloud {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Ok(opened)
    }

    async fn delete(
        &self,
        identity: tablepro_sync::api::state::StateIdentity,
    ) -> Result<(), tablepro_sync::api::StateError> {
        self.0.delete(identity).await
    }

    async fn delete_holding(
        &self,
        identity: tablepro_sync::api::state::StateIdentity,
        held: Box<dyn Send>,
    ) -> Result<(), tablepro_sync::api::StateError> {
        self.0.delete_holding(identity, held).await
    }

    async fn other_row(
        &self,
        identity: &tablepro_sync::api::state::StateIdentity,
    ) -> Result<Option<tablepro_sync::api::state::StateIdentity>, tablepro_sync::api::StateError> {
        self.0.other_row(identity).await
    }

    async fn settled(&self) {
        self.0.settled().await;
    }
}

// Under TablePro Sync no iCloud move counts, so the launch's read answers while the iCloud file is held, as by the
// downgrade marks reading their owners.
#[tokio::test]
async fn the_open_move_answers_under_tablepro_sync_while_the_icloud_file_is_held() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let mac = OneMac::new();
    let held = mac
        .files
        .open(tablepro_sync::api::state::StateIdentity::ICloud {
            user_record_name: "_a".to_owned(),
        })
        .await
        .unwrap();

    let opened = open(
        &tasks,
        mac.parts(SyncProviderTag::TableproSync, link(&server, AccountId(Uuid::new_v4()))),
    )
    .await;
    let read = Arc::clone(&opened.service)
        .open_move()
        .await
        .map_err(|error| code(&error).to_owned());
    drop(held);

    assert_eq!(read, Ok(None));
}

// The downgrade marks read their owners from the iCloud file as sync opens Off. The move from iCloud left open still
// ends then, once they let go of the file.
#[tokio::test]
async fn a_move_from_icloud_left_open_under_off_ends_once_the_downgrade_marks_let_go_of_the_icloud_file() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let first = a_move_that_stops_short(&mac, &tasks, &server, account).await;
    first.service.close().await.unwrap();
    drop(first);

    let slow = Arc::new(SlowICloudFile(Arc::clone(&mac.files))) as Arc<dyn StateFiles>;
    let mirror = Arc::new(tablepro_sync_testing::FakeLegacyMirror::new()) as Arc<dyn tablepro_sync::api::LegacyMirror>;
    let opened_off = mac.parts(SyncProviderTag::Off, link(&server, account));
    let off = open(&tasks, move |parts| OpenParts {
        files: Some(slow),
        legacy_mirror: Some(mirror),
        ..opened_off(parts)
    })
    .await;
    let opened_with = Arc::clone(&off.service).open_move().await.unwrap();
    off.service.close().await.unwrap();
    drop(off);
    let icloud = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    let passed = icloud.service.sync_now(PassReasonTag::Person).await;

    assert_eq!(opened_with, None);
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// The Mac tells iCloud's service Off as TablePro Sync's replaces it after a move that went through, and the move stays
// done for the app to keep. Had the app never kept TablePro Sync, the person's Off ends it as sync opens Off, once the
// service before lets go of the files, and iCloud chosen again syncs the file it marked.
#[tokio::test]
async fn a_finished_move_outlives_icloud_s_own_off_and_ends_as_sync_opens_off() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let first = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    first.service.sync_now(PassReasonTag::Launch).await.unwrap();
    first
        .service
        .choose_provider(SyncProviderTag::TableproSync)
        .await
        .unwrap();

    first.service.choose_provider(SyncProviderTag::Off).await.unwrap();
    let after_off = Arc::clone(&first.service).open_move().await.unwrap();
    first.service.close().await.unwrap();
    let off = open(&tasks, mac.parts(SyncProviderTag::Off, link(&server, account))).await;
    let waited = off.service.host.slot().waits_for_file();
    drop(first);
    let under_off = Arc::clone(&off.service).open_move().await.unwrap();
    off.service.close().await.unwrap();
    drop(off);
    let again = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    let opened_with = Arc::clone(&again.service).open_move().await.unwrap();
    let passed = again.service.sync_now(PassReasonTag::Person).await;

    assert_eq!(
        after_off,
        Some(super::moves::OpenMoveInfo {
            target: SyncProviderTag::TableproSync,
            done: true,
        })
    );
    assert!(waited, "the service before let go of the files before Off opened");
    assert_eq!(under_off, None);
    assert_eq!(opened_with, None);
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// Sync opened Off while the service before still holds the state files ends the move from iCloud that service left
// once it lets go. A first upload asked for meanwhile waits for that, so the end never lands on the upload.
#[tokio::test]
async fn a_first_upload_asked_for_before_sync_settled_waits_for_the_old_move_to_end() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let first = a_move_that_stops_short(&mac, &tasks, &server, account).await;
    first.service.close().await.unwrap();
    let off = open(&tasks, mac.parts(SyncProviderTag::Off, link(&server, account))).await;
    let waited = off.service.host.slot().waits_for_file();
    let service = Arc::clone(&off.service);
    let upload = tasks.spawn_task(async move { service.choose_provider(SyncProviderTag::TableproSync).await });

    drop(first);
    let uploaded = tokio::time::timeout(Duration::from_secs(30), upload).await;
    let icloud_file_kept = mac.icloud_file_exists();
    let open_after = Arc::clone(&off.service).open_move().await.unwrap();

    assert!(waited, "the service before let go of the files before Off opened");
    assert!(
        matches!(uploaded, Ok(Ok(Ok(())))),
        "{:?}",
        uploaded.map(|joined| joined.map(|chosen| chosen.map_err(|error| code(&error).to_owned())))
    );
    assert_eq!(
        open_after,
        Some(super::moves::OpenMoveInfo {
            target: SyncProviderTag::TableproSync,
            done: true,
        })
    );
    assert!(!icloud_file_kept, "the old move ended after the upload began");
}

// A pull that never answers, the pass in flight a close has to end. `let_go` says its future went unanswered.
struct HeldPull {
    client: tablepro_sync_testing::FakeClient,
    held: Mutex<Option<Arc<tokio::sync::Notify>>>,
    pulls: AtomicUsize,
    let_go: Arc<std::sync::atomic::AtomicBool>,
}

impl HeldPull {
    fn hold_next(&self) -> Arc<tokio::sync::Notify> {
        let reached = Arc::new(tokio::sync::Notify::new());
        *self.held.lock().unwrap() = Some(Arc::clone(&reached));
        reached
    }
}

struct Unanswered(Arc<std::sync::atomic::AtomicBool>);

impl Drop for Unanswered {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl Transport for HeldPull {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        let held = self.held.lock().unwrap().take();
        if let Some(reached) = held {
            let _unanswered = Unanswered(Arc::clone(&self.let_go));
            reached.notify_one();
            std::future::pending::<()>().await;
        }
        self.client.pull(request).await
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        self.client.push(batch).await
    }
}

#[async_trait::async_trait]
impl ServiceTransport for HeldPull {
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        self.client.scopes(if_none_match, proof).await
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        self.client.revoke_key_device(proof).await
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        self.client.report_stopped(team, version, proof).await
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.client.withdraw_stopped(team, proof).await
    }

    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<tablepro_keys::encoding::KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        self.client.remove_device_row(device, expected, proof).await
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        self.client.rows_with_key_devices().await
    }
}

// Close ends TablePro Sync's pass in flight, one its scheduler runs, before it returns, and the service runs none after
// it while the app still holds it: a pass asked for meanwhile or later is cancelled and reaches no server.
#[tokio::test]
async fn a_closed_service_ends_tablepro_sync_s_pass_in_flight_and_runs_none_after_it() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    server.add_team(TeamId(Uuid::new_v4()), &[(account, Role::Owner)]);
    let base = link(&server, account);
    let wire = Arc::new(HeldPull {
        client: server.client(account, base.device_row.clone()),
        held: Mutex::default(),
        pulls: AtomicUsize::new(0),
        let_go: Arc::default(),
    });
    let transport = Arc::clone(&wire) as Arc<dyn ServiceTransport>;
    let opened = open(&tasks, |parts| OpenParts {
        link: Ok(ServiceLink { transport, ..base }),
        ..parts
    })
    .await;
    opened.service.sync_now(PassReasonTag::Launch).await.unwrap();
    let reached = wire.hold_next();
    opened
        .service
        .set_categories(SyncCategoriesArg {
            off_kinds: vec!["connection".to_owned()],
            passwords: false,
        })
        .await
        .unwrap();
    let held = tokio::time::timeout(Duration::from_secs(30), reached.notified()).await;
    let pulls = wire.pulls.load(Ordering::SeqCst);
    let service = Arc::clone(&opened.service);
    let queued = tasks.spawn_task(async move { service.sync_now(PassReasonTag::Person).await });

    let closed = tokio::time::timeout(Duration::from_secs(30), opened.service.close()).await;
    let let_go = wire.let_go.load(Ordering::SeqCst);
    let queued = tokio::time::timeout(Duration::from_secs(30), queued)
        .await
        .map(|joined| joined.unwrap().err().map(|error| code(&error).to_owned()));
    let after = opened.service.sync_now(PassReasonTag::Person).await.unwrap_err();

    assert!(held.is_ok(), "the scheduler ran no pass");
    assert!(matches!(closed, Ok(Ok(()))), "close did not return once the pass ended");
    assert!(let_go, "close returned before the pass in flight ended");
    assert_eq!(queued, Ok(Some("cancelled".to_owned())));
    assert_eq!(code(&after), "cancelled");
    assert_eq!(
        wire.pulls.load(Ordering::SeqCst),
        pulls,
        "a pass reached the server after the close"
    );
}

// Once close returns no pass runs on the service, which still takes calls that are none, and as the app lets it go
// nothing holds its state files: the service the app opens next starts on them at once.
#[tokio::test]
async fn a_closed_service_runs_no_pass_and_lets_go_of_its_state_files() {
    let tasks = runtime::tasks().unwrap();
    let server = FakeServer::new();
    let account = AccountId(Uuid::new_v4());
    let mac = OneMac::new();
    let icloud = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    icloud.service.sync_now(PassReasonTag::Launch).await.unwrap();

    icloud.service.close().await.unwrap();
    icloud.service.close().await.unwrap();
    let refused = icloud.service.sync_now(PassReasonTag::Person).await.unwrap_err();
    let keys = icloud.service.key_state().await;
    drop(icloud);
    let next = open(&tasks, mac.parts(SyncProviderTag::Icloud, link(&server, account))).await;
    let waited = next.service.host.slot().waits_for_file();
    let passed = next.service.sync_now(PassReasonTag::Person).await;

    assert_eq!(code(&refused), "cancelled");
    assert!(keys.is_ok(), "{:?}", keys.map_err(|error| code(&error).to_owned()));
    assert!(!waited, "the next service waited for a file the closed one held");
    assert!(passed.is_ok(), "{:?}", passed.map_err(|error| code(&error).to_owned()));
}

// A device of someone else has no name, and an account the team's list doesn't have keeps the one the server gives it.
#[test]
fn a_version_names_its_writer_and_this_account_s_device() {
    use tablepro_sync::adapters::library::DriverNames;
    use tablepro_sync::api::DeviceRowId;
    use tablepro_sync::api::history::{ItemVersion, VersionContent};
    use tablepro_sync_host::names::DeviceRows;

    use super::history::{ItemVersionStateTag, Naming, version_info};
    use super::team_library::{TeamLibraryItemRef, TeamLibraryKindTag};

    let vault = TeamId(Uuid::from_u128(7));
    let (ana, bo) = (AccountId(Uuid::from_u128(1)), AccountId(Uuid::from_u128(2)));
    let item = TeamLibraryItemRef {
        kind: TeamLibraryKindTag::Query,
        id: "Q1".to_owned(),
    };
    let here = DeviceRowId("dev_here".to_owned());
    let naming = Naming {
        vault,
        names: &names(vault, ana),
        rows: &DeviceRows::default(),
        me: ana,
        this_row: Some(&here),
        drivers: DriverNames::Core,
    };
    let version = |writer, device: &str, content| ItemVersion {
        version: 3,
        written_at_ms: 5,
        writer,
        writer_name: Some("Bo".to_owned()),
        device: Some(DeviceRowId(device.to_owned())),
        asks_password: false,
        content,
    };
    let readable = VersionContent::Readable {
        digest: [0xab; 32],
        fields: serde_json::from_str(r#"{"name": "Users", "query": "select 1"}"#).unwrap(),
    };

    let own = version_info(version(Some(ana), "dev_here", readable), &item, &naming);
    let other = version_info(
        version(Some(bo), "dev_there", VersionContent::Unreadable),
        &item,
        &naming,
    );
    let gone = version_info(version(None, "dev_there", VersionContent::Deleted), &item, &naming);

    let by = own.written_by.unwrap();
    assert_eq!((by.name.as_deref(), by.is_self), (Some("Ana"), true));
    assert!(own.this_device);
    assert_eq!(
        (own.state, own.digest),
        (ItemVersionStateTag::Readable, Some("ab".repeat(32)))
    );
    assert!(own.item.unwrap().fields_json.contains("select 1"));
    let by = other.written_by.unwrap();
    assert_eq!((by.name.as_deref(), by.is_self), (Some("Bo"), false));
    assert_eq!((other.this_device, other.device_name), (false, None));
    assert_eq!(
        (other.state, other.item, other.digest),
        (ItemVersionStateTag::Unreadable, None, None)
    );
    assert_eq!((gone.written_by, gone.state), (None, ItemVersionStateTag::Deleted));
}

// What a restore shows before it asks.
#[test]
fn a_version_of_a_connection_says_where_it_goes() {
    use tablepro_sync::adapters::library::DriverNames;

    use super::history::item_of;
    use super::team_library::{TeamLibraryItemRef, TeamLibraryKindTag};

    let item = TeamLibraryItemRef {
        kind: TeamLibraryKindTag::Connection,
        id: Uuid::from_u128(9).to_string(),
    };
    let fields = serde_json::from_str(
        r#"{"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": 5432, "database": "shop",
            "username": "app", "sshConfig": {"enabled": true, "host": "bastion.internal", "port": 2222,
            "username": "ops", "authMethod": "Password"}}"#,
    )
    .unwrap();

    let shown = item_of(&item, fields, DriverNames::Core).connection.unwrap();

    assert_eq!(shown.connection.host, "db.internal");
    assert_eq!(shown.connection.port, 5432);
    assert_eq!(shown.connection.username, "app");
    let tunnel = shown.connection.ssh.unwrap();
    assert_eq!((tunnel.host.as_str(), tunnel.port), ("bastion.internal", Some(2222)));
    assert_eq!(tunnel.username.as_deref(), Some("ops"));
}
