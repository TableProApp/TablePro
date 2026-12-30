// One computer of one person as the app wires it, over the real server: its account, its state file and Team Library
// store on disk, the key flows and the engine. No scheduler runs, so a test says when a pass does.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tablepro_account::{Account, StepUpChallenge};
use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::encoding::{AccountId, Origin, Version};
use tablepro_keys::keys::AccountKeys;
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::recovery::RecoveryKey;
use tablepro_storage::{StoragePaths, TeamLibraryOwner, TeamLibraryStore};
use tablepro_sync::adapters::team_library::{TeamEnvelopeAdapter, TeamLibraryAdapter};
use tablepro_sync::api::adapter::RecordAdapter;
use tablepro_sync::api::control::{PassReason, SyncCategories, SyncControl};
use tablepro_sync::api::device_store::HostDeviceStore;
use tablepro_sync::api::error::{StateError, SyncError};
use tablepro_sync::api::ids::DeviceRowId;
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, FinishOutcome, GenesisOutcome, KeyFlows, KeyHooks, KeyState,
    RecoveryKeyDraft, SessionPhase, TypedBack,
};
use tablepro_sync::api::state::{StateFiles, StateIdentity, StateStore};
use tablepro_sync::api::team_library::{SignInGuard, TeamLibraryPolicy};
use tablepro_sync::api::transport::{ServiceTransport, TransportError};
use tablepro_sync::engine::{Adapters, EngineHooks, Journal, QueryCarrier, StopSignal, SystemClock, Wake};
use tablepro_sync::http::HttpTransport;
use tablepro_sync::keys::{KeyService, KeyServiceParts, open_service_state};
use tablepro_sync::service::{PassReport, ServiceMode, ServiceParts, ServiceSync};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::FakeDeviceStore;

use crate::old_app::{THIS_BUILD, ask};
use crate::stack::stored_of;
use crate::way_in::{Browser, Machine, MemoryKeyring, Stack, User, in_the_browser, sign_in};
use crate::wire::Wire;

pub struct Computer {
    pub user: Arc<User>,
    pub browser: Arc<Browser>,
    machine: Machine,
    account: Account,
    keyring: Arc<MemoryKeyring>,
    // Stands in for the Keychain, Credential Manager or Secret Service, and outlives a restart as they do.
    device_store: Arc<FakeDeviceStore>,
    files: SqliteStateFiles,
    engine: Option<Engine>,
    // What the person wrote down.
    recovery_key: Mutex<Option<SecretString>>,
    // The account's newest keys this computer had, which a thief of it has too.
    account_keys: Mutex<Option<(Version, AccountKeys)>>,
}

struct Engine {
    origin: Origin,
    keys: Arc<KeyService>,
    sync: ServiceSync,
    wire: Arc<Wire>,
    account: AccountId,
    row: DeviceRowId,
}

// A sign-in that never ends.
struct Held;

impl SignInGuard for Held {
    fn holds(&self) -> bool {
        true
    }
}

fn locked<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

fn typed_back(draft: &RecoveryKeyDraft) -> TypedBack {
    let groups: Vec<&str> = draft.text.expose_secret().split('-').collect();
    TypedBack {
        groups: draft
            .check
            .map(|index| SecretString::from(groups[usize::from(index)].to_lowercase())),
    }
}

impl Computer {
    // Signed in through the portal. `open` starts its sync, once the person has a team.
    pub async fn signed_in(stack: &Stack, user: &Arc<User>, label: &str) -> Self {
        let machine = Machine::new(label);
        let keyring = Arc::new(MemoryKeyring::default());
        let browser = Browser::new(user, &machine, false);
        let account = machine.account(stack, keyring.clone(), browser.clone());
        sign_in(&account, &browser).await.expect("signed in");
        let device_store = Arc::new(FakeDeviceStore::new());
        let files = SqliteStateFiles::at(
            machine.dir.path().join("sync"),
            Arc::clone(&device_store) as Arc<dyn HostDeviceStore>,
        );
        Self {
            user: Arc::clone(user),
            browser,
            machine,
            account,
            keyring,
            device_store,
            files,
            engine: None,
            recovery_key: Mutex::new(None),
            account_keys: Mutex::new(None),
        }
    }

