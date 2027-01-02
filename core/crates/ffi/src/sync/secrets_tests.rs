// A password end to end over the fake `/v2/sync` server (core ADRs 0044, 0051 and 0056): two Macs of one account, each
// with its own Core, connection library, secret store and state file, and the real key flows.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::credentials::{SecretKind as StoredKind, SecretLookup};
use tablepro_keys::encoding::{AccountId, Origin};
use tablepro_session::runtime::Tasks;
use tablepro_sync::api::{DeviceRowId, HostDeviceStore, StateFiles};
use tablepro_sync_host::engines::ServiceLink;
use tablepro_sync_testing::service::{Policies, ScopeOwner};
use tablepro_sync_testing::{FakeDeviceStore, FakeServer, MemoryStateFiles};
use uuid::Uuid;

use super::super::deleted_secrets::DeletedSecrets;
use super::super::keys::{KeyStateInfo, SessionPhaseTag};
use super::super::open::OpenParts;
use super::super::profile_handover::ProfileHandover;
use super::super::service::{
    HeldReasonTag, PassReasonTag, SyncCategoriesArg, SyncConfig, SyncListener, SyncPlatformTag, SyncService,
};
use super::{HostSyncedSecrets, SyncedSecretParentTag, SyncedSecretRef, core_secrets};
use crate::account::SyncProviderTag;
use crate::core_handle::Core;
use crate::drivers::AuthModeTag;
use crate::host::{
    HostConfig, HostSecretError, HostSecrets, ProfileKindTag, SecretDeletionTag, SecretItemTag, SecretKindTag,
};
use crate::library::{ConnectionRecord, ConnectionSecrets, SafeModeTag, TlsModeTag, TlsSettings};
use crate::runtime;

type Kept = Arc<Mutex<HashMap<(String, SecretKindTag), SecretString>>>;

// One Mac's Keychain for its connections.
#[derive(Default, Clone)]
struct Keychain(Kept);

impl Keychain {
    fn password(&self, connection: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .get(&(connection.to_owned(), SecretKindTag::DatabasePassword))
            .map(|secret| secret.expose_secret().to_owned())
    }
}

impl HostSecrets for Keychain {
    fn load(&self, connection_id: String, kind: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(self.0.lock().unwrap().get(&(connection_id, kind)).cloned())
    }

    fn store(
        &self,
        connection_id: String,
        kind: SecretKindTag,
        secret: SecretString,
        _: String,
    ) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().insert((connection_id, kind), secret);
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, connection_id: String, kind: SecretKindTag) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().remove(&(connection_id, kind));
        Ok(())
    }

    fn delete_connection(&self, connection_id: String) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().retain(|(id, _), _| *id != connection_id);
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::NotOwned)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

// The secrets the Mac keeps for its profiles, which `HostSecrets` does not reach.
#[derive(Default, Clone)]
struct ProfileSecrets(Arc<Mutex<HashMap<(String, String), SecretString>>>);

impl HostSyncedSecrets for ProfileSecrets {
    fn kinds(&self, parent: SyncedSecretParentTag) -> Vec<String> {
        match parent {
            SyncedSecretParentTag::SshProfile => vec!["ssh_password".to_owned()],
            SyncedSecretParentTag::CredentialProfile => vec!["password".to_owned()],
            SyncedSecretParentTag::Connection => Vec::new(),
        }
    }

    fn load(&self, secret: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError> {
        Ok(self.0.lock().unwrap().get(&(secret.parent_id, secret.kind)).cloned())
    }

    fn store(&self, secret: SyncedSecretRef, value: SecretString) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().insert((secret.parent_id, secret.kind), value);
        Ok(())
    }

    fn delete(&self, secret: SyncedSecretRef) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().remove(&(secret.parent_id, secret.kind));
        Ok(())
    }

    fn writes(&self, _: SyncedSecretRef) -> Result<Option<u64>, HostSecretError> {
        Ok(None)
    }
}

// The Core's own store for the profiles' secrets where the app names none, with the kinds Windows keeps (0088).
struct CoreKept(ProfileSecrets);

impl HostSyncedSecrets for CoreKept {
    fn kinds(&self, parent: SyncedSecretParentTag) -> Vec<String> {
        crate::profile_secrets::kinds(parent)
    }

    fn load(&self, secret: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError> {
        self.0.load(secret)
    }

    fn store(&self, secret: SyncedSecretRef, value: SecretString) -> Result<(), HostSecretError> {
        self.0.store(secret, value)
    }

    fn delete(&self, secret: SyncedSecretRef) -> Result<(), HostSecretError> {
        self.0.delete(secret)
    }

    fn writes(&self, secret: SyncedSecretRef) -> Result<Option<u64>, HostSecretError> {
        self.0.writes(secret)
    }
}

// Who keeps a device's profile secrets: the app, as on the Mac, or the Core, as on Windows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keeper {
    App,
    Core,
}

struct Quiet;

impl SyncListener for Quiet {
    fn status_changed(&self) {}

    fn keys_changed(&self) {}

    fn approvals_changed(&self) {}
}

struct Mac {
    core: Arc<Core>,
    keychain: Keychain,
    profiles: ProfileSecrets,
    service: Arc<SyncService>,
    row: DeviceRowId,
    _dir: tempfile::TempDir,
}

const ORIGIN: &str = "https://sync.example.com";

