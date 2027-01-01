use tablepro_keys::KeysError;

use super::cloudkit::CloudKitFailure;
use super::device_store::DeviceStoreError;
use super::key_flows::LockCause;
use super::transport::{RejectedCode, TransportError};

// Every sync error with a stable `code()` (core/AGENTS.md, Rules). The keys' codes pass through as 0056 gives
// them; the server's refusals carry 0051's code under `sync.`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    // A contract whose lane has not filled it yet. Nothing ships while one answers this.
    #[error("{what} is not built yet")]
    Unimplemented { what: &'static str },
    #[error("malformed {what}")]
    Malformed { what: &'static str },
    #[error(transparent)]
    Keys(#[from] KeysError),
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error(transparent)]
    CloudKit(#[from] CloudKitFailure),
    #[error(transparent)]
    DeviceStore(#[from] DeviceStoreError),
    #[error(transparent)]
    State(#[from] StateError),
    #[error(transparent)]
    Adapter(#[from] AdapterError),
    #[error(transparent)]
    TeamLibrary(#[from] super::team_library::TeamLibraryError),
    // A flow's change set or write was refused, with the change's code (0051, Push).
    #[error("the server refused the change: {}", code.as_str())]
    Rejected { code: RejectedCode },
    // The device keeps its keys and syncs nothing personal until it is approved again (0056, A locked device).
    #[error("this device is locked: {cause:?}")]
    Locked { cause: LockCause },
    // The two groups of the recovery key typed back do not match what was shown (0056, The recovery key).
    #[error("the recovery key was typed back wrong")]
    TypedBackWrong,
    // A recovery key that reads as one but is not the account's current R: another account's, or one a replace
    // retired (0102).
    #[error("the recovery key is not this account's current one")]
    WrongRecoveryKey,
    // A restore took the server's copy of the account's keys back below the ones this device read, so a key change here
    // names a version the server does not take. A device that holds them puts them back, or a new sign-in reads what the
    // server has (0051, After a restore).
    #[error("the server lost the account's newest keys in a restore")]
    KeysNotRestored,
    // A key device a flow was asked to take as lost is still held by a device row, which goes first (0102).
    #[error("a device row still holds that key device")]
    KeyDeviceHeld,
    // This device's earlier account change, never answered until now, applied first; nothing new started (0102).
    #[error("an earlier account change of this device applied first")]
    EarlierChangeApplied,
    // A draft, review or session this service does not hold, or no longer holds.
    #[error("no such {what}")]
    Unknown { what: &'static str },
    // The call needs an approved device, a device store or keys this device does not hold.
    #[error("this device cannot {what} now")]
    NotAllowed { what: &'static str },
    // A team call before this device read what it acts on: the roster in the epoch it syncs the team in, or who holds
    // the key. The next pass of the team reads it (0051, `members`).
    #[error("this device has not read the team's {what} yet")]
    TeamNotRead { what: &'static str },
    // A confirmation that adds nobody, in a team whose key has to change before anyone is added (0108).
    #[error("the team's key has to change before anyone else is confirmed here")]
    TeamKeyChangeFirst,
    // The person was compared here under another name or email, or before this device kept them, so the words have to be
    // compared again (0160).
    #[error("this person was compared under another name")]
    NameChanged,
    // Taking this person out of a vault may leave nobody with its key, and the person wasn't asked yet (0160).
    #[error("taking this person out may leave nobody with the vault's key")]
    VaultKeyAtRisk,
    // An approval or a conflict a pull changed since the person was shown it: nothing is decided, and the app shows
    // it again (0066, Rules).
    #[error("the {what} changed since it was shown")]
    Changed { what: &'static str },
    #[error("the call was cancelled")]
    Cancelled,
    // A move between providers stopped before every personal record went up; it goes on from there when called again,
    // and the provider it left stays stopped (0054, Moving between providers).
    #[error("the move between providers is not finished")]
    MoveIncomplete,
}

impl SyncError {
    pub const fn unimplemented(what: &'static str) -> Self {
        Self::Unimplemented { what }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Unimplemented { .. } => "sync.unimplemented",
            Self::Malformed { .. } => "sync.malformed",
            Self::Keys(error) => error.code(),
            Self::Transport(error) => error.code(),
            Self::CloudKit(failure) => failure.code(),
            Self::DeviceStore(error) => error.code(),
            Self::State(error) => error.code(),
            Self::Adapter(error) => error.code(),
            Self::TeamLibrary(error) => error.code(),
            Self::Rejected { .. } => "sync.rejected",
            // Approving the device again would not help.
            Self::Locked {
                cause: LockCause::UpdateNeeded,
            } => "sync.update_needed",
            Self::Locked { .. } => "sync.locked",
            Self::TypedBackWrong => "sync.typed_back_wrong",
            Self::WrongRecoveryKey => "sync.wrong_recovery_key",
            Self::KeysNotRestored => "sync.keys_not_restored",
            Self::KeyDeviceHeld => "sync.key_device_held",
            Self::EarlierChangeApplied => "sync.earlier_change_applied",
            Self::Unknown { .. } => "sync.unknown",
            Self::NotAllowed { .. } => "sync.not_allowed",
            Self::TeamNotRead { .. } => "sync.team_not_read",
            Self::TeamKeyChangeFirst => "sync.team_key_change_first",
            Self::NameChanged => "sync.name_changed",
            Self::VaultKeyAtRisk => "sync.vault_key_at_risk",
            Self::Changed { .. } => "sync.changed",
            Self::Cancelled => "sync.cancelled",
            Self::MoveIncomplete => "sync.move_incomplete",
        }
    }
}

// The state file's own failures (0054, The state file; Integrity and freshness).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
    // The file was made for another provider, server, account or device.
    #[error("the state file belongs to another identity")]
    WrongIdentity,
    // The state MAC does not verify: the file is refused.
    #[error("the state file's MAC does not verify")]
    Integrity,
    // A newer build wrote the file in a format this build cannot read; the file is kept as it is (0105).
    #[error("a newer build's state file")]
    NewerFormat,
    // A pending anchor entry could not be settled, so no commit may start (0054, A commit writes its anchor).
    #[error("the anchor has a pending entry that cannot be settled")]
    AnchorUnsettled,
    // Another process holds the state file's lock (0054, Scheduling).
    #[error("another process holds the state file")]
    Busy,
    #[error("the state file failed: {detail}")]
    Io { detail: String },
}

impl StateError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::WrongIdentity => "sync.state.wrong_identity",
            Self::Integrity => "sync.state.integrity",
            Self::NewerFormat => "sync.state.newer_format",
            Self::AnchorUnsettled => "sync.state.anchor_unsettled",
            Self::Busy => "sync.state.busy",
            Self::Io { .. } => "sync.state.io",
        }
    }
}

// A record adapter's failures, over the store it reads and writes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    #[error("the {store} store failed: {detail}")]
    Store { store: String, detail: String },
    // A record whose fields this build cannot read; the engine holds it by id (0054, Rules for both providers).
    #[error("the record cannot be read: {detail}")]
    Unreadable { detail: String },
    // The host's settings call failed.
    #[error("the host's settings failed: {detail}")]
    Host { detail: String },
}

// Also the status problem of a pass that held a record its store refused to keep.
pub(crate) const UNREADABLE: &str = "sync.adapter.unreadable";

impl AdapterError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Store { .. } => "sync.adapter.store",
            Self::Unreadable { .. } => UNREADABLE,
            Self::Host { .. } => "sync.adapter.host",
        }
    }
}
