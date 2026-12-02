// One device as the app wires it: its state file, device store, the key flows and the engine over one set of hooks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use secrecy::SecretString;
use tokio::sync::Notify;

use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_storage::{StoragePaths, TeamLibraryOwner, TeamLibraryStore};
use tablepro_sync::adapters::team_library::{TeamEnvelopeAdapter, TeamLibraryAdapter};
use tablepro_sync::api::adapter::RecordAdapter;
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::ids::{DeviceRowId, ScopeName};
use tablepro_sync::api::key_flows::{AccountFlows, KeyFlows, KeyHooks, KeyState};
use tablepro_sync::api::scopes::ScopesAnswer;
use tablepro_sync::api::state::{Row, RowKey, ScopeRow, StateFiles, StateIdentity, StateStore};
use tablepro_sync::api::team_library::{SignInGuard, TeamLibraryPolicy};
use tablepro_sync::api::transport::{
    ClearedKeyDevice, DpopKey, Proof, PullRequest, PulledPage, PushAnswer, PushBatch, RowKeyDevice, ServiceTransport,
    Transport, TransportError,
};
use tablepro_sync::engine::{Adapters, EngineHooks, Journal, StopSignal, SystemClock, Wake};
use tablepro_sync::keys::{Clock, KeyService, KeyServiceParts};
use tablepro_sync::service::{PassReport, ServiceMode, ServiceParts, ServiceSync};
use tablepro_sync_testing::{FakeClient, FakeDeviceStore, FakeServer, MemoryStateFiles};

use super::harness::{origin, typed_back};

// The server's clock, which the fake moves on.
struct ServerClock(Arc<FakeServer>);

impl Clock for ServerClock {
    fn now_us(&self) -> i64 {
        self.0.now_us()
    }
}

// The device's client, which can hold its next push until the test lets it go, as when another device writes between
// this one's pull and its push.
pub struct Wire {
    client: FakeClient,
    held: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
}

impl Wire {
    fn new(client: FakeClient) -> Self {
        Self {
            client,
            held: Mutex::new(None),
        }
    }

    // The first notify says the push was reached; the push goes once the second is notified.
    pub fn hold_next_push(&self) -> (Arc<Notify>, Arc<Notify>) {
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.held.lock().unwrap() = Some((Arc::clone(&reached), Arc::clone(&release)));
        (reached, release)
    }
}

#[async_trait]
impl Transport for Wire {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        self.client.pull(request).await
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        let held = self.held.lock().unwrap().take();
        if let Some((reached, release)) = held {
            reached.notify_one();
            release.notified().await;
        }
        self.client.push(batch).await
    }
}

#[async_trait]
impl ServiceTransport for Wire {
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
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        self.client.remove_device_row(device, expected, proof).await
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        self.client.rows_with_key_devices().await
    }
}

pub struct Device {
    pub keys: Arc<KeyService>,
    pub sync: ServiceSync,
    pub state: Arc<dyn StateStore>,
    pub server: Arc<FakeServer>,
    pub wire: Arc<Wire>,
    pub row: DeviceRowId,
    // The Team Library store, when the device runs Team Library.
    pub store: Option<TeamLibraryStore>,
    // Whether the managed policy allows this device's server, as Team Library reads it, and the gate a change of it
    // waits at.
    pub policy_allows: Arc<AtomicBool>,
    pub policy_gate: Arc<tablepro_account::PolicyGate>,
    account: AccountId,
    mode: ServiceMode,
    device_store: Arc<FakeDeviceStore>,
}

// What a restart keeps: the state file, the device store and the device's client.
struct Kept {
    state: Arc<dyn StateStore>,
    device_store: Arc<FakeDeviceStore>,
    wire: Arc<Wire>,
}

// A sign-in that never ends.
struct Held;

impl SignInGuard for Held {
    fn holds(&self) -> bool {
        true
    }
}