fn record(name: &str, host: &str) -> ConnectionRecord {
    ConnectionRecord {
        id: String::new(),
        name: name.to_owned(),
        driver_id: "postgres".to_owned(),
        host: host.to_owned(),
        port: 5432,
        database: "shop".to_owned(),
        username: "app".to_owned(),
        auth_mode: AuthModeTag::Password,
        tls: TlsSettings {
            mode: TlsModeTag::Disable,
            ca_file: None,
            client_certificate: None,
            client_key: None,
            server_name: None,
        },
        ssh: None,
        safe_mode: SafeModeTag::Silent,
        query_timeout_secs: None,
        color: None,
        group_id: None,
        last_opened_ms: None,
        tags: Vec::new(),
        ai_policy: None,
        external_access: None,
        project_id: None,
        icon: None,
        order: 0,
        local_only: None,
        connect_timeout_secs: None,
        allows_file_access: None,
        edited_from: None,
        oracle: None,
        recorded_type: None,
    }
}

impl Mac {
    // A Mac signed in to `account` on `row`, with TablePro Sync and its Passwords switch on.
    async fn open(tasks: &Tasks, server: &Arc<FakeServer>, account: AccountId, row: &str) -> Self {
        Self::open_as(tasks, server, account, row, Keeper::App).await
    }

    async fn open_as(tasks: &Tasks, server: &Arc<FakeServer>, account: AccountId, row: &str, keeper: Keeper) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let keychain = Keychain::default();
        let profiles = ProfileSecrets::default();
        let core = Core::new(
            HostConfig {
                client_version: "test".to_owned(),
                storage_dir: Some(dir.path().join("store").display().to_string()),
            },
            Box::new(keychain.clone()),
        )
        .unwrap();
        let row = DeviceRowId(row.to_owned());
        let store = core.connection_store().unwrap();
        let host: Arc<dyn HostSyncedSecrets> = match keeper {
            Keeper::App => Arc::new(profiles.clone()),
            Keeper::Core => Arc::new(CoreKept(profiles.clone())),
        };
        let handover = (keeper == Keeper::Core).then(|| {
            ProfileHandover::new(
                core.vault(),
                store.clone(),
                core.writes(),
                Arc::clone(&host),
                tasks.clone(),
            )
        });
        let secrets = Arc::new(core_secrets(
            core.vault(),
            store.clone(),
            core.writes(),
            Some(host),
            tasks.clone(),
        ));
        let parts = OpenParts {
            config: SyncConfig {
                platform: SyncPlatformTag::Macos,
                provider: SyncProviderTag::Off,
                categories: SyncCategoriesArg {
                    off_kinds: Vec::new(),
                    passwords: true,
                },
                icloud_account: None,
                service_account: None,
                route_publisher: None,
            },
            account: None,
            files: Some(Arc::new(MemoryStateFiles::new()) as Arc<dyn StateFiles>),
            connections: Some(store.clone()),
            cloudkit: None,
            settings: None,
            device_store: Some(Arc::new(FakeDeviceStore::new()) as Arc<dyn HostDeviceStore>),
            legacy_mirror: None,
            library: Some(store),
            history: None,
            saved_queries: None,
            link: Ok(ServiceLink {
                origin: Origin::parse(ORIGIN).unwrap(),
                sign_in: "sync.example.com".to_owned(),
                account,
                device_row: row.clone(),
                transport: Arc::new(server.client(account, row.clone())),
                binding: None,
            }),
            session: None,
            listener: Arc::new(Quiet),
            team_library: None,
            secrets: Some(secrets),
            handover,
            deleted_secrets: Some(DeletedSecrets {
                store: core.connection_store().unwrap(),
                writes: core.writes(),
                deleter: core.deleter(),
                tasks: tasks.clone(),
            }),
        };
        let opener = tasks.clone();
        let service = tasks
            .spawn_task(async move { SyncService::open(opener, parts).await })
            .await
            .unwrap();
        Self {
            core,
            keychain,
            profiles,
            service,
            row,
            _dir: dir,
        }
    }

    async fn pass(&self) {
        self.service.sync_now(PassReasonTag::Person).await.unwrap();
    }

    // The server takes this Mac's device key as approved, as the real one does once the approval change set lands.
    async fn server_approves(&self, server: &FakeServer) {
        let engine = self.service.host.slot().now().unwrap();
        let held = engine.keys.device_keys().await.unwrap();
        let dsk = held.current.unwrap().dsk.public().unwrap().0;
        server.approve(&self.row, dsk);
    }

    async fn save(&self, name: &str, host: &str, password: &str) -> String {
        let saved = self
            .core
            .library()
            .unwrap()
            .save(
                record(name, host),
                ConnectionSecrets {
                    database_password: Some(SecretString::from(password.to_owned())),
                    ssh_password: None,
                    ssh_passphrase: None,
                },
            )
            .await
            .unwrap();
        saved.id.to_uppercase()
    }

    // The first Mac: keys behind a confirmed recovery key, then its personal data onto TablePro Sync.
    async fn first_upload(&self, server: &FakeServer) -> SecretString {
        self.pass().await;
        let draft = self.service.begin_genesis().await.unwrap();
        let recovery = draft.text.clone();
        let typed = typed(&draft.text, &draft.check);
        self.service.finish_genesis(draft.draft, typed).await.unwrap();
        self.server_approves(server).await;
        self.service
            .choose_provider(SyncProviderTag::TableproSync)
            .await
            .unwrap();
        self.pass().await;
        recovery
    }

    // `self` asks, `approver` picks the request, both compare the same words and confirm.
    async fn approved_by(&self, approver: &Mac, server: &FakeServer) {
        self.pass().await;
        let request = self.service.request_approval().await.unwrap();
        approver.pass().await;
        approver.service.choose_approval_request(request.clone()).await.unwrap();
        self.pass().await;
        let words = |phase: SessionPhaseTag| match phase {
            SessionPhaseTag::Compare { words } => words,
            other => panic!("no words to compare: {other:?}"),
        };
        let mine = words(self.service.approval_session(request.clone()).await.unwrap().phase);
        approver.pass().await;
        let theirs = words(approver.service.approval_session(request.clone()).await.unwrap().phase);
        assert_eq!(mine, theirs);
        approver
            .service
            .confirm_approval_session(request.clone())
            .await
            .unwrap();
        self.pass().await;
        let session = self.service.confirm_approval_session(request).await.unwrap();
        assert_eq!(session.phase, SessionPhaseTag::Approved);
        self.server_approves(server).await;
        self.service
            .choose_provider(SyncProviderTag::TableproSync)
            .await
            .unwrap();
        self.pass().await;
    }

    // As a connect that kept the password it logged in with, which writes no record.
    async fn save_password(&self, connection: &str, password: &str) {
        let id = Uuid::parse_str(connection).unwrap();
        self.core
            .vault()
            .store(
                id,
                StoredKind::DatabasePassword,
                &SecretString::from(password.to_owned()),
                "",
            )
            .await
            .unwrap();
    }

    async fn remove_password(&self, connection: &str) {
        let id = Uuid::parse_str(connection).unwrap();
        self.core
            .vault()
            .delete_kind(id, StoredKind::DatabasePassword)
            .await
            .unwrap();
    }

    async fn vault_password(&self, connection: &str) -> Option<String> {
        let id = Uuid::parse_str(connection).unwrap();
        match self.core.vault().load(id, StoredKind::DatabasePassword).await.unwrap() {
            SecretLookup::Found(secret) => Some(secret.expose_secret().to_owned()),
            SecretLookup::NotStored => None,
        }
    }
}

