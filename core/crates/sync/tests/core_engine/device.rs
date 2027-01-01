// One device as the app wires it: its state file, device store, the key flows and the engine over one set of hooks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use secrecy::{ExposeSecret, SecretString};
use tokio::sync::Notify;

use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::{StoragePaths, TeamLibraryOwner, TeamLibraryStore};
use tablepro_sync::adapters::envelopes::EnvelopeAdapter;
use tablepro_sync::adapters::team_library::{TeamEnvelopeAdapter, TeamLibraryAdapter};
use tablepro_sync::api::adapter::{LocalChange, LocalRecords, PulledWriter, RecordAdapter, StoreStamp};
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::device_store::HostDeviceStore;
use tablepro_sync::api::error::AdapterError;
use tablepro_sync::api::history::KeptCopy;
use tablepro_sync::api::ids::{DeviceRowId, IdempotencyKey, KindName, ScopeName};
use tablepro_sync::api::key_flows::{AccountFlows, KeyFlows, KeyHooks, KeyState, VaultMaker};
use tablepro_sync::api::scopes::{Role, ScopesAnswer};
use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};
use tablepro_sync::api::state::{Row, RowKey, RowRange, ScopeRow, StateFiles, StateIdentity, StateStore, Table};
use tablepro_sync::api::team_library::{SignInGuard, TeamLibraryPolicy};
use tablepro_sync::api::transport::{
    ChangeOp, ChangeOutcome, ClearedKeyDevice, DpopKey, LibraryReadiness, LibrarySeal, Proof, PullRequest, PulledPage,
    PushAnswer, PushBatch, RejectedCode, RowKeyDevice, ServiceTransport, Transport, TransportError,
};
use tablepro_sync::api::vaults::{self, TeamVaults};
use tablepro_sync::engine::{Adapters, EngineHooks, Journal, StopSignal, SystemClock, Wake};
use tablepro_sync::keys::{Clock, KeyService, KeyServiceParts, open_service_state};
use tablepro_sync::service::{PassReport, ServiceMode, ServiceParts, ServiceSync};
use tablepro_sync::state::SqliteStateFiles;
use tablepro_sync_testing::{FakeClient, FakeDeviceStore, FakeServer, MemoryStateFiles};

use super::crash::Killable;
use super::harness::{origin, typed_back};
use super::stores::{MemoryAdapter, StoreFile};

// The server's clock, which the fake moves on.
struct ServerClock(Arc<FakeServer>);

impl Clock for ServerClock {
    fn now_us(&self) -> i64 {
        self.0.now_us()
    }
}

// The device's client, which can hold its next push until the test lets it go, as when another device writes between
// this one's pull and its push, or lose it to the network. It keeps the calls it sent, in order.
pub struct Wire {
    client: FakeClient,
    held: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
    held_deletion: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
    cut: AtomicBool,
    offline: AtomicBool,
    untagged: AtomicBool,
    unanswered: AtomicBool,
    after_page: Mutex<Option<AfterPage>>,
    marker_refused: AtomicBool,
    items_refused: Mutex<Option<RejectedCode>>,
    envelopes_refused: Mutex<Option<RejectedCode>>,
    envelopes_sent: AtomicUsize,
    vaults_unanswered: AtomicBool,
    next_vaults_unanswered: AtomicBool,
    vault_made_unheard: AtomicBool,
    vault_refused: Mutex<Option<TransportError>>,
    removal_unheard: AtomicBool,
    calls: Mutex<Vec<Call>>,
}

// What happens once the next personal page is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterPage {
    NewEpoch,
    LinkDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Scopes,
    Pull(ScopeName),
    Push(ScopeName),
    ReportStopped(TeamId),
    WithdrawStopped(TeamId),
    VaultMakers(TeamId),
    RevokeKeyDevice,
    RemoveDeviceRow,
    RowsWithKeyDevices,
    Library(TeamId),
    SealLibrary(TeamId),
}

