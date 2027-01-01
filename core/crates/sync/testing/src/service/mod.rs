// An in-memory `/v2/sync` server with 0051's record rules: change tags that carry the epoch, conditional writes, create
// only key kinds, change sets applied whole and never split across pages, idempotent replays, snapshots then deltas,
// epochs with their cuts, the scopes body, and 0114's sealed personal records under keyed ids. It checks no signature or key-object statement: those are the real
// server's (S3K) and the hostile fake's (K7). One `FakeServer` serves many devices, each through its own `FakeClient`.

mod applied;
mod events;
mod history;
mod live;
mod pull;
mod push;
mod scopes;
mod sealed;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_sync::api::ids::{ChangeTag, DeviceRowId, EpochId, KindName, ScopeName};
use tablepro_sync::api::scopes::{LibraryState, Role, StopReport};
use tablepro_sync::api::transport::{DeletedReason, LibraryPerson, Proof, TransportError};
use uuid::Uuid;

pub use events::Streams;
pub use pull::PAGE_BYTES;

// Where a scope's records live: an account's personal and history scopes, or a team's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScopeOwner {
    Personal(AccountId),
    History(AccountId),
    Team(TeamId),
}

impl ScopeOwner {
    pub fn of(scope: ScopeName, account: AccountId) -> Self {
        match scope {
            ScopeName::Personal => Self::Personal(account),
            ScopeName::History => Self::History(account),
            ScopeName::Team(team) => Self::Team(team),
        }
    }

    pub fn scope(self) -> ScopeName {
        match self {
            Self::Personal(_) => ScopeName::Personal,
            Self::History(_) => ScopeName::History,
            Self::Team(team) => ScopeName::Team(team),
        }
    }
}

// A record as the server stores it (0051, `sync_records`).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRecord {
    pub kind: KindName,
    pub record_id: String,
    pub version: u64,
    pub revision: u64,
    pub written_epoch: EpochId,
    pub write_tag: [u8; 16],
    pub fields: Option<Value>,
    pub deleted: Option<DeletedReason>,
    pub taken_at_us: i64,
    pub updated_at_us: i64,
    pub updated_device: Option<DeviceRowId>,
    pub updated_by: Option<AccountId>,
}