// The fake server at this machine's time: the engine's key flows read the system clock, and an approval session the
// server dated months back would read as expired.
fn server_now() -> Arc<FakeServer> {
    let server = FakeServer::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    server.advance_clock(i64::try_from(now).unwrap() - server.now_us());
    server
}

fn typed(text: &SecretString, check: &[u8]) -> Vec<SecretString> {
    let groups: Vec<String> = text.expose_secret().split('-').map(str::to_lowercase).collect();
    check
        .iter()
        .map(|index| SecretString::from(groups[usize::from(*index)].clone()))
        .collect()
}

fn envelope_id(connection: &str) -> String {
    format!("connection/{connection}/password")
}

fn stored_envelope(server: &FakeServer, account: AccountId, connection: &str) -> Option<serde_json::Value> {
    server
        .stored(
            ScopeOwner::Personal(account),
            "secret_envelope",
            &envelope_id(connection),
        )
        .filter(|record| record.deleted.is_none())
        .and_then(|record| record.fields)
}

fn kv(fields: &serde_json::Value) -> u64 {
    fields["kv"].as_u64().unwrap()
}

#[tokio::test]
async fn a_password_saved_on_one_mac_opens_on_the_next_one_and_never_reaches_the_server_in_the_clear() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let connection = first.save("prod", "db.internal", "hunter2").await;
    first.first_upload(&server).await;

    let sealed = stored_envelope(&server, account, &connection).expect("the envelope went up");
    let second = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5").await;
    second.approved_by(&first, &server).await;
    let opened = second.vault_password(&connection).await;
    let held = second.service.held_records().await.unwrap();
    second.pass().await;
    let unchanged = stored_envelope(&server, account, &connection);

    assert!(!sealed.to_string().contains("hunter2"), "{sealed}");
    for member in ["suite", "kv", "nonce", "ct"] {
        assert!(sealed.get(member).is_some(), "{member}: {sealed}");
    }
    // A new connection lands with its password, with nothing for the person to approve (0114, Approvals).
    assert_eq!(opened.as_deref(), Some("hunter2"));
    assert!(
        held.iter().all(|held| held.reason != HeldReasonTag::AwaitingApproval),
        "{held:?}"
    );
    assert_eq!(
        second.keychain.password(&connection.to_lowercase()).as_deref(),
        Some("hunter2")
    );
    assert_eq!(
        unchanged,
        Some(sealed),
        "a password that did not change is not sealed again"
    );
}

#[tokio::test]
async fn a_password_changed_on_either_mac_reaches_the_other_and_a_removed_one_is_removed() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let connection = first.save("prod", "db.internal", "hunter2").await;
    first.first_upload(&server).await;
    let second = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5").await;
    second.approved_by(&first, &server).await;
    second.pass().await;

    second.save_password(&connection, "correct horse").await;
    second.pass().await;
    first.pass().await;
    let changed = first.vault_password(&connection).await;
    first.remove_password(&connection).await;
    first.pass().await;
    second.pass().await;
    let removed = second.vault_password(&connection).await;

    assert_eq!(changed.as_deref(), Some("correct horse"));
    assert_eq!(stored_envelope(&server, account, &connection), None);
    assert_eq!(removed, None);
}