impl Wire {
    fn new(client: FakeClient) -> Self {
        Self {
            client,
            held: Mutex::new(None),
            held_deletion: Mutex::new(None),
            cut: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            untagged: AtomicBool::new(false),
            unanswered: AtomicBool::new(false),
            after_page: Mutex::new(None),
            marker_refused: AtomicBool::new(false),
            items_refused: Mutex::new(None),
            envelopes_refused: Mutex::new(None),
            envelopes_sent: AtomicUsize::new(0),
            vaults_unanswered: AtomicBool::new(false),
            next_vaults_unanswered: AtomicBool::new(false),
            vault_made_unheard: AtomicBool::new(false),
            vault_refused: Mutex::new(None),
            removal_unheard: AtomicBool::new(false),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn sent(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    // The first notify says the push was reached; the push goes once the second is notified.
    pub fn hold_next_push(&self) -> (Arc<Notify>, Arc<Notify>) {
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.held.lock().unwrap() = Some((Arc::clone(&reached), Arc::clone(&release)));
        (reached, release)
    }

    // As `hold_next_push`, for the push that deletes a password. While it is held a test can still cut it or lose its
    // answer.
    pub fn hold_next_password_deletion(&self) -> (Arc<Notify>, Arc<Notify>) {
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.held_deletion.lock().unwrap() = Some((Arc::clone(&reached), Arc::clone(&release)));
        (reached, release)
    }

    // No scopes read, pull or push reaches the server.
    pub fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::SeqCst);
    }

    fn link(&self) -> Result<(), TransportError> {
        if self.offline.load(Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the link is down".to_owned(),
            });
        }
        Ok(())
    }

    pub fn after_next_page(&self, then: AfterPage) {
        *self.after_page.lock().unwrap() = Some(then);
    }

    // The next push never reaches the server.
    pub fn cut_next_push(&self) {
        self.cut.store(true, Ordering::SeqCst);
    }

    // The next push applies, and its answer is lost.
    pub fn lose_next_answer(&self) {
        self.unanswered.store(true, Ordering::SeqCst);
    }

    // Every team marker sent from now on is refused and never lands, while the rest of its push does.
    pub fn refuse_markers(&self) {
        self.marker_refused.store(true, Ordering::SeqCst);
    }

    // Every item is refused with `code` and never lands, until it is None again. Envelopes land.
    pub fn refuse_items(&self, code: Option<RejectedCode>) {
        *self.items_refused.lock().unwrap() = code;
    }

    // Every list of a team's vaults fails to load, until it is false again.
    pub fn fail_vault_lists(&self, fail: bool) {
        self.vaults_unanswered.store(fail, Ordering::SeqCst);
    }

    pub fn fail_next_vault_list(&self) {
        self.next_vaults_unanswered.store(true, Ordering::SeqCst);
    }

    // The next vault is made, and its answer lost.
    pub fn lose_next_vault_made(&self) {
        self.vault_made_unheard.store(true, Ordering::SeqCst);
    }

    // The next vault asked for is refused, and none is made.
    pub fn refuse_next_vault(&self, error: TransportError) {
        *self.vault_refused.lock().unwrap() = Some(error);
    }

    // The next person taken out of a vault is out, and the answer lost.
    pub fn lose_next_removal(&self) {
        self.removal_unheard.store(true, Ordering::SeqCst);
    }

    // Saved passwords, and their removals, in every push so far.
    pub fn envelopes_sent(&self) -> usize {
        self.envelopes_sent.load(Ordering::SeqCst)
    }

    // The same of every envelope. Items land.
    pub fn refuse_envelopes(&self, code: Option<RejectedCode>) {
        *self.envelopes_refused.lock().unwrap() = code;
    }

    // The next push's answer names no change tag for the writes it applied.
    pub fn untag_next_answer(&self) {
        self.untagged.store(true, Ordering::SeqCst);
    }
}