impl Device {
    pub async fn new(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Self {
        Self::build(server, account, row, None, ServiceMode::Personal, None).await
    }

    // A device whose personal provider is iCloud or Off, as a Mac on iCloud runs TablePro Sync for teams and keys.
    pub async fn teams_only(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Self {
        Self::build(server, account, row, None, ServiceMode::TeamsOnly, None).await
    }

    // A device with Team Library attached over its store under `dir`, as the apps open it.
    pub async fn with_team_library(
        server: &Arc<FakeServer>,
        account: AccountId,
        row: &str,
        dir: &std::path::Path,
    ) -> Self {
        let paths = StoragePaths::under(&dir.join(row), "tablepro", "app.tablepro.TablePro");
        let store = TeamLibraryStore::new(
            &paths,
            TeamLibraryOwner {
                origin: origin().as_str().to_owned(),
                account_id: account.to_wire(),
            },
        );
        let device = Self::build(server, account, row, Some(store.clone()), ServiceMode::Personal, None).await;
        device
            .sync
            .attach_team_library(store, Arc::new(Held), device.policy())
            .await
            .unwrap();
        device
    }

    fn policy(&self) -> TeamLibraryPolicy {
        let allows = Arc::clone(&self.policy_allows);
        TeamLibraryPolicy {
            gate: Arc::clone(&self.policy_gate),
            allowed: Arc::new(move || allows.load(Ordering::SeqCst)),
        }
    }

    async fn build(
        server: &Arc<FakeServer>,
        account: AccountId,
        row: &str,
        store: Option<TeamLibraryStore>,
        mode: ServiceMode,
        kept: Option<Kept>,
    ) -> Self {
        let row = DeviceRowId(row.to_owned());
        let (state, device_store, transport) = match kept {
            Some(kept) => (kept.state, kept.device_store, kept.wire),
            None => (
                MemoryStateFiles::new()
                    .open(StateIdentity::Service {
                        origin: origin(),
                        sign_in: "sign-in".to_owned(),
                        account,
                        device_row: row.clone(),
                    })
                    .await
                    .unwrap(),
                Arc::new(FakeDeviceStore::new()),
                Arc::new(Wire::new(server.client(account, row.clone()))),
            ),
        };
        let wake = Wake::new();
        let hooks = Arc::new(EngineHooks::new(wake.clone(), None));
        let keys = Arc::new(KeyService::new(KeyServiceParts {
            origin: origin(),
            account,
            device_row: row.clone(),
            state: Arc::clone(&state),
            device_store: Arc::clone(&device_store) as _,
            transport: Arc::clone(&transport) as Arc<dyn ServiceTransport>,
            hooks: Arc::clone(&hooks) as Arc<dyn KeyHooks>,
            clock: Arc::new(ServerClock(Arc::clone(server))),
        }));
        let mut adapters = Vec::new();
        if let Some(store) = &store {
            adapters.extend(TeamLibraryAdapter::all(store));
            adapters.push(Arc::new(TeamEnvelopeAdapter::new(store)) as Arc<dyn RecordAdapter>);
        }
        let sync = ServiceSync::new(ServiceParts {
            transport: Arc::clone(&transport) as Arc<dyn ServiceTransport>,
            state: Arc::clone(&state),
            adapters: Adapters::new(adapters),
            keys: Arc::clone(&keys) as Arc<dyn KeyFlows>,
            hooks: Arc::clone(&hooks),
            clock: Arc::new(SystemClock),
            stop: StopSignal::new(),
            journal: Journal::new(wake),
            events: None,
            categories: tablepro_sync::api::control::SyncCategories {
                off: Vec::new(),
                passwords: true,
            },
            mode,
            follows: None,
        });
        Self {
            keys,
            sync,
            state,
            server: Arc::clone(server),
            wire: transport,
            row,
            store,
            policy_allows: Arc::new(AtomicBool::new(true)),
            policy_gate: Arc::default(),
            account,
            mode,
            device_store,
        }
    }

    // The app quit and started again: the state file and the device store stay, and what the flows held in memory goes.
    pub async fn restarted(self) -> Self {
        let Self {
            keys,
            sync,
            state,
            server,
            wire,
            row,
            store,
            policy_allows,
            policy_gate,
            account,
            mode,
            device_store,
        } = self;
        drop(sync);
        drop(keys);
        let kept = Kept {
            state,
            device_store,
            wire,
        };
        let mut device = Self::build(&server, account, &row.0, store.clone(), mode, Some(kept)).await;
        device.policy_allows = policy_allows;
        device.policy_gate = policy_gate;
        if let Some(store) = store {
            device
                .sync
                .attach_team_library(store, Arc::new(Held), device.policy())
                .await
                .unwrap();
        }
        device
    }

    pub async fn pass(&self) -> PassReport {
        self.sync.run_pass(PassReason::Person).await.unwrap()
    }

    pub async fn try_pass(&self) -> Result<PassReport, tablepro_sync::api::error::SyncError> {
        self.sync.run_pass(PassReason::Person).await
    }

    // Genesis as the person runs it after a first pass, then the approval the server records for the row. Returns R.
    pub async fn genesis(&self) -> SecretString {
        self.pass().await;
        let draft = self.keys.begin_genesis().await.unwrap();
        self.keys.finish_genesis(draft.draft, typed_back(&draft)).await.unwrap();
        self.approve().await;
        draft.text
    }

    // Replace Recovery Key, keeping no other device.
    pub async fn replace(&self, recovery_key: SecretString) -> SecretString {
        let draft = self.keys.begin_replace(recovery_key).await.unwrap();
        self.keys
            .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
            .await
            .unwrap();
        draft.recovery.text
    }

    pub async fn approve(&self) {
        let device = self.keys.device_keys().await.unwrap().current.unwrap();
        self.server.approve(&self.row, device.dsk.public().unwrap().0);
    }

    pub async fn key_state(&self) -> KeyState {
        self.keys.key_state().await.unwrap()
    }

    pub async fn scope(&self, scope: ScopeName) -> ScopeRow {
        let row = self
            .state
            .begin()
            .await
            .unwrap()
            .get(&RowKey::Scope(scope))
            .await
            .unwrap();
        row.and_then(|row| match row {
            Row::Scope(row) => Some(row),
            _ => None,
        })
        .unwrap()
    }
}