#[tokio::test]
async fn a_new_recovery_key_seals_every_password_again_under_the_new_key_and_both_macs_still_read_it() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let connection = first.save("prod", "db.internal", "hunter2").await;
    let recovery = first.first_upload(&server).await;
    let second = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5").await;
    second.approved_by(&first, &server).await;
    second.pass().await;
    let before = stored_envelope(&server, account, &connection).unwrap();

    let draft = first.service.begin_replace_recovery_key(recovery).await.unwrap();
    let keep: Vec<String> = draft
        .devices
        .iter()
        .filter(|reviewed| !reviewed.device.this_device)
        .map(|reviewed| reviewed.device.key_device.clone())
        .collect();
    let typed = typed(&draft.recovery.text, &draft.recovery.check);
    first
        .service
        .finish_replace_recovery_key(draft.recovery.draft, typed, keep)
        .await
        .unwrap();
    first.pass().await;
    second.pass().await;
    first.pass().await;
    let after = stored_envelope(&server, account, &connection).unwrap();
    first.save_password(&connection, "after rotation").await;
    first.pass().await;
    second.pass().await;

    assert_eq!(kv(&before), 1);
    assert_eq!(kv(&after), 2, "{after}");
    assert!(matches!(
        second.service.key_state().await.unwrap(),
        KeyStateInfo::Approved { av: 2, .. }
    ));
    assert_eq!(
        second.vault_password(&connection).await.as_deref(),
        Some("after rotation")
    );
}

#[tokio::test]
async fn with_password_sync_off_no_password_goes_up_the_scope_says_why_and_each_mac_keeps_its_own() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let connection = first.save("prod", "db.internal", "hunter2").await;
    first.first_upload(&server).await;
    first.pass().await;
    let policy = first
        .service
        .scope_statuses()
        .into_iter()
        .find(|scope| scope.scope == "personal")
        .and_then(|scope| scope.password_sync);

    server.set_policies(Policies::default());
    first.pass().await;
    let on_again = stored_envelope(&server, account, &connection);
    server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });
    first.pass().await;

    assert_eq!(policy, Some(false));
    assert!(on_again.is_some(), "turned back on, the password goes up");
    assert_eq!(
        stored_envelope(&server, account, &connection),
        None,
        "turned off, the server tombstones it"
    );
    assert_eq!(first.vault_password(&connection).await.as_deref(), Some("hunter2"));
    assert_eq!(first.service.status().problem, None);
}

#[tokio::test]
async fn before_the_recovery_key_is_confirmed_a_password_stays_on_the_mac() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let connection = first.save("prod", "db.internal", "hunter2").await;
    first.pass().await;

    let plan = first.service.plan_move_to_service().await.unwrap();
    let draft = first.service.begin_genesis().await.unwrap();
    first.pass().await;

    assert_eq!(plan.secrets_to_seal, 1, "{plan:?}");
    assert_eq!(stored_envelope(&server, account, &connection), None);
    drop(draft);
}

// A connection's own secrets stay in this Core's store; a profile's go to the app's, under the record's id as the wire
// names it, and only the kinds the app said it keeps.
#[tokio::test]
async fn a_profile_s_secret_goes_through_the_app_and_a_connection_s_through_this_core() {
    use tablepro_records::Kind;
    use tablepro_records::envelope::SecretKind;
    use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};

    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let mac = Mac::open(
        &tasks,
        &server,
        AccountId(Uuid::new_v4()),
        "dev_01k8d6wpggfd68tbhz818p4ww4",
    )
    .await;
    let secrets = core_secrets(
        mac.core.vault(),
        mac.core.connection_store().unwrap(),
        mac.core.writes(),
        Some(Arc::new(mac.profiles.clone()) as Arc<dyn HostSyncedSecrets>),
        tasks.clone(),
    );
    let profile = Uuid::new_v4();
    let connection = Uuid::new_v4();
    let of = |parent, parent_id, secret| SecretRef {
        parent,
        parent_id,
        secret,
    };

    secrets
        .store(
            &of(Kind::SshProfile, profile, SecretKind::SshPassword),
            &SecretString::from("tunnel"),
        )
        .await
        .unwrap();
    secrets
        .store(
            &of(Kind::Connection, connection, SecretKind::Password),
            &SecretString::from("hunter2"),
        )
        .await
        .unwrap();
    let unkept = secrets
        .load(&of(Kind::SshProfile, profile, SecretKind::SshTotpSecret))
        .await;

    assert_eq!(
        secrets.kinds(Kind::Connection),
        [
            SecretKind::Password,
            SecretKind::SshPassword,
            SecretKind::SshKeyPassphrase
        ]
    );
    assert_eq!(secrets.kinds(Kind::SshProfile), [SecretKind::SshPassword]);
    assert_eq!(secrets.kinds(Kind::CredentialProfile), [SecretKind::Password]);
    let held = mac.profiles.0.lock().unwrap().clone();
    assert_eq!(
        held.get(&(tablepro_records::record_id::uuid_id(profile), "ssh_password".to_owned()))
            .map(|secret| secret.expose_secret().to_owned())
            .as_deref(),
        Some("tunnel")
    );
    assert_eq!(
        held.len(),
        1,
        "a connection's password never reaches the app's other store"
    );
    assert_eq!(
        mac.keychain.password(&connection.to_string()).as_deref(),
        Some("hunter2")
    );
    assert!(unkept.is_err(), "a kind the app does not keep is never asked for");
}