// Where the device's store stops answering: the write of one record lands, and the pass never hears of it, as when the
// app dies there.
#[derive(Default)]
pub struct Cut(Mutex<Option<(String, Arc<Notify>)>>);

impl Cut {
    // The notify says the store holds the next write of the record.
    pub fn after_write_of(&self, record_id: String) -> Arc<Notify> {
        let written = Arc::new(Notify::new());
        *self.0.lock().unwrap() = Some((record_id, Arc::clone(&written)));
        written
    }

    fn take(&self, changes: &[LocalChange]) -> Option<Arc<Notify>> {
        let mut armed = self.0.lock().unwrap();
        let (record, _) = armed.as_ref()?;
        changes
            .iter()
            .any(|change| matches!(change, LocalChange::Put { record_id, .. } if record_id == record))
            .then(|| armed.take())?
            .map(|(_, written)| written)
    }
}

struct CutAdapter {
    inner: Arc<dyn RecordAdapter>,
    cut: Arc<Cut>,
}

#[async_trait]
impl RecordAdapter for CutAdapter {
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

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        self.apply_holding(scope, changes, Box::new(())).await
    }

    async fn apply_holding(
        &self,
        scope: ScopeName,
        changes: Vec<LocalChange>,
        held: Box<dyn Send>,
    ) -> Result<StoreStamp, AdapterError> {
        let cut = self.cut.take(&changes);
        let applied = self.inner.apply_holding(scope, changes, held).await;
        if let Some(written) = cut {
            written.notify_one();
            std::future::pending::<()>().await;
        }
        applied
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        self.inner.tombstones_pushed(scope, record_ids).await
    }

    async fn pulled_writers(&self, scope: ScopeName, writers: Vec<PulledWriter>) -> Result<(), AdapterError> {
        self.inner.pulled_writers(scope, writers).await
    }
}

#[async_trait]
impl Transport for Wire {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        self.sent(Call::Pull(request.scope));
        self.link()?;
        let personal = request.scope == ScopeName::Personal;
        let page = self.client.pull(request).await?;
        let then = if personal {
            self.after_page.lock().unwrap().take()
        } else {
            None
        };
        match then {
            Some(AfterPage::NewEpoch) => {
                self.client.server().new_epoch();
            }
            Some(AfterPage::LinkDown) => self.set_offline(true),
            None => {}
        }
        Ok(page)
    }

    async fn push(&self, mut batch: PushBatch) -> Result<PushAnswer, TransportError> {
        self.sent(Call::Push(batch.scope));
        let envelopes = batch
            .changes
            .iter()
            .filter(|change| change.kind.known() == Some(Kind::SecretEnvelope));
        self.envelopes_sent.fetch_add(envelopes.count(), Ordering::SeqCst);
        self.link()?;
        let deletes_password = batch
            .changes
            .iter()
            .any(|change| change.kind.known() == Some(Kind::SecretEnvelope) && change.op == ChangeOp::Delete);
        let held = deletes_password
            .then(|| self.held_deletion.lock().unwrap().take())
            .flatten();
        if let Some((reached, release)) = held {
            reached.notify_one();
            release.notified().await;
        }
        if self.cut.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the link went down".to_owned(),
            });
        }
        let held = self.held.lock().unwrap().take();
        if let Some((reached, release)) = held {
            reached.notify_one();
            release.notified().await;
        }
        let items = self.items_refused.lock().unwrap().clone();
        let envelopes = self.envelopes_refused.lock().unwrap().clone();
        if items.is_some() || envelopes.is_some() {
            let refusal = |kind: &KindName| {
                let envelope = kind.known() == Some(Kind::SecretEnvelope);
                if envelope { envelopes.clone() } else { items.clone() }
            };
            let refusals: Vec<Option<RejectedCode>> =
                batch.changes.iter().map(|change| refusal(&change.kind)).collect();
            batch.changes.retain(|change| refusal(&change.kind).is_none());
            let landed = if batch.changes.is_empty() {
                Vec::new()
            } else {
                self.client.push(batch).await?.outcomes
            };
            let mut landed = landed.into_iter();
            let outcomes = refusals
                .into_iter()
                .map(|refused| match refused {
                    Some(code) => ChangeOutcome::Rejected { code },
                    None => landed.next().unwrap(),
                })
                .collect();
            return Ok(PushAnswer { outcomes });
        }
        let refused = batch
            .changes
            .iter()
            .position(|change| change.kind.known() == Some(Kind::LibraryState))
            .filter(|_| self.marker_refused.load(Ordering::SeqCst));
        if let Some(at) = refused {
            batch.changes.remove(at);
        }
        let mut answer = if refused.is_some() && batch.changes.is_empty() {
            PushAnswer { outcomes: Vec::new() }
        } else {
            self.client.push(batch).await?
        };
        if let Some(at) = refused {
            let code = RejectedCode::BadValue;
            answer.outcomes.insert(at, ChangeOutcome::Rejected { code });
        }
        if self.unanswered.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the answer was lost".to_owned(),
            });
        }
        if self.untagged.swap(false, Ordering::SeqCst) {
            for outcome in &mut answer.outcomes {
                if let ChangeOutcome::Applied { tag, .. } = outcome {
                    *tag = None;
                }
            }
        }
        Ok(answer)
    }
}

