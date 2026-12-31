// What an app asks of a team's encryption (0152, Turning it on): whether the team is encrypted and why this account sees
// nothing of it, what stands in the way of turning it on, the conversion with the items the owner decides on, and what a
// restore or a key restart leaves to the person.

use tablepro_keys::encoding::AccountId;
use tablepro_storage::TeamLibraryKind;

use super::ids::KindName;
use super::team_library::TeamItemRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamEncryption {
    // The server has no encrypted libraries, or its admin keeps turning on closed.
    Unavailable,
    Off { required_after_ms: Option<i64> },
    Sealing,
    Sealed,
    // This device knows the team as encrypted and the server says otherwise, as after a restore.
    Undone,
    ServerTooOld,
}

// Why this account opens or sends none of the team's items now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamAccess {
    Ready,
    WaitingForConfirmation,
    NoTeamKey,
    // The account never set up its own keys.
    NoAccountKeys,
    // A license key sign-in, which holds no key.
    SignInNeeded,
    ApprovalNeeded,
    // The items show and edits wait.
    RotationDue,
    RestartHeld,
    // The items show and edits wait: this device could not check the team's current key. A device of its owner or an
    // admin has to put it back or confirm this one again.
    KeyStopped,
    // Edits wait: the team's next key is there, and it hangs on someone whose words this person has to compare first. The
    // items show where this device opens the current key. A vault's `VaultKey` names them, as `KeysChanged` or
    // `WordsDiffer`.
    CompareWords,
    // As above for good: this device takes no new key of the team (0056, After a restore).
    KeyEnded,
    // A key this account needs is of a suite this build does not know: items it opens still show, and edits wait for an
    // update (0051, Key suites).
    UpdateNeeded,
    // `RotationDue` that no sync finishes: it waits for a holder whose newest certificate this build cannot
    // read, or for the person to confirm one again (0108).
    RotationBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamNamedItem {
    pub item: TeamItemRef,
    pub name: Option<String>,
}

// Any one keeps the start from being taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamEncryptionBlocker {
    NotHolder,
    RotationDue,
    StoppedDevice,
    UnsentEdits { count: u32 },
    OpenConflicts { count: u32 },
    TooLarge { items: Vec<TeamNamedItem> },
    // One a newer server names.
    Unknown { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamRiskReason {
    NoKeys,
    NotConfirmed,
    LicenseKey,
    OldApp,
    Unknown { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRiskDevice {
    pub device: String,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub app_version: Option<String>,
    pub last_seen_ms: Option<i64>,
}

// Someone who loses the library until they act. The start is taken only with everyone listed acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamPersonAtRisk {
    pub account: AccountId,
    pub reasons: Vec<TeamRiskReason>,
    pub devices: Vec<TeamRiskDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamEncryptionReadiness {
    pub state: TeamEncryption,
    pub unsealed: u32,
    pub blockers: Vec<TeamEncryptionBlocker>,
    pub people: Vec<TeamPersonAtRisk>,
    // This account is the only one that holds the team key, so a second holder is worth confirming first.
    pub sole_holder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamConversionPhase {
    Converting,
    // Also a conversion another run or device started, until this one resumes it.
    Paused,
    WaitingForDecisions,
    WaitingForNetwork,
    // Tried again on the next pass, but for a conversion that stalled; the code says what it met.
    Failed { code: String },
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamConversion {
    pub phase: TeamConversionPhase,
    // Since this device started or resumed.
    pub done: u32,
    // `done` and what is left. It grows when a teammate's old copy adds a row, and is 0 until the server first said.
    pub total: u32,
    pub undecided: Vec<TeamUndecidedItem>,
}

impl TeamConversion {
    pub const fn paused(total: u32) -> Self {
        Self {
            phase: TeamConversionPhase::Paused,
            done: 0,
            total,
            undecided: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamUndecidedReason {
    // Its id differs from another item's only in case; only Remove settles it.
    SameId,
    // The owner refused it, or a value of it, on this device. Keep decides for the team alone and approves nothing here.
    NotApplied,
    // As above, with the question still open.
    WaitingForApproval,
    // The connection goes elsewhere than this device's copy of it.
    NewDestination,
    // The server's copy is not the one this device has.
    Changed,
    NotOnThisDevice,
    // This device knew the item and kept no copy of it, as after the team went away and came back.
    NoLocalCopy,
    // It has the form of an encrypted item and does not open.
    Unreadable,
    // The server or a limit refused it encrypted. Keep does nothing; Resume tries again, and an edit or Remove settles it.
    Refused { code: String },
}

// What the owner vouches for to the whole team with Keep, read from the served copy. Never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamUndecidedItem {
    // As the server names it, which may be a kind this build does not know.
    pub kind: KindName,
    pub library_kind: Option<TeamLibraryKind>,
    pub id: String,
    // The exact copy shown.
    pub digest: String,
    pub name: Option<String>,
    pub connection: Option<TeamConnectionShown>,
    pub query: Option<String>,
    // Every other member the copy sets.
    pub others: Vec<TeamMemberShown>,
    // This device has the connection with another destination, whatever `reason` says.
    pub destination_changed: bool,
    pub reason: TeamUndecidedReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TeamConnectionShown {
    pub engine: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub database: Option<String>,
    pub username: Option<String>,
    pub ssh_host: Option<String>,
    pub tunnel_command: Option<String>,
    pub startup_commands: Option<String>,
}

// `path` names the member as the item nests it, as `sshConfig.port`. A member whose name reads as a secret's has no
// value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMemberShown {
    pub path: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamItemDecision {
    pub kind: KindName,
    pub id: String,
    pub digest: String,
    pub keep: bool,
}

// What a team key restart with no holder of the old key keeps and loses, against the server's rows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TeamRestartPreview {
    // Items this device sends again under the new key.
    pub local_items: u32,
    // Of those, the ones someone changed since this device's copy: their change is lost.
    pub newer_on_server: u32,
    // Rows with no copy here, which nobody can open again.
    pub only_on_server: u32,
}