// A record and its secrets are read as one library write left them: a read waits for a save in flight, so a password
// is never sealed for the destination the save is replacing.
#[tokio::test]
async fn secrets_are_read_between_library_writes_never_during_one() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let mac = Mac::open(
        &tasks,
        &server,
        AccountId(Uuid::new_v4()),
        "dev_01k8d6wpggfd68tbhz818p4ww4",
    )
    .await;
    mac.save("prod", "db.internal", "hunter2").await;
    let saving = Arc::clone(&mac.core.writes()).lock_owned().await;
    let service = Arc::clone(&mac.service);
    let mut plan = tasks.spawn_task(async move { service.plan_move_to_service().await });

    let during = tokio::time::timeout(std::time::Duration::from_millis(300), &mut plan).await;
    drop(saving);
    let after = plan.await.unwrap().unwrap();

    assert!(
        during.is_err(),
        "the read went on while a library write held the library"
    );
    assert_eq!(after.secrets_to_seal, 1);
}

// The Mac's host for every secret it syncs, its connections' own among them, counting each item's writes.
#[derive(Default, Clone)]
struct EverySecret(
    Arc<Mutex<HashMap<(String, String), SecretString>>>,
    Arc<Mutex<HashMap<(String, String), u64>>>,
);

impl HostSyncedSecrets for EverySecret {
    fn kinds(&self, parent: SyncedSecretParentTag) -> Vec<String> {
        match parent {
            SyncedSecretParentTag::Connection => vec![
                "password".to_owned(),
                "ssl_key_passphrase".to_owned(),
                "password".to_owned(),
            ],
            SyncedSecretParentTag::SshProfile | SyncedSecretParentTag::CredentialProfile => Vec::new(),
        }
    }

    fn load(&self, secret: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError> {
        Ok(self.0.lock().unwrap().get(&(secret.parent_id, secret.kind)).cloned())
    }

    fn store(&self, secret: SyncedSecretRef, value: SecretString) -> Result<(), HostSecretError> {
        let item = (secret.parent_id, secret.kind);
        *self.1.lock().unwrap().entry(item.clone()).or_default() += 1;
        self.0.lock().unwrap().insert(item, value);
        Ok(())
    }

    fn delete(&self, secret: SyncedSecretRef) -> Result<(), HostSecretError> {
        let item = (secret.parent_id, secret.kind);
        *self.1.lock().unwrap().entry(item.clone()).or_default() += 1;
        self.0.lock().unwrap().remove(&item);
        Ok(())
    }

    fn writes(&self, secret: SyncedSecretRef) -> Result<Option<u64>, HostSecretError> {
        Ok(Some(
            self.1
                .lock()
                .unwrap()
                .get(&(secret.parent_id, secret.kind))
                .copied()
                .unwrap_or_default(),
        ))
    }
}

// A connection's password the app names goes through the app, which keeps a pulled one on the device only, never
// through `HostSecrets`, whose items may follow the app's iCloud Keychain switch; one it leaves out still goes
// through this Core's own store.
#[tokio::test]
async fn a_connection_secret_the_app_names_goes_through_the_app_and_never_this_core_s_store() {
    use tablepro_records::Kind;
    use tablepro_records::envelope::SecretKind;
    use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};

    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let mac = Mac::open(
        &tasks,
        &server,
        AccountId(Uuid::new_v4()),
        "dev_01k8d6wpggfd68tbhz818p4ww4",
    )
    .await;
    let host = EverySecret::default();
    let secrets = core_secrets(
        mac.core.vault(),
        mac.core.connection_store().unwrap(),
        mac.core.writes(),
        Some(Arc::new(host.clone()) as Arc<dyn HostSyncedSecrets>),
        tasks.clone(),
    );
    let connection = Uuid::new_v4();
    let of = |secret| SecretRef {
        parent: Kind::Connection,
        parent_id: connection,
        secret,
    };

    secrets
        .store(&of(SecretKind::Password), &SecretString::from("pulled"))
        .await
        .unwrap();
    secrets
        .store(&of(SecretKind::SshPassword), &SecretString::from("tunnel"))
        .await
        .unwrap();

    assert_eq!(
        secrets.kinds(Kind::Connection),
        [
            SecretKind::Password,
            SecretKind::SslKeyPassphrase,
            SecretKind::SshPassword,
            SecretKind::SshKeyPassphrase
        ]
    );
    let held = host.0.lock().unwrap().clone();
    assert_eq!(
        held.get(&(tablepro_records::record_id::uuid_id(connection), "password".to_owned()))
            .map(|secret| secret.expose_secret().to_owned())
            .as_deref(),
        Some("pulled")
    );
    assert_eq!(mac.keychain.password(&connection.to_string()), None);
    assert_eq!(
        mac.keychain
            .0
            .lock()
            .unwrap()
            .get(&(connection.to_string(), SecretKindTag::SshPassword))
            .map(|secret| secret.expose_secret().to_owned())
            .as_deref(),
        Some("tunnel")
    );
    // The app counts the writes of what it keeps, and this Core's own store counts none.
    assert_eq!(secrets.writes(&of(SecretKind::Password)).await.unwrap(), Some(1));
    assert_eq!(secrets.writes(&of(SecretKind::SshPassword)).await.unwrap(), None);
}

