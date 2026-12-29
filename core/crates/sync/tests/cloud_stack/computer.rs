// One computer of one person as the app wires it, over the real server: its account, its state file and Team Library
// store on disk, the key flows and the engine. No scheduler runs, so a test says when a pass does.

use std::sync::Arc;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tablepro_account::{Account, StepUpChallenge};
use tablepro_keys::encoding::AccountId;
use tablepro_storage::{StoragePaths, TeamLibraryOwner, TeamLibraryStore};
use tablepro_sync::adapters::team_library::{TeamEnvelopeAdapter, TeamLibraryAdapter};
use tablepro_sync::api::adapter::RecordAdapter;
use tablepro_sync::api::control::{PassReason, SyncCategories, SyncControl};
use tablepro_sync::api::device_store::HostDeviceStore;
use tablepro_sync::api::error::{StateError, SyncError};
use tablepro_sync::api::ids::DeviceRowId;
use tablepro_sync::api::key_flows::{
    AccountFlows, DeviceFlows, GenesisOutcome, KeyFlows, KeyHooks, KeyState, RecoveryKeyDraft, TypedBack,
};
use tablepro_sync::api::state::{StateFiles, StateIdentity, StateStore};
use tablepro_sync::api::team_library::{SignInGuard, TeamLibraryPolicy};
use tablepro_sync::api::transport::{ServiceTransport, TransportError};
use tablepro_sync::engine::{Adapters, EngineHooks, Journal, StopSignal, SystemClock, Wake};
use tablepro_sync::http::HttpTransport;
use tablepro_sync::keys::{KeyService, KeyServiceParts, open_service_state};
use tablepro_sync::service::{PassReport, ServiceMode, ServiceParts, ServiceSync};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::FakeDeviceStore;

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
}

struct Engine {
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
        });
        sync.read_last_synced().await;
        sync.attach_team_library(store, Arc::new(Held), TeamLibraryPolicy::none())
            .await
            .expect("Team Library attached");
        self.engine = Some(Engine {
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

    // The account's first keys. Answers the recovery key the person writes down.
    pub async fn set_up_keys(&self) -> SecretString {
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
        draft.text
    }

    pub async fn recover(&self, recovery_key: SecretString) {
        self.pass().await;
        let before = self.keys().key_state().await.expect("a key state");
        assert!(matches!(before, KeyState::NeedsApproval { .. }), "{before:?}");
        self.stepping_up(async || self.keys().recover(recovery_key.clone()).await)
            .await
            .expect("recovered");
        assert!(self.is_approved().await);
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