    pub async fn open(&mut self) {
        let http = HttpTransport::open(Arc::new(self.account.clone()), self.account.http_client())
            .await
            .expect("a registered device");
        let binding = http.binding().clone();
        let wire = Arc::new(Wire::new(http));
        let transport = Arc::clone(&wire) as Arc<dyn ServiceTransport>;
        let state = self
            .state(
                StateIdentity::Service {
                    origin: binding.origin.clone(),
                    sign_in: binding.sign_in.clone(),
                    account: binding.account,
                    device_row: binding.device_row.clone(),
                },
                &transport,
            )
            .await;
        let store = TeamLibraryStore::new(
            &StoragePaths::under(self.machine.dir.path(), "tablepro", "app.tablepro.TablePro"),
            TeamLibraryOwner {
                origin: binding.origin.as_str().to_owned(),
                account_id: binding.account.to_wire(),
            },
        );
        let wake = Wake::new();
        let hooks = Arc::new(EngineHooks::new(wake.clone(), None));
        let keys = Arc::new(KeyService::new(KeyServiceParts {
            origin: binding.origin.clone(),
            account: binding.account,
            device_row: binding.device_row.clone(),
            state: Arc::clone(&state),
            device_store: Arc::clone(&self.device_store) as Arc<dyn HostDeviceStore>,
            transport: Arc::clone(&transport),
            hooks: Arc::clone(&hooks) as Arc<dyn KeyHooks>,
            clock: Arc::new(tablepro_sync::keys::SystemClock),
        }));
        let mut adapters: Vec<Arc<dyn RecordAdapter>> = TeamLibraryAdapter::all(&store);
        adapters.push(Arc::new(TeamEnvelopeAdapter::new(&store)));
        let sync = ServiceSync::new(ServiceParts {
            transport,
            state,
            adapters: Adapters::new(adapters),
            keys: Arc::clone(&keys) as Arc<dyn KeyFlows>,
            hooks,
            clock: Arc::new(SystemClock),
            stop: StopSignal::new(),
            journal: Journal::new(wake),
            events: None,
            categories: SyncCategories {
                off: Vec::new(),
                passwords: true,
            },
            mode: ServiceMode::TeamsOnly,
            follows: None,
            carrier: QueryCarrier::this_computer(false),
        });
        sync.read_last_synced().await;
        sync.attach_team_library(store, Arc::new(Held), TeamLibraryPolicy::none())
            .await
            .expect("Team Library attached");
        self.engine = Some(Engine {
            origin: binding.origin,
            keys,
            sync,
            wire,
            account: binding.account,
            row: binding.device_row,
        });
    }

    // The engine that went may still land its last write, and holds the file until then.
    async fn state(&self, identity: StateIdentity, transport: &Arc<dyn ServiceTransport>) -> Arc<dyn StateStore> {
        let device_store = Arc::clone(&self.device_store) as Arc<dyn HostDeviceStore>;
        for _ in 0..50 {
            match open_service_state(&self.files, identity.clone(), &device_store, transport).await {
                Err(SyncError::State(StateError::Busy)) => tokio::time::sleep(Duration::from_millis(100)).await,
                opened => return opened.expect("the state file"),
            }
        }
        panic!("something still holds the state file of the engine that went");
    }

    // The app is gone at once, with whatever it was doing, and starts again from what it left on disk.
    pub async fn crash_and_start(&mut self, stack: &Stack) {
        self.engine = None;
        self.files.settled().await;
        self.account = self
            .machine
            .account(stack, self.keyring.clone(), Arc::clone(&self.browser));
        self.account.restore().await;
        self.open().await;
    }