impl Mac {
    // A change to the library's credential profiles under the store's write lock, so a pass that writes the library
    // meanwhile cannot make it stale.
    async fn change_credential_profiles(&self, changes: Vec<tablepro_storage::LibraryChange>) {
        let store = self.core.connection_store().unwrap();
        runtime::tasks()
            .unwrap()
            .spawn_blocking_task(move || store.apply_synced_blocking(|_| changes))
            .await
            .unwrap()
            .unwrap();
    }

    fn profile_password(&self, profile: Uuid) -> Option<String> {
        self.profiles
            .0
            .lock()
            .unwrap()
            .get(&(tablepro_records::record_id::uuid_id(profile), "password".to_owned()))
            .map(|secret| secret.expose_secret().to_owned())
    }

    fn set_profile_password(&self, profile: Uuid, password: Option<&str>) {
        let key = (tablepro_records::record_id::uuid_id(profile), "password".to_owned());
        let mut held = self.profiles.0.lock().unwrap();
        match password {
            Some(password) => held.insert(key, SecretString::from(password.to_owned())),
            None => held.remove(&key),
        };
    }
}

fn credential_profile(id: Uuid, name: &str) -> tablepro_storage::LibraryChange {
    tablepro_storage::LibraryChange::CredentialProfile(tablepro_storage::CredentialProfile {
        id,
        name: name.to_owned(),
        username: "app_reader".to_owned(),
        password: tablepro_storage::CredentialPassword::Stored,
        secure_field_ids: Vec::new(),
        order: 0,
        unknown: std::collections::BTreeMap::new(),
    })
}

// A profile another device deleted leaves its password here for the app, which hands it to the connections here still
// using the profile before it deletes it (`ConnectionStorage.handOverPulledProfileDeletions`); a password removed from a
// profile that stays is removed here too.
#[tokio::test]
async fn a_pulled_profile_deletion_leaves_its_password_for_the_app_to_hand_over() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let (kept, deleted) = (Uuid::new_v4(), Uuid::new_v4());
    let first = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    first
        .change_credential_profiles(vec![
            credential_profile(kept, "Reader"),
            credential_profile(deleted, "Writer"),
        ])
        .await;
    first.set_profile_password(kept, Some("reader-secret"));
    first.set_profile_password(deleted, Some("writer-secret"));
    first.first_upload(&server).await;
    let second = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5").await;
    second.approved_by(&first, &server).await;
    second.pass().await;
    let landed = (second.profile_password(kept), second.profile_password(deleted));

    first.set_profile_password(kept, None);
    first
        .change_credential_profiles(vec![tablepro_storage::LibraryChange::CredentialProfileGone(deleted)])
        .await;
    first.pass().await;
    second.pass().await;
    let profiles: Vec<String> = second
        .core
        .library()
        .unwrap()
        .library_contents()
        .await
        .unwrap()
        .credential_profiles
        .into_iter()
        .map(|profile| profile.id)
        .collect();

    assert_eq!(
        landed,
        (Some("reader-secret".to_owned()), Some("writer-secret".to_owned()))
    );
    assert_eq!(profiles, [kept.to_string()]);
    assert_eq!(second.profile_password(kept), None);
    assert_eq!(second.profile_password(deleted).as_deref(), Some("writer-secret"));
}

impl Mac {
    async fn save_tunneled(&self, name: &str, host: &str, password: &str) -> String {
        let saved = self
            .core
            .library()
            .unwrap()
            .save(
                ConnectionRecord {
                    ssh: Some(bastion()),
                    ..record(name, host)
                },
                ConnectionSecrets {
                    database_password: Some(SecretString::from(password.to_owned())),
                    ssh_password: None,
                    ssh_passphrase: None,
                },
            )
            .await
            .unwrap();
        saved.id.to_uppercase()
    }

    fn profile_secret(&self, profile: Uuid, kind: &str) -> Option<String> {
        self.profiles
            .0
            .lock()
            .unwrap()
            .get(&(tablepro_records::record_id::uuid_id(profile), kind.to_owned()))
            .map(|secret| secret.expose_secret().to_owned())
    }

    fn set_profile_secret(&self, profile: Uuid, kind: &str, value: &str) {
        self.profiles.0.lock().unwrap().insert(
            (tablepro_records::record_id::uuid_id(profile), kind.to_owned()),
            SecretString::from(value.to_owned()),
        );
    }

    async fn link(&self, connection: &str, ssh: Option<Uuid>, credentials: Option<Uuid>) {
        let library = self.core.library().unwrap();
        let details = library.connection_details(connection.to_owned()).await.unwrap();
        library
            .set_connection_details(
                connection.to_owned(),
                crate::library_details::ConnectionDetailsRecord {
                    ssh_profile_id: ssh.map(|id| id.to_string()),
                    credential_profile_id: credentials.map(|id| id.to_string()),
                    ..details
                },
            )
            .await
            .unwrap();
    }

