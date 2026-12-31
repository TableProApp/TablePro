// The earlier copies of a vault's items, which the server keeps as a write replaces them (0161). Who wrote one, on which
// device and when are the server's word. What it says is sealed, so the server can't make it up without the vault's key.

use serde_json::Value;
use tablepro_keys::encoding::AccountId;

use super::ids::DeviceRowId;
use super::team_library::TeamItemRef;

pub const CAPABILITY: &str = "record_versions";

// A copy as the server gives it, still sealed.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptCopy {
    pub version: u64,
    // When this copy was written, not when it was replaced.
    pub written_at_ms: i64,
    // None once the account is deleted.
    pub writer: Option<AccountId>,
    pub writer_name: Option<String>,
    // None once the device's row is gone.
    pub device: Option<DeviceRowId>,
    pub fields: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryAccess {
    // The server keeps no versions, or the vault isn't encrypted or isn't this account's: an app shows nothing of it.
    Unavailable,
    // No server answered since the app started, as with no network.
    Unknown,
    Available { restores: bool, clears: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemVersion {
    pub version: u64,
    pub written_at_ms: i64,
    pub writer: Option<AccountId>,
    pub writer_name: Option<String>,
    pub device: Option<DeviceRowId>,
    pub content: VersionContent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VersionContent {
    // `digest` names what was opened, so a restore brings back that and nothing the server puts in its place later.
    Readable { digest: [u8; 32], fields: Value },
    // The item was deleted here and brought back since.
    Deleted,
    // It doesn't open as this item of this vault, or its revision doesn't fit its place among the others.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeletedItem {
    pub item: TeamItemRef,
    // As this device last had it. None when it never did.
    pub fields: Option<Value>,
}