    // The server knows this sign-in no more, and the person signs in again on the same computer.
    pub async fn sign_in_again(&mut self) {
        assert!(matches!(
            self.try_pass().await,
            Err(SyncError::Transport(TransportError::SignedOut))
        ));
        self.engine = None;
        self.files.settled().await;
        sign_in(&self.account, &self.browser).await.expect("signed in again");
        self.open().await;
    }

    // Sign Out and a sign-in after it, as the Mac app does them: the keys go first.
    pub async fn sign_out_and_in(&mut self) {
        self.keys().sign_out().await.expect("signed out of the keys");
        self.engine = None;
        self.files.settled().await;
        self.account.sign_out().await.expect("signed out");
        sign_in(&self.account, &self.browser).await.expect("signed in again");
        self.open().await;
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().expect("the computer syncs")
    }

    pub fn sync(&self) -> &ServiceSync {
        &self.engine().sync
    }

    pub fn keys(&self) -> &KeyService {
        &self.engine().keys
    }

    pub fn wire(&self) -> &Wire {
        &self.engine().wire
    }

    pub fn account_id(&self) -> AccountId {
        self.engine().account
    }

    pub fn origin(&self) -> &Origin {
        &self.engine().origin
    }

    pub fn row(&self) -> &DeviceRowId {
        &self.engine().row
    }

    pub async fn try_pass(&self) -> Result<PassReport, SyncError> {
        self.sync().run_pass(PassReason::Person).await
    }

    pub async fn pass(&self) {
        if let Err(error) = self.try_pass().await {
            panic!("{}'s pass failed: {error:?}", self.user.email);
        }
    }

    // What a teammate changed of a connection waits for this person, who takes all of it.
    pub async fn approve_all(&self) {
        for approval in self.sync().approvals().await.expect("the approvals") {
            self.sync()
                .decide_record_approval(approval.key, approval.digest, true)
                .await
                .expect("an approval taken");
        }
    }

    // The account's first keys.
    pub async fn set_up_keys(&self) {
        self.pass().await;
        assert_eq!(self.keys().key_state().await.expect("a key state"), KeyState::NoKeys);
        let draft = self.keys().begin_genesis().await.expect("a recovery key");
        let made = self
            .keys()
            .finish_genesis(draft.draft, typed_back(&draft))
            .await
            .expect("the account's keys");
        assert_eq!(made, GenesisOutcome::Created);
        self.pass().await;
        assert!(self.is_approved().await, "the server did not approve the first device");
        self.wrote_down(draft.text).await;
    }

    async fn wrote_down(&self, recovery_key: SecretString) {
        *locked(&self.recovery_key) = Some(recovery_key);
        self.note_account_keys().await;
    }

    fn recovery_key(&self) -> SecretString {
        locked(&self.recovery_key).clone().expect("a recovery key")
    }

    // Read from the server's recovery blob, as anyone with the recovery key reads them.
    pub async fn note_account_keys(&self) {
        let state = self.keys().key_state().await.expect("a key state");
        let KeyState::Approved { av, .. } = state else {
            panic!("{} has no keys to read: {state:?}", self.user.email);
        };
        let account = self.account_id();
        let blob = stored_of(&self.user)
            .await
            .iter()
            .filter(|record| record.kind == "key.recovery")
            .map(|record| {
                let fields = record.fields.to_string();
                KeyObject::parse(&record.kind, &record.record_id, fields.as_bytes()).expect("a key object")
            })
            .find_map(|object| match object.body {
                KeyBody::Recovery(blob) if object.id == (KeyRecordId::Recovery { account, av }) => Some(blob),
                _ => None,
            })
            .expect("the recovery blob of the account's keys");
        let keys = RecoveryKey::parse(self.recovery_key().expose_secret())
            .and_then(|key| key.open_blob(self.origin(), account, av, &blob))
            .expect("the account's keys");
        *locked(&self.account_keys) = Some((av, keys));
    }