#[async_trait]
impl ServiceTransport for Wire {
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        self.sent(Call::Scopes);
        self.link()?;
        self.client.scopes(if_none_match, proof).await
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        self.sent(Call::RevokeKeyDevice);
        self.client.revoke_key_device(proof).await
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        self.sent(Call::ReportStopped(team));
        self.client.report_stopped(team, version, proof).await
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.sent(Call::WithdrawStopped(team));
        self.client.withdraw_stopped(team, proof).await
    }

    async fn vault_makers(&self, team: TeamId) -> Result<Vec<(TeamId, VaultMaker)>, TransportError> {
        self.sent(Call::VaultMakers(team));
        self.link()?;
        if self.next_vaults_unanswered.swap(false, Ordering::SeqCst) || self.vaults_unanswered.load(Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the list did not load".to_owned(),
            });
        }
        self.client.vault_makers(team).await
    }

    async fn vaults(&self, team: TeamId) -> Result<TeamVaults, TransportError> {
        self.link()?;
        self.client.vaults(team).await
    }

    async fn create_vault(
        &self,
        team: TeamId,
        name: String,
        key: IdempotencyKey,
        proof: DpopKey,
    ) -> Result<vaults::Vault, TransportError> {
        self.link()?;
        if let Some(error) = self.vault_refused.lock().unwrap().take() {
            return Err(error);
        }
        let made = self.client.create_vault(team, name, key, proof).await?;
        if self.vault_made_unheard.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the answer was lost".to_owned(),
            });
        }
        Ok(made)
    }

    async fn rename_vault(&self, vault: TeamId, name: String, proof: DpopKey) -> Result<vaults::Vault, TransportError> {
        self.link()?;
        self.client.rename_vault(vault, name, proof).await
    }

    async fn put_vault_person(
        &self,
        vault: TeamId,
        account: AccountId,
        role: Role,
        proof: DpopKey,
    ) -> Result<vaults::Vault, TransportError> {
        self.link()?;
        self.client.put_vault_person(vault, account, role, proof).await
    }

    async fn remove_vault_person(&self, vault: TeamId, account: AccountId, proof: Proof) -> Result<(), TransportError> {
        self.link()?;
        self.client.remove_vault_person(vault, account, proof).await?;
        if self.removal_unheard.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the answer was lost".to_owned(),
            });
        }
        Ok(())
    }

    async fn delete_vault(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.link()?;
        self.client.delete_vault(vault, proof).await
    }

    async fn record_versions(&self, vault: TeamId, kind: Kind, id: String) -> Result<Vec<KeptCopy>, TransportError> {
        self.link()?;
        self.client.record_versions(vault, kind, id).await
    }

    async fn clear_record_versions(
        &self,
        vault: TeamId,
        kind: Kind,
        id: String,
        proof: DpopKey,
    ) -> Result<(), TransportError> {
        self.link()?;
        self.client.clear_record_versions(vault, kind, id, proof).await
    }

    async fn clear_vault_versions(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.link()?;
        self.client.clear_vault_versions(vault, proof).await
    }

    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        self.sent(Call::RemoveDeviceRow);
        self.client.remove_device_row(device, expected, proof).await
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        self.sent(Call::RowsWithKeyDevices);
        self.client.rows_with_key_devices().await
    }

    async fn library(&self, team: TeamId, proof: DpopKey) -> Result<LibraryReadiness, TransportError> {
        self.sent(Call::Library(team));
        self.client.library(team, proof).await
    }

    // Cut off, or its answer lost, as a push is.
    async fn seal_library(
        &self,
        team: TeamId,
        marker: serde_json::Value,
        acknowledged: Vec<AccountId>,
        proof: DpopKey,
    ) -> Result<LibrarySeal, TransportError> {
        self.sent(Call::SealLibrary(team));
        if self.cut.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the link went down".to_owned(),
            });
        }
        let said = self.client.seal_library(team, marker, acknowledged, proof).await?;
        if self.unanswered.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Network {
                detail: "the answer was lost".to_owned(),
            });
        }
        Ok(said)
    }
}