impl StoredRecord {
    // 0051, Change tags: format 0x01, the written epoch, the version big-endian and the write tag, base64url.
    pub fn change_tag(&self) -> ChangeTag {
        let mut bytes = Vec::with_capacity(41);
        bytes.push(1);
        bytes.extend_from_slice(self.written_epoch.0.as_bytes());
        bytes.extend_from_slice(&self.version.to_be_bytes());
        bytes.extend_from_slice(&self.write_tag);
        ChangeTag::Service(URL_SAFE_NO_PAD.encode(bytes))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ScopeData {
    pub(crate) records: BTreeMap<(String, String), StoredRecord>,
    // Each change set's first and last revision, which a page never splits.
    pub(crate) change_sets: Vec<(u64, u64)>,
}

impl ScopeData {
    pub(crate) fn horizon(&self) -> u64 {
        self.records.values().map(|record| record.revision).max().unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct EpochRow {
    pub(crate) id: EpochId,
    // Each scope's horizon when the epoch began.
    pub(crate) cuts: BTreeMap<ScopeOwner, u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Team {
    pub(crate) members: BTreeMap<AccountId, Role>,
    pub(crate) rotation_due: bool,
    // Each rotation finds the mark set again, as when another member is removed right after it.
    pub(crate) due_again: bool,
    pub(crate) password_sync: bool,
    // 0152, States. None gives the team no `library` member, as while a server setting keeps turning it on closed.
    pub(crate) library: Option<LibraryState>,
    // Live rows up to this revision are still to convert while the team is `sealing`.
    pub(crate) sealed_from: Option<u64>,
    // A dishonest server that says every row is still to convert, whenever it is asked.
    pub(crate) raises_sealed_from: bool,
    // Who the readiness lists, as a test sets it.
    pub(crate) at_risk: Vec<LibraryPerson>,
    // The install's date passed: an `off` team takes no unsealed item.
    pub(crate) sealed_required: bool,
    // A server that leaves the team out of the scopes body and answers its paths `not_found`.
    pub(crate) unlisted: bool,
    // The `team` and `name` members of its scope, which no server sends yet.
    pub(crate) owned_by: Option<TeamId>,
    pub(crate) name: Option<String>,
    // Who made the scope as a vault of `owned_by`, as `GET vaults` says.
    pub(crate) creator: Option<AccountId>,
    // The idempotency key and name the vault was made with.
    pub(crate) made_with: Option<(String, String)>,
    // How many live items the team's plan takes.
    pub(crate) item_limit: Option<usize>,
    // Its server lets people edit a query together (0164).
    pub(crate) live_editing: bool,
}

impl Team {
    pub(crate) fn seals(&self) -> bool {
        matches!(self.library, Some(LibraryState::Sealing | LibraryState::Sealed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policies {
    pub personal_sync: bool,
    pub password_sync: bool,
    pub history_sync: bool,
}

impl Default for Policies {
    fn default() -> Self {
        Self {
            personal_sync: true,
            password_sync: true,
            history_sync: true,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StoredAnswer {
    pub(crate) digest: [u8; 32],
    // The outcome of each change that applied, by its place in the push; the others are judged again on a replay.
    pub(crate) applied: Vec<Option<tablepro_sync::api::transport::ChangeOutcome>>,
    pub(crate) created_at_us: i64,
}

#[derive(Debug, Clone)]
pub(crate) enum CursorPhase {
    Snapshot { mark: u64, after: Option<(String, String)> },
    HistoryOlder { mark: u64, before: u64 },
    Delta { after: u64 },
}

#[derive(Debug, Clone)]
pub(crate) struct CursorState {
    pub(crate) owner: ScopeOwner,
    pub(crate) epoch: EpochId,
    pub(crate) phase: CursorPhase,
    pub(crate) pre_approval: bool,
    // Served to an approved device without `TablePro-Sealed-Records`, so with no personal data kind.
    pub(crate) unsealed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct State {
    pub(crate) lineage: Vec<EpochRow>,
    pub(crate) next_revision: u64,
    pub(crate) scopes: BTreeMap<ScopeOwner, ScopeData>,
    pub(crate) teams: BTreeMap<TeamId, Team>,
    pub(crate) idempotency: HashMap<(ScopeOwner, AccountId, String), StoredAnswer>,
    // Each device row's DSK a test approved, whatever certificates the scope holds.
    pub(crate) approved: HashMap<DeviceRowId, [u8; 32]>,
    // The DSK of the key device each row holds, as an approval, a genesis, a recovery or an activation gave it.
    pub(crate) bound: HashMap<DeviceRowId, [u8; 32]>,
    // The `av` each account's own change sets reached; a planted certificate raises none.
    pub(crate) current_av: HashMap<AccountId, u32>,
    // An approval's change set needs no request, for a test that builds the approval by hand.
    pub(crate) unasked_approvals: bool,
    // A team wrap goes to its recipient's current `av` only. Off for tests whose accounts have made-up keys.
    pub(crate) current_recipients: bool,
    // Each DSK a row of the account took, kept once the row signs out, is removed or takes another, as the server's
    // `device_key_devices` keeps key devices.
    pub(crate) taken: HashSet<(AccountId, [u8; 32])>,
    pub(crate) removed_rows: HashSet<DeviceRowId>,
    pub(crate) stopped: BTreeMap<(TeamId, DeviceRowId), StopReport>,
    pub(crate) policies: Policies,
    pub(crate) lapsed: bool,
    // Accounts whose plan gives neither service_sync nor a team_library seat.
    pub(crate) keyless_plans: HashSet<AccountId>,
    // Device rows whose sign-in came from a license key.
    pub(crate) license_key_rows: HashSet<DeviceRowId>,
    // Each device row's sign-in with a fresh step-up, and the account each row belongs to.
    pub(crate) stepped_up: HashSet<DeviceRowId>,
    pub(crate) rows: HashMap<DeviceRowId, AccountId>,
    pub(crate) fail_next: Vec<TransportError>,
    pub(crate) clock_us: i64,
    // The name a team record's writer goes by, by the writer's account id on the wire.
    pub(crate) writer_names: HashMap<String, String>,
    // The scopes body lists `sealed_records` (0114, Capability).
    pub(crate) sealed_records: bool,
    // It lists `sealed_library` (0152, Capability).
    pub(crate) sealed_library: bool,
    // It lists `record_versions` (0161), and each item's by vault, kind and id.
    pub(crate) record_versions: bool,
    pub(crate) clear_vault_versions: bool,
    pub(crate) versions: BTreeMap<(TeamId, String, String), history::Kept>,
    // No honest server does it: what is sealed under an older version of a team's key is taken too.
    pub(crate) takes_older_versions: bool,
    // The current personal key version of an account whose scope holds no `key.version` record, as a test sets it.
    pub(crate) personal_versions: HashMap<AccountId, u32>,
}

impl State {
    // The DSK under which the row's calls are approved: a test's word, or the key device the row holds while the
    // account's current `av` certifies it (0051, Approved).
    pub(crate) fn approved_dsk(&self, row: &DeviceRowId) -> Option<[u8; 32]> {
        if let Some(dsk) = self.approved.get(row) {
            return Some(*dsk);
        }
        let (dsk, account) = (self.bound.get(row)?, self.rows.get(row)?);
        push::certified_now(self, *account, dsk).then_some(*dsk)
    }

    // The DSK of the key device the row holds, certified now or not.
    pub(crate) fn held_dsk(&self, row: &DeviceRowId) -> Option<[u8; 32]> {
        self.approved.get(row).or_else(|| self.bound.get(row)).copied()
    }

    pub(crate) fn bind_row(&mut self, row: DeviceRowId, dsk: [u8; 32]) {
        if let Some(account) = self.rows.get(&row).copied() {
            self.taken.insert((account, dsk));
        }
        self.approved.remove(&row);
        self.bound.insert(row, dsk);
    }

    pub(crate) fn release(&mut self, row: &DeviceRowId) {
        self.approved.remove(row);
        self.bound.remove(row);
    }

    pub(crate) fn remove_row(&mut self, row: &DeviceRowId) {
        self.release(row);
        self.removed_rows.insert(row.clone());
        self.stopped.retain(|(_, stopped), _| stopped != row);
    }

    // A record the server ends itself, with no writer.
    pub(crate) fn end_record(&mut self, owner: ScopeOwner, key: &(String, String), reason: DeletedReason) {
        let revision = self.take_revision();
        let (now, epoch) = (self.clock_us, self.epoch());
        let Some(record) = self.scopes.get_mut(&owner).and_then(|data| data.records.get_mut(key)) else {
            return;
        };
        if record.deleted.is_some() {
            return;
        }
        record.version += 1;
        record.revision = revision;
        record.written_epoch = epoch;
        record.write_tag = *Uuid::new_v4().as_bytes();
        record.deleted = Some(reason);
        record.fields = None;
        record.updated_at_us = now;
        record.updated_device = None;
        record.updated_by = None;
    }

    pub(crate) fn epoch(&self) -> EpochId {
        self.lineage.last().map_or(EpochId(Uuid::nil()), |epoch| epoch.id)
    }

    pub(crate) fn take_revision(&mut self) -> u64 {
        self.next_revision += 1;
        self.next_revision
    }

    fn highest_revision(&self) -> u64 {
        self.scopes.values().map(ScopeData::horizon).max().unwrap_or(0)
    }

    // `sync new-epoch`: a new random id, each scope's horizon as its cut, and the sequence moved 2^40 past the highest
    // revision. Stop reports go with the old epoch.
    pub(crate) fn open_epoch(&mut self) -> EpochId {
        let id = EpochId(Uuid::new_v4());
        let start_revision = self.highest_revision().max(self.next_revision) + (1 << 40);
        let cuts = self
            .scopes
            .iter()
            .map(|(owner, data)| (*owner, data.horizon()))
            .collect();
        self.lineage.push(EpochRow { id, cuts });
        self.next_revision = start_revision;
        self.stopped.clear();
        id
    }
}

// A copy of the database, which `restore` puts back the way a point-in-time restore does.
#[derive(Debug, Clone)]
pub struct Backup(State);

#[derive(Debug)]
pub struct FakeServer {
    state: Mutex<State>,
    cursors: Mutex<HashMap<String, CursorState>>,
    events: Mutex<events::Events>,
}

pub(crate) fn planted(state: &mut State, kind: tablepro_records::Kind, record_id: &str, fields: Value) -> StoredRecord {
    let revision = state.take_revision();
    let (now, epoch) = (state.clock_us, state.epoch());
    StoredRecord {
        kind: KindName::of(kind),
        record_id: record_id.to_owned(),
        version: 1,
        revision,
        written_epoch: epoch,
        write_tag: *Uuid::new_v4().as_bytes(),
        fields: Some(fields),
        deleted: None,
        taken_at_us: now,
        updated_at_us: now,
        updated_device: None,
        updated_by: None,
    }
}

pub(crate) fn keep(state: &mut State, owner: ScopeOwner, record: StoredRecord) {
    let slot = (record.kind.as_str().to_owned(), record.record_id.clone());
    state.scopes.entry(owner).or_default().records.insert(slot, record);
}

pub(crate) fn begin_sealing(state: &mut State, team: TeamId) {
    let from = state.scopes.get(&ScopeOwner::Team(team)).map_or(0, ScopeData::horizon);
    if let Some(data) = state.teams.get_mut(&team) {
        data.library = Some(LibraryState::Sealing);
        data.sealed_from = Some(from);
    }
    sealed::complete(state, team);
}

impl FakeServer {
    pub fn new() -> Arc<Self> {
        let mut state = State {
            lineage: Vec::new(),
            next_revision: 0,
            scopes: BTreeMap::new(),
            teams: BTreeMap::new(),
            idempotency: HashMap::new(),
            approved: HashMap::new(),
            bound: HashMap::new(),
            current_av: HashMap::new(),
            unasked_approvals: false,
            current_recipients: false,
            taken: HashSet::new(),
            removed_rows: HashSet::new(),
            stopped: BTreeMap::new(),
            policies: Policies::default(),
            lapsed: false,
            keyless_plans: HashSet::new(),
            license_key_rows: HashSet::new(),
            stepped_up: HashSet::new(),
            rows: HashMap::new(),
            fail_next: Vec::new(),
            clock_us: 1_767_225_600_000_000,
            writer_names: HashMap::new(),
            sealed_records: true,
            sealed_library: false,
            record_versions: false,
            clear_vault_versions: false,
            versions: BTreeMap::new(),
            takes_older_versions: false,
            personal_versions: HashMap::new(),
        };
        state.lineage.push(EpochRow {
            id: EpochId(Uuid::new_v4()),
            cuts: BTreeMap::new(),
        });
        Arc::new(Self {
            state: Mutex::new(state),
            cursors: Mutex::new(HashMap::new()),
            events: Mutex::default(),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn cursors(&self) -> MutexGuard<'_, HashMap<String, CursorState>> {
        self.cursors.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn client(self: &Arc<Self>, account: AccountId, device_row: DeviceRowId) -> FakeClient {
        self.lock().rows.insert(device_row.clone(), account);
        FakeClient {
            server: Arc::clone(self),
            account,
            device_row,
            sealed_header: true,
            library_header: true,
        }
    }

    // A server release with 0152: its scopes body lists `sealed_library` and gives each team its library's state.
    pub fn set_sealed_library(&self, listed: bool) {
        self.lock().sealed_library = listed;
    }

    // The state as the server says it, whatever its records are: a team created `sealed`, or a server that says less than
    // it knows.
    pub fn set_library(&self, team: TeamId, library: Option<LibraryState>) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.library = library;
        }
    }

    pub fn library(&self, team: TeamId) -> Option<LibraryState> {
        self.lock().teams.get(&team).and_then(|data| data.library)
    }

    // The start call's transaction (0152, Turning it on): the marker over any stored one, and `sealing`, or `sealed` at
    // once with no live unsealed item.
    pub fn start_sealing(&self, team: TeamId, marker: Value) {
        self.plant(
            ScopeOwner::Team(team),
            tablepro_records::Kind::LibraryState,
            tablepro_records::record_id::LIBRARY_STATE_ID,
            marker,
        );
        let mut state = self.lock();
        begin_sealing(&mut state, team);
    }

    pub fn sealed_from(&self, team: TeamId) -> Option<u64> {
        self.lock().teams.get(&team).and_then(|data| data.sealed_from)
    }

    // From now on the server says that every row is still to convert, the ones just converted included.
    pub fn raise_sealed_from(&self, team: TeamId) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.raises_sealed_from = true;
        }
    }

    // A dishonest server that names every row it holds now as still to convert, once.
    pub fn seal_from_now(&self, team: TeamId) {
        let mut state = self.lock();
        let from = state.scopes.get(&ScopeOwner::Team(team)).map_or(0, ScopeData::horizon);
        if let Some(data) = state.teams.get_mut(&team) {
            data.sealed_from = Some(from);
        }
    }

    // Other content under the tag and revision the row had, which an honest server never serves.
    pub fn rewrite(&self, owner: ScopeOwner, kind: &str, record_id: &str, fields: Value) {
        let mut state = self.lock();
        let slot = (kind.to_owned(), record_id.to_owned());
        if let Some(record) = state
            .scopes
            .get_mut(&owner)
            .and_then(|data| data.records.get_mut(&slot))
        {
            record.fields = Some(fields);
        }
    }

    pub fn set_at_risk(&self, team: TeamId, people: Vec<LibraryPerson>) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.at_risk = people;
        }
    }

    pub fn require_sealed(&self, team: TeamId) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.sealed_required = true;
        }
    }

    // The install's admin takes the requirement back.
    pub fn stop_requiring_sealed(&self, team: TeamId) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.sealed_required = false;
        }
    }

    // The scope as one of several of `owner`, by the name the server gives it.
    pub fn set_scope_owner(&self, team: TeamId, owner: Option<TeamId>, name: Option<&str>) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.owned_by = owner;
            data.name = name.map(str::to_owned);
        }
    }

    // The scope as a vault `creator` made in `owner`, None once their account is deleted.
    pub fn set_vault(&self, vault: TeamId, owner: TeamId, creator: Option<AccountId>) {
        if let Some(data) = self.lock().teams.get_mut(&vault) {
            data.owned_by = Some(owner);
            data.creator = creator;
        }
    }

    pub fn set_listed(&self, team: TeamId, listed: bool) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.unlisted = !listed;
        }
    }

    // Every cursor served so far answers `cursor_expired`, so each device's next pull is a snapshot.
    pub fn expire_cursors(&self) {
        self.cursors().clear();
    }

    // A record the server loses with no tombstone.
    pub fn lose(&self, owner: ScopeOwner, kind: &str, record_id: &str) {
        if let Some(data) = self.lock().scopes.get_mut(&owner) {
            data.records.remove(&(kind.to_owned(), record_id.to_owned()));
        }
    }

    // A server release before sealing: its scopes body lists no `sealed_records`.
    pub fn set_sealed_records(&self, listed: bool) {
        self.lock().sealed_records = listed;
    }

    // The personal key version the server holds current for an account with no `key.version` record in its scope.
    pub fn set_personal_version(&self, account: AccountId, version: u32) {
        self.lock().personal_versions.insert(account, version);
    }

    // The account has no personal key version, as before genesis: 0 stands for none.
    pub fn forget_personal_version(&self, account: AccountId) {
        self.lock().personal_versions.entry(account).or_insert(0);
    }

    pub fn personal_version(&self, account: AccountId) -> Option<u32> {
        self.lock().personal_versions.get(&account).copied()
    }

    pub fn epoch(&self) -> EpochId {
        self.lock().epoch()
    }

    pub fn lineage(&self) -> Vec<(EpochId, BTreeMap<ScopeOwner, u64>)> {
        self.lock()
            .lineage
            .iter()
            .map(|epoch| (epoch.id, epoch.cuts.clone()))
            .collect()
    }

    // A failover, or a restore the server detected: a new epoch over the records as they are.
    pub fn new_epoch(&self) -> EpochId {
        self.lock().open_epoch()
    }

    pub fn backup(&self) -> Backup {
        Backup(self.lock().clone())
    }

    // Puts a backup back and opens the epoch its detection opens: writes after the backup are lost, and so are the
    // epoch rows the backup did not hold.
    pub fn restore(&self, backup: &Backup) -> EpochId {
        let mut state = self.lock();
        *state = backup.0.clone();
        state.open_epoch()
    }

    // Serves an older copy of the database as it is, its epoch included, as a proxy that points back at it does.
    pub fn serve_again(&self, backup: &Backup) {
        *self.lock() = backup.0.clone();
    }

    pub fn add_team(&self, team: TeamId, members: &[(AccountId, Role)]) {
        self.lock().teams.insert(
            team,
            Team {
                members: members.iter().copied().collect(),
                rotation_due: false,
                due_again: false,
                password_sync: true,
                library: Some(LibraryState::Off),
                sealed_from: None,
                raises_sealed_from: false,
                at_risk: Vec::new(),
                sealed_required: false,
                unlisted: false,
                owned_by: None,
                name: None,
                creator: None,
                made_with: None,
                item_limit: None,
                live_editing: false,
            },
        );
    }

    pub fn set_live_editing(&self, vault: TeamId, on: bool) {
        if let Some(data) = self.lock().teams.get_mut(&vault) {
            data.live_editing = on;
        }
    }

    // None takes any number of items again.
    pub fn limit_items(&self, team: TeamId, limit: Option<usize>) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.item_limit = limit;
        }
    }