    async fn connection(&self, connection: &str) -> crate::library_contents::LibraryConnectionRecord {
        self.core
            .library()
            .unwrap()
            .library_contents()
            .await
            .unwrap()
            .connections
            .into_iter()
            .find(|held| held.connection.id.eq_ignore_ascii_case(connection))
            .expect("the connection is here")
    }

    fn connection_secret(&self, connection: &str, kind: SecretKindTag) -> Option<String> {
        self.keychain
            .0
            .lock()
            .unwrap()
            .get(&(connection.to_lowercase(), kind))
            .map(|secret| secret.expose_secret().to_owned())
    }

    // The handover runs on its own task once the pull's write lands, and deleting the profile's items is its last step.
    async fn until_profile_secrets_gone(&self, profile: Uuid) {
        let gone = async {
            while self
                .profiles
                .0
                .lock()
                .unwrap()
                .keys()
                .any(|(parent, _)| *parent == tablepro_records::record_id::uuid_id(profile))
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), gone)
            .await
            .expect("the deleted profile's secrets stayed");
    }
}

impl Mac {
    async fn until_unlinked(&self, connection: &str) {
        let unlinked = async {
            loop {
                let details = self.connection(connection).await.details;
                if details.ssh_profile_id.is_none() && details.credential_profile_id.is_none() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), unlinked)
            .await
            .expect("the connection kept its profile link");
    }
}

fn bastion() -> crate::library::SshSettings {
    crate::library::SshSettings {
        host: "bastion.example.com".to_owned(),
        port: Some(2222),
        username: Some("deploy".to_owned()),
        jump_hosts: Vec::new(),
        auth: crate::library::SshAuthTag::Password,
        enabled: Some(true),
        options: None,
    }
}

fn ssh_profile(id: Uuid, name: &str) -> tablepro_storage::LibraryChange {
    let mut ssh =
        tablepro_storage::SavedSshConfig::new("bastion.example.com", tablepro_storage::SavedSshAuth::Password);
    ssh.port = Some(2222);
    ssh.username = Some("deploy".to_owned());
    tablepro_storage::LibraryChange::SshProfile(tablepro_storage::SshProfile {
        id,
        name: name.to_owned(),
        ssh,
    })
}

fn asking_profile(id: Uuid, name: &str) -> tablepro_storage::LibraryChange {
    tablepro_storage::LibraryChange::CredentialProfile(tablepro_storage::CredentialProfile {
        id,
        name: name.to_owned(),
        username: "app_reader".to_owned(),
        password: tablepro_storage::CredentialPassword::Prompt,
        secure_field_ids: Vec::new(),
        order: 0,
        unknown: std::collections::BTreeMap::new(),
    })
}

// Where the Core keeps the profiles' secrets, as on Windows, a profile another device deleted hands its tunnel and its
// secrets to each connection here still linked to it, then its own items go (0111).
#[tokio::test]
async fn a_pulled_ssh_profile_deletion_hands_its_tunnel_and_secrets_to_a_linked_connection_where_the_core_keeps_them() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let profile = Uuid::new_v4();
    let mac = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    mac.change_credential_profiles(vec![ssh_profile(profile, "Bastion")])
        .await;
    mac.set_profile_secret(profile, "ssh_password", "tunnel-secret");
    // A link goes up only with the tunnel on, as the Mac sends it.
    let connection = mac.save_tunneled("prod", "db.internal", "hunter2").await;
    mac.link(&connection, Some(profile), None).await;
    mac.first_upload(&server).await;
    let pc = Mac::open_as(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5", Keeper::Core).await;
    pc.approved_by(&mac, &server).await;
    pc.pass().await;
    let landed = (
        pc.profile_secret(profile, "ssh_password"),
        pc.connection(&connection).await.details.ssh_profile_id,
    );

    mac.change_credential_profiles(vec![tablepro_storage::LibraryChange::SshProfileGone(profile)])
        .await;
    mac.pass().await;
    pc.pass().await;
    pc.until_profile_secrets_gone(profile).await;
    let handed = pc.connection(&connection).await;

    assert_eq!(landed, (Some("tunnel-secret".to_owned()), Some(profile.to_string())));
    assert_eq!(handed.details.ssh_profile_id, None);
    assert!(
        handed.device.ssh_profile_unlinked,
        "the next pass sends the removed link"
    );
    let ssh = handed.connection.ssh.expect("the tunnel stays");
    assert_eq!(
        (ssh.host.as_str(), ssh.port, ssh.username.as_deref(), ssh.enabled),
        ("bastion.example.com", Some(2222), Some("deploy"), Some(true))
    );
    assert_eq!(
        pc.connection_secret(&connection, SecretKindTag::SshPassword).as_deref(),
        Some("tunnel-secret")
    );
    assert_eq!(pc.vault_password(&connection).await.as_deref(), Some("hunter2"));
}