// The device's secret store, which keeps each connection's password.
#[derive(Default)]
pub struct Vault {
    held: Mutex<HashMap<SecretRef, String>>,
}

impl Vault {
    pub fn password(&self, record: uuid::Uuid) -> Option<String> {
        self.held.lock().unwrap().get(&password_of(record)).cloned()
    }

    pub fn set(&self, record: uuid::Uuid, secret: &str) {
        self.held.lock().unwrap().insert(password_of(record), secret.to_owned());
    }
}

fn password_of(record: uuid::Uuid) -> SecretRef {
    SecretRef {
        parent: Kind::Connection,
        parent_id: record,
        secret: SecretKind::Password,
    }
}

#[async_trait]
impl DeviceSecrets for Vault {
    fn kinds(&self, parent: Kind) -> Vec<SecretKind> {
        if parent == Kind::Connection {
            vec![SecretKind::Password]
        } else {
            Vec::new()
        }
    }

    async fn hold(&self) -> Box<dyn Send> {
        Box::new(())
    }

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, AdapterError> {
        Ok(self.held.lock().unwrap().get(secret).cloned().map(SecretString::from))
    }

    async fn store(&self, secret: &SecretRef, value: &SecretString) -> Result<(), AdapterError> {
        self.held
            .lock()
            .unwrap()
            .insert(secret.clone(), value.expose_secret().to_owned());
        Ok(())
    }

    async fn delete(&self, secret: &SecretRef) -> Result<(), AdapterError> {
        self.held.lock().unwrap().remove(secret);
        Ok(())
    }
}

// The person's connections and their passwords, which sync through the engine sealed under this device's keys. They
// outlive a restart, as the stores on disk do.
#[derive(Clone)]
pub struct PersonalLibrary {
    pub connections: Arc<MemoryAdapter>,
    pub file: Arc<StoreFile>,
    pub vault: Arc<Vault>,
    // My Queries: the queries, then their folders. Empty when the device syncs none.
    pub saved_queries: Vec<Arc<MemoryAdapter>>,
}

impl PersonalLibrary {
    pub fn new() -> Self {
        let file = StoreFile::new();
        Self {
            connections: MemoryAdapter::new(Kind::Connection, "connections", Arc::clone(&file)),
            file,
            vault: Arc::default(),
            saved_queries: Vec::new(),
        }
    }