    pub fn set_role(&self, team: TeamId, account: AccountId, role: Option<Role>) {
        let mut state = self.lock();
        let Some(data) = state.teams.get_mut(&team) else {
            return;
        };
        match role {
            Some(role) => {
                data.members.insert(account, role);
            }
            None => {
                // Removing a member marks the team `rotation_due` (0051, Removals).
                data.members.remove(&account);
                data.rotation_due = true;
            }
        }
    }

    pub fn set_rotation_due(&self, team: TeamId, due: bool) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.rotation_due = due;
            data.due_again = false;
        }
    }

    // Due through every rotation until `set_rotation_due` ends it.
    pub fn keep_rotation_due(&self, team: TeamId) {
        if let Some(data) = self.lock().teams.get_mut(&team) {
            data.rotation_due = true;
            data.due_again = true;
        }
    }

    // The device row holds a key device whose DSK is `dsk`, certified at the current `av`.
    pub fn approve(&self, device_row: &DeviceRowId, dsk: [u8; 32]) {
        let mut state = self.lock();
        if state.approved_dsk(device_row) == Some(dsk) {
            return;
        }
        if let Some(account) = state.rows.get(device_row).copied() {
            state.taken.insert((account, dsk));
        }
        state.approved.insert(device_row.clone(), dsk);
    }

    pub fn take_unasked_approvals(&self) {
        self.lock().unasked_approvals = true;
    }

    pub fn unapprove(&self, device_row: &DeviceRowId) {
        self.lock().release(device_row);
    }

    pub fn is_approved(&self, device_row: &DeviceRowId) -> bool {
        self.lock().approved_dsk(device_row).is_some()
    }

    // An install admin removing the row from the portal: the row's device gets `device_removed` from then on.
    pub fn remove_row(&self, device_row: &DeviceRowId) {
        self.lock().remove_row(device_row);
    }

    pub fn put_back_row(&self, device_row: &DeviceRowId) {
        self.lock().removed_rows.remove(device_row);
    }

    // Whether this row's sign-in holds a step-up within 300 s (0051, Step-up).
    pub fn set_step_up(&self, device_row: &DeviceRowId, fresh: bool) {
        let mut state = self.lock();
        if fresh {
            state.stepped_up.insert(device_row.clone());
        } else {
            state.stepped_up.remove(device_row);
        }
    }

    // The name the server gives a team record's writer.
    pub fn name_writer(&self, account: AccountId, name: &str) {
        self.lock().writer_names.insert(account.to_wire(), name.to_owned());
    }

    pub fn take_older_versions(&self) {
        self.lock().takes_older_versions = true;
    }

    pub fn set_lapsed(&self, lapsed: bool) {
        self.lock().lapsed = lapsed;
    }

    // Without either, the scopes body lists the account's personal and history scopes only once they hold a record
    // (0051, Gates).
    pub fn set_plan_gives_keys(&self, account: AccountId, gives: bool) {
        let mut state = self.lock();
        if gives {
            state.keyless_plans.remove(&account);
        } else {
            state.keyless_plans.insert(account);
        }
    }

    // The row's sign-in came from a license key: its scopes body lists no personal or history scope.
    pub fn set_license_key_sign_in(&self, device_row: &DeviceRowId, license_key: bool) {
        let mut state = self.lock();
        if license_key {
            state.license_key_rows.insert(device_row.clone());
        } else {
            state.license_key_rows.remove(device_row);
        }
    }

    // The next calls fail as given, in order, before anything else is checked.
    pub fn fail_next(&self, error: TransportError) {
        self.lock().fail_next.push(error);
    }

    // Refuses a team wrap to keys its recipient replaced, or to someone taken out, as the server does (0056, What the server stores and checks).
    pub fn check_recipients(&self) {
        self.lock().current_recipients = true;
    }

    pub fn advance_clock(&self, micros: i64) {
        self.lock().clock_us += micros;
    }

    pub fn now_us(&self) -> i64 {
        self.lock().clock_us
    }

    // A switch turned off: the job tombstones what it covers with `policy` and no writer; on, nothing is revived.
    pub fn set_policies(&self, policies: Policies) {
        let mut state = self.lock();
        state.policies = policies;
        let owners: Vec<ScopeOwner> = state.scopes.keys().copied().collect();
        for owner in owners {
            let ids: Vec<(String, String)> = state.scopes[&owner]
                .records
                .iter()
                .filter(|(_, record)| record.deleted.is_none() && push::policy_refuses(&state, owner, &record.kind))
                .map(|(key, _)| key.clone())
                .collect();
            for key in ids {
                state.end_record(owner, &key, DeletedReason::Policy);
            }
        }
    }

    // A record no check of this server's would take, as another build or a hostile server wrote it.
    pub fn plant(&self, owner: ScopeOwner, kind: tablepro_records::Kind, record_id: &str, fields: Value) {
        let mut state = self.lock();
        let record = planted(&mut state, kind, record_id, fields);
        keep(&mut state, owner, record);
    }

    // A record of a kind this build does not know.
    pub fn plant_kind(&self, owner: ScopeOwner, kind: KindName, record_id: &str, fields: Value) {
        let mut state = self.lock();
        let mut record = planted(&mut state, tablepro_records::Kind::LibraryQuery, record_id, fields);
        record.kind = kind;
        keep(&mut state, owner, record);
    }

    // A server that deletes a record itself, with `user` as the person's own deletion would carry.
    pub fn delete_as_user(&self, owner: ScopeOwner, kind: &str, record_id: &str) {
        let mut state = self.lock();
        let revision = state.take_revision();
        let (now, epoch) = (state.clock_us, state.epoch());
        if let Some(record) = state
            .scopes
            .get_mut(&owner)
            .and_then(|data| data.records.get_mut(&(kind.to_owned(), record_id.to_owned())))
        {
            record.version += 1;
            record.revision = revision;
            record.written_epoch = epoch;
            record.write_tag = *Uuid::new_v4().as_bytes();
            record.deleted = Some(DeletedReason::User);
            record.fields = None;
            record.updated_at_us = now;
        }
    }

    // 0114's migration: every record of the account's personal scope but the key objects goes, tombstones included.
    pub fn purge_personal(&self, account: AccountId) {
        if let Some(data) = self.lock().scopes.get_mut(&ScopeOwner::Personal(account)) {
            data.records.retain(|(kind, _), _| kind.starts_with("key."));
        }
    }

    pub fn stored(&self, owner: ScopeOwner, kind: &str, record_id: &str) -> Option<StoredRecord> {
        self.lock()
            .scopes
            .get(&owner)
            .and_then(|data| data.records.get(&(kind.to_owned(), record_id.to_owned())))
            .cloned()
    }

    pub fn records(&self, owner: ScopeOwner) -> Vec<StoredRecord> {
        self.lock()
            .scopes
            .get(&owner)
            .map(|data| data.records.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn horizon(&self, owner: ScopeOwner) -> u64 {
        self.lock().scopes.get(&owner).map_or(0, ScopeData::horizon)
    }

    pub fn stop_reports(&self, team: TeamId) -> Vec<StopReport> {
        self.lock()
            .stopped
            .iter()
            .filter(|((reported, _), _)| *reported == team)
            .map(|(_, report)| report.clone())
            .collect()
    }
}

// One device's sign-in against the server: its account and device row.
#[derive(Debug, Clone)]
pub struct FakeClient {
    pub(crate) server: Arc<FakeServer>,
    pub account: AccountId,
    pub device_row: DeviceRowId,
    // Each call carries `TablePro-Sealed-Records: 1`, as every build since 0114's does.
    pub sealed_header: bool,
    // Each call carries `TablePro-Sealed-Library: 1`, as every build since 0152's does.
    pub library_header: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Approval {
    NoProof,
    Unapproved,
    Approved,
}

impl FakeClient {
    pub fn server(&self) -> &Arc<FakeServer> {
        &self.server
    }

    // A build before 0114, which sends no `TablePro-Sealed-Records`.
    #[must_use]
    pub fn without_sealed_header(mut self) -> Self {
        self.sealed_header = false;
        self
    }

    // A build before 0152, which sends no `TablePro-Sealed-Library`.
    #[must_use]
    pub fn without_library_header(mut self) -> Self {
        self.library_header = false;
        self
    }

    // The checks every call makes first: injected failures, a removed row, a seat in a team.
    pub(crate) fn admit(&self, state: &mut State, scope: Option<ScopeName>) -> Result<(), TransportError> {
        if !state.fail_next.is_empty() {
            return Err(state.fail_next.remove(0));
        }
        if state.removed_rows.contains(&self.device_row) {
            return Err(TransportError::DeviceRemoved);
        }
        if let Some(ScopeName::Team(team)) = scope {
            let data = state.teams.get(&team).ok_or(TransportError::NotFound)?;
            if !data.members.contains_key(&self.account) {
                return Err(TransportError::SeatRequired);
            }
            if !self.serves(data) {
                return Err(TransportError::NotFound);
            }
        }
        Ok(())
    }

    // An app that cannot read sealed items does not see a team that has them (0152).
    pub(crate) fn serves(&self, team: &Team) -> bool {
        !team.unlisted && (self.library_header || !team.seals())
    }

    pub(crate) fn approval(&self, state: &State, proof: &Proof) -> Approval {
        match proof {
            Proof::None => Approval::NoProof,
            Proof::Dpop(key) => {
                let held = state.approved_dsk(&self.device_row);
                let public = key.0.public().ok().map(|public| public.0);
                if held.is_some() && held == public {
                    Approval::Approved
                } else {
                    Approval::Unapproved
                }
            }
        }
    }

    pub(crate) fn role(&self, state: &State, scope: ScopeName) -> Option<Role> {
        match scope {
            ScopeName::Team(team) => state
                .teams
                .get(&team)
                .and_then(|data| data.members.get(&self.account))
                .copied(),
            ScopeName::Personal | ScopeName::History => None,
        }
    }
}