    pub fn noted_account_keys(&self) -> (Version, AccountKeys) {
        locked(&self.account_keys).clone().expect("keys noted")
    }

    // With the recovery key of the computer that is gone.
    pub async fn recover(&self, lost: &Self) {
        self.pass().await;
        let before = self.keys().key_state().await.expect("a key state");
        assert!(matches!(before, KeyState::NeedsApproval { .. }), "{before:?}");
        self.try_recover(lost).await.expect("recovered");
        assert!(self.is_approved().await);
        self.wrote_down(lost.recovery_key()).await;
    }

    pub async fn try_recover(&self, lost: &Self) -> Result<(), SyncError> {
        self.stepping_up(async || self.keys().recover(lost.recovery_key()).await)
            .await
            .map(|_| ())
    }

    // Replace Recovery Key, which keeps the person's `kept` computers and no other.
    pub async fn replaces_recovery_key(&self, kept: &[&Self]) {
        let mut devices = Vec::new();
        for computer in kept {
            let state = computer.keys().key_state().await.expect("a key state");
            let KeyState::Approved { key_device, .. } = state else {
                panic!("a computer to keep has no keys: {state:?}");
            };
            devices.push(key_device);
        }
        let draft = self
            .stepping_up(async || self.keys().begin_replace(self.recovery_key()).await)
            .await
            .expect("a new recovery key");
        let recovery = &draft.recovery;
        let done = self
            .stepping_up(async || {
                self.keys()
                    .finish_replace(recovery.draft, typed_back(recovery), devices.clone())
                    .await
            })
            .await
            .expect("the recovery key replaced");
        assert_eq!(done, FinishOutcome::Applied);
        self.pass().await;
        self.wrote_down(recovery.text.clone()).await;
        for computer in kept {
            *locked(&computer.recovery_key) = Some(recovery.text.clone());
        }
    }

    // From another computer of the same person, who compares the words on both.
    pub async fn approved_by(&self, approver: &Self) {
        self.pass().await;
        let request = self.keys().request_approval().await.expect("a request");
        approver.pass().await;
        approver
            .keys()
            .choose_request(request)
            .await
            .expect("the request taken");
        self.pass().await;
        self.keys().approval_session(request).await.expect("the session");
        approver.pass().await;
        let mut words = Vec::new();
        for computer in [approver, self] {
            computer.pass().await;
            let session = computer.keys().approval_session(request).await.expect("the session");
            let SessionPhase::Compare { words: shown } = session.phase else {
                panic!("no words to compare: {session:?}");
            };
            words.push(shown);
        }
        assert_eq!(words[0], words[1]);
        approver.keys().confirm_session(request).await.expect("confirmed");
        self.keys().confirm_session(request).await.expect("confirmed");
        for computer in [self, approver, self, approver] {
            computer.pass().await;
        }
        assert!(self.is_approved().await);
        self.wrote_down(approver.recovery_key()).await;
    }

    // As this build asks the server, whatever its sync thinks the answer is.
    pub async fn get(&self, path: &str) -> (u16, serde_json::Value) {
        ask(&self.account, THIS_BUILD, reqwest::Method::GET, path, None).await
    }

    pub async fn is_approved(&self) -> bool {
        matches!(self.keys().key_state().await, Ok(KeyState::Approved { .. }))
    }

    // As the app does: the call, the portal's page when the server wants the person again, and the call once more.
    pub async fn stepping_up<T>(&self, call: impl AsyncFn() -> Result<T, SyncError>) -> Result<T, SyncError> {
        let asked = match call().await {
            Err(SyncError::Transport(TransportError::StepUpRequired(asked))) => asked,
            answered => return answered,
        };
        let challenge = StepUpChallenge {
            acr_values: asked.acr_values,
            max_age_secs: Some(asked.max_age_secs),
        };
        in_the_browser(&self.browser, self.account.step_up(&challenge, std::future::pending()))
            .await
            .expect("stepped up");
        call().await
    }
}