    pub fn with_saved_queries() -> Self {
        let file = StoreFile::new();
        Self {
            saved_queries: vec![
                MemoryAdapter::new(Kind::SavedQuery, "saved_queries", Arc::clone(&file)),
                MemoryAdapter::new(Kind::SavedQueryFolder, "saved_queries", file),
            ],
            ..Self::new()
        }
    }

    fn adapters(&self, keys: &Arc<KeyService>, state: &Arc<dyn StateStore>) -> Vec<Arc<dyn RecordAdapter>> {
        let connections = Arc::clone(&self.connections) as Arc<dyn RecordAdapter>;
        let envelopes = EnvelopeAdapter::over(
            vec![Arc::clone(&connections)],
            Arc::clone(&self.vault) as Arc<dyn DeviceSecrets>,
            Arc::clone(keys) as Arc<dyn KeyFlows>,
            Arc::clone(state),
        );
        let mut adapters: Vec<Arc<dyn RecordAdapter>> = vec![connections, Arc::new(envelopes)];
        for adapter in &self.saved_queries {
            adapters.push(Arc::clone(adapter) as Arc<dyn RecordAdapter>);
        }
        adapters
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
    pub cut: Arc<Cut>,
    // Whether the managed policy allows this device's server, as Team Library reads it, and the gate a change of it
    // waits at.
    pub policy_allows: Arc<AtomicBool>,
    pub policy_gate: Arc<tablepro_account::PolicyGate>,
    pub account: AccountId,
    // Set, the next page of a team's items is in the stores and its commit does not land.
    pub kill: Arc<AtomicBool>,
    // The next commit that gives the personal scope another epoch does not land.
    pub kill_adoption: Arc<AtomicBool>,
    // What asked for a pass since the last `take`, which no scheduler answers here.
    pub wake: Wake,
    mode: ServiceMode,
    device_store: Arc<FakeDeviceStore>,
    library: Option<PersonalLibrary>,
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
        Self::build(server, account, row, None, ServiceMode::Personal, None, None).await
    }

    // A device whose connections and their passwords sync on TablePro Sync.
    pub async fn with_library(
        server: &Arc<FakeServer>,
        account: AccountId,
        row: &str,
        library: PersonalLibrary,
    ) -> Self {
        Self::build(server, account, row, None, ServiceMode::Personal, None, Some(library)).await
    }