// The same for a credential profile: its user and stored password become the connection's own, and one that asks
// leaves no password from before the link to sign in with.
#[tokio::test]
async fn a_pulled_credential_profile_deletion_hands_its_user_and_password_to_a_linked_connection_where_the_core_keeps_them()
 {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    let (kept, deleted, asking) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let mac = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    mac.change_credential_profiles(vec![
        credential_profile(kept, "Reader"),
        credential_profile(deleted, "Writer"),
        asking_profile(asking, "Ask"),
    ])
    .await;
    mac.set_profile_password(kept, Some("reader-secret"));
    mac.set_profile_password(deleted, Some("writer-secret"));
    let (linked, other, prompted) = (
        mac.save("prod", "db.internal", "hunter2").await,
        mac.save("staging", "staging.internal", "swordfish").await,
        mac.save("audit", "audit.internal", "old-secret").await,
    );
    mac.link(&linked, None, Some(deleted)).await;
    mac.link(&other, None, Some(kept)).await;
    mac.link(&prompted, None, Some(asking)).await;
    mac.first_upload(&server).await;
    let pc = Mac::open_as(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5", Keeper::Core).await;
    pc.approved_by(&mac, &server).await;
    pc.pass().await;
    let landed = (
        pc.profile_secret(deleted, "password"),
        pc.vault_password(&prompted).await,
    );

    mac.change_credential_profiles(vec![
        tablepro_storage::LibraryChange::CredentialProfileGone(deleted),
        tablepro_storage::LibraryChange::CredentialProfileGone(asking),
    ])
    .await;
    mac.pass().await;
    pc.pass().await;
    pc.until_profile_secrets_gone(deleted).await;
    pc.until_unlinked(&prompted).await;
    let handed = pc.connection(&linked).await;
    let untouched = pc.connection(&other).await;

    assert_eq!(
        landed,
        (Some("writer-secret".to_owned()), Some("old-secret".to_owned()))
    );
    assert_eq!(handed.details.credential_profile_id, None);
    assert_eq!(handed.connection.username, "app_reader");
    assert_eq!(pc.vault_password(&linked).await.as_deref(), Some("writer-secret"));
    assert_eq!(pc.vault_password(&prompted).await, None, "the connect asks");
    assert_eq!(untouched.details.credential_profile_id, Some(kept.to_string()));
    assert_eq!(pc.profile_secret(kept, "password").as_deref(), Some("reader-secret"));
    assert_eq!(pc.vault_password(&other).await.as_deref(), Some("swordfish"));
}

impl Mac {
    async fn delete(&self, connection: &str) {
        self.core
            .library()
            .unwrap()
            .delete(connection.to_owned())
            .await
            .unwrap();
    }

    async fn until_password_gone(&self, connection: &str) -> Option<String> {
        for _ in 0..200 {
            self.vault_password(connection).await.as_ref()?;
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        self.vault_password(connection).await
    }
}

// With passwords off sync no envelope's deletion takes the password, so the connection's own does.
#[tokio::test]
async fn a_connection_another_device_deleted_takes_this_device_s_own_password_along() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });
    let mac = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let deleted = mac.save("prod", "db.internal", "hunter2").await;
    let kept = mac.save("staging", "staging.internal", "swordfish").await;
    mac.first_upload(&server).await;
    let pc = Mac::open_as(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5", Keeper::Core).await;
    pc.approved_by(&mac, &server).await;
    pc.pass().await;
    pc.save_password(&deleted, "typed-here").await;
    pc.save_password(&kept, "typed-here-too").await;

    mac.delete(&deleted).await;
    mac.pass().await;
    pc.pass().await;
    let library = pc.core.library().unwrap();
    let contents = library.library_contents().await.unwrap();

    assert_eq!(
        contents
            .connections
            .iter()
            .map(|record| &record.connection.id)
            .collect::<Vec<_>>(),
        [&kept.to_lowercase()]
    );
    assert_eq!(contents.deleted_elsewhere, [deleted.to_lowercase()]);
    assert_eq!(pc.until_password_gone(&deleted).await, None);
    assert_eq!(pc.vault_password(&kept).await.as_deref(), Some("typed-here-too"));
}

// The Mac's file carries a tag, so its passwords go only once the app checked the file that names them.
#[tokio::test]
async fn a_host_that_vouches_for_the_file_keeps_the_password_until_it_did() {
    let tasks = runtime::tasks().unwrap();
    let server = server_now();
    let account = AccountId(Uuid::new_v4());
    server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });
    let mac = Mac::open(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww4").await;
    let deleted = mac.save("prod", "db.internal", "hunter2").await;
    mac.first_upload(&server).await;
    let other = Mac::open_as(&tasks, &server, account, "dev_01k8d6wpggfd68tbhz818p4ww5", Keeper::Core).await;
    other
        .core
        .report_library_writes(SecretString::from("the host's key"))
        .unwrap();
    other.approved_by(&mac, &server).await;
    other.pass().await;
    other.save_password(&deleted, "typed-here").await;
    let library = other.core.library().unwrap();
    let before = library.library_contents().await.unwrap().digest;

    mac.delete(&deleted).await;
    mac.pass().await;
    other.pass().await;
    let named = library.library_contents().await.unwrap();
    let unvouched = library
        .forget_deleted_elsewhere(named.deleted_elsewhere.clone(), before)
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let kept = other.vault_password(&deleted).await;
    library
        .forget_deleted_elsewhere(named.deleted_elsewhere.clone(), named.digest)
        .await
        .unwrap();

    assert_eq!(named.deleted_elsewhere, [deleted.to_lowercase()]);
    assert!(unvouched.is_err());
    assert_eq!(kept.as_deref(), Some("typed-here"));
    assert_eq!(other.vault_password(&deleted).await, None);
    assert!(library.library_contents().await.unwrap().deleted_elsewhere.is_empty());
}