    // A device whose personal provider is iCloud or Off, as a Mac on iCloud runs TablePro Sync for teams and keys.
    pub async fn teams_only(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Self {
        Self::build(server, account, row, None, ServiceMode::TeamsOnly, None, None).await
    }

    // A device with Team Library attached over its store under `dir`, as the apps open it.
    pub async fn with_team_library(
        server: &Arc<FakeServer>,
        account: AccountId,
        row: &str,
        dir: &std::path::Path,
    ) -> Self {
        Self::with_team_library_over(server, account, row, dir, None).await
    }

    // The same, with a personal library of its own beside the team's.
    pub async fn with_team_library_over(
        server: &Arc<FakeServer>,
        account: AccountId,
        row: &str,
        dir: &std::path::Path,
        library: Option<PersonalLibrary>,
    ) -> Self {
        let paths = StoragePaths::under(&dir.join(row), "tablepro", "app.tablepro.TablePro");
        let store = TeamLibraryStore::new(
            &paths,
            TeamLibraryOwner {
                origin: origin().as_str().to_owned(),
                account_id: account.to_wire(),
            },
        );
        let device = Self::build(
            server,
            account,
            row,
            Some(store.clone()),
            ServiceMode::Personal,
            None,
            library,
        )
        .await;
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
        library: Option<PersonalLibrary>,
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
        let kill = Arc::new(AtomicBool::new(false));
        let kill_adoption = Arc::new(AtomicBool::new(false));
        let state: Arc<dyn StateStore> = Arc::new(Killable::new(state, Arc::clone(&kill), Arc::clone(&kill_adoption)));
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
        let cut = Arc::<Cut>::default();
        let mut adapters = Vec::new();
        if let Some(store) = &store {
            adapters.extend(TeamLibraryAdapter::all(store).into_iter().map(|inner| {
                let cut = Arc::clone(&cut);
                Arc::new(CutAdapter { inner, cut }) as Arc<dyn RecordAdapter>
            }));
            adapters.push(Arc::new(TeamEnvelopeAdapter::new(store)) as Arc<dyn RecordAdapter>);
        }
        if let Some(library) = &library {
            adapters.extend(library.adapters(&keys, &state));
        }
        let sync = ServiceSync::new(ServiceParts {
            transport: Arc::clone(&transport) as Arc<dyn ServiceTransport>,
            state: Arc::clone(&state),
            adapters: Adapters::new(adapters),
            keys: Arc::clone(&keys) as Arc<dyn KeyFlows>,
            hooks: Arc::clone(&hooks),
            clock: Arc::new(SystemClock),
            stop: StopSignal::new(),
            journal: Journal::new(wake.clone()),
            events: None,
            categories: tablepro_sync::api::control::SyncCategories {
                off: Vec::new(),
                passwords: true,
            },
            mode,
            carrier: tablepro_sync::engine::QueryCarrier::nobody(),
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
            cut,
            policy_allows: Arc::new(AtomicBool::new(true)),
            policy_gate: Arc::default(),
            account,
            kill,
            kill_adoption,
            wake,
            mode,
            device_store,
            library,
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
            cut: _,
            policy_allows,
            policy_gate,
            account,
            mode,
            device_store,
            library,
            ..
        } = self;
        drop(sync);
        drop(keys);
        let kept = Kept {
            state,
            device_store,
            wire,
        };
        let mut device = Self::build(&server, account, &row.0, store.clone(), mode, Some(kept), library).await;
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

    // Every row this one's state file holds, copied to a file on disk.
    async fn copied_to(&self, files: &SqliteStateFiles) {
        let state = files.open(self.state.identity().clone()).await.unwrap();
        let mut from = self.state.begin().await.unwrap();
        let mut into = state.begin().await.unwrap();
        for table in Table::SYNC.into_iter().chain(Table::KEY) {
            for row in from.scan(&RowRange::Table(table)).await.unwrap() {
                into.put(row).await.unwrap();
            }
        }
        drop(from);
        into.commit().await.unwrap();
    }

    // Signed in again after the server removed the row: the new one takes the state file over (0081).
    pub async fn signed_in_again(mut self, row: &str, dir: &std::path::Path) -> Self {
        let device_store = Arc::clone(&self.device_store) as Arc<dyn HostDeviceStore>;
        let files = SqliteStateFiles::at(dir.to_path_buf(), Arc::clone(&device_store));
        self.copied_to(&files).await;
        self.row = DeviceRowId(row.to_owned());
        self.wire = Arc::new(Wire::new(self.server.client(self.account, self.row.clone())));
        let mut identity = self.state.identity().clone();
        if let StateIdentity::Service { device_row, .. } = &mut identity {
            device_row.clone_from(&self.row);
        }
        let transport = Arc::clone(&self.wire) as Arc<dyn ServiceTransport>;
        self.state = open_service_state(&files, identity, &device_store, &transport)
            .await
            .unwrap();
        self.restarted().await
    }

    // Started again over a state file on disk that holds every row this one had. Also returns the file's path.
    pub async fn on_disk(mut self, dir: &std::path::Path) -> (Self, std::path::PathBuf) {
        let files = SqliteStateFiles::at(dir.to_path_buf(), Arc::clone(&self.device_store) as _);
        let identity = self.state.identity().clone();
        self.copied_to(&files).await;
        self.state = files.open(identity.clone()).await.unwrap();
        (self.restarted().await, files.path(&identity))
    }

    // The device store lost everything it held, as a wiped keychain, and the app started again over the rest.
    pub async fn without_its_keys(mut self) -> Self {
        self.device_store = Arc::new(FakeDeviceStore::new());
        self.restarted().await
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
