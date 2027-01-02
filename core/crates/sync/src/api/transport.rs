use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_keys::keys::Ed25519Seed;
use tablepro_records::Kind;

use super::events::{EventStream, NoStream};
use super::history::KeptCopy;
use super::ids::{ChangeTag, Cursor, DeviceRowId, EpochId, IdempotencyKey, KindName, ScopeName};
use super::key_flows::VaultMaker;
use super::scopes::{LibraryState, Role, ScopesAnswer};
use super::team_encryption::TeamRiskDevice;
use super::vaults::{TeamVaults, Vault, VaultRefusal};
use crate::live::{Follow, LiveTransport};

// What both providers do under the engine (0054, Transports): pull a page from a cursor and push a batch, with an
// answer per change. The service transport speaks `/v2/sync` over the generated client; the CloudKit one maps these to
// `CloudKitTransport` calls.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError>;

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError>;
}

// The service's calls beyond pull and push (0051, Protocol; Keys on the wire; Teams; Lifecycle and audit).
#[async_trait]
pub trait ServiceTransport: Transport {
    // `GET /v2/sync/scopes`, with `If-None-Match` from the last body's ETag.
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError>;

    // Sign Out's `DELETE /v2/sync/key-device`: no body, no idempotency key, a fresh proof on every try. 204 whatever
    // the key changed.
    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError>;

    // `PUT /v2/sync/scopes/{team}/stopped` with the version the device stopped at.
    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError>;

    // `DELETE /v2/sync/scopes/{team}/stopped`.
    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError>;

    // The apps' removal of a device row of an account with keys: `DELETE /v2/devices/{id}` with a proof from an
    // approved device, which needs a fresh step-up (0051, Removals). `expected` goes as `If-Key-Device`: the key
    // device the caller read the row holding, None for none. A row that holds another answers `KeyDeviceChanged`
    // and nothing changes.
    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError>;

    // `GET /v2/devices`, every page: the account's rows that hold a key device. A removed row is not listed and a
    // signed-out one holds none, so a key device on no row is never kept by a rotation (0056, Removing a device).
    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError>;

    // `GET /v2/sync/events` (0159), once its first comment came. The time given runs from the request, with the token
    // already in hand. With `follow`, it also has the batches and cursor messages of those queries (0164). A sign-in
    // has one stream, so to follow another query is to open it again.
    async fn events(
        &self,
        first_comment_within: Duration,
        follow: Option<Follow>,
    ) -> Result<Box<dyn EventStream>, NoStream> {
        let _ = (first_comment_within, follow);
        Err(NoStream::Refused(TransportError::NotFound))
    }

    // The calls of a live session (0164). None from a transport that has none.
    fn live(self: Arc<Self>) -> Option<Arc<dyn LiveTransport>> {
        None
    }

    // Who made each vault `GET /v2/sync/teams/{team}/vaults` lists (0163). `not_found` from a server that keeps vaults
    // closed to the team.
    async fn vault_makers(&self, team: TeamId) -> Result<Vec<(TeamId, VaultMaker)>, TransportError> {
        let _ = team;
        Err(TransportError::NotFound)
    }

    // The same list as an app shows it (0160).
    async fn vaults(&self, team: TeamId) -> Result<TeamVaults, TransportError> {
        let _ = team;
        Err(TransportError::NotFound)
    }

    // `POST /v2/sync/teams/{team}/vaults`. The same key and name answer the vault the first call made.
    async fn create_vault(
        &self,
        team: TeamId,
        name: String,
        key: IdempotencyKey,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let _ = (team, name, key, proof);
        Err(TransportError::NotFound)
    }

    // `PATCH /v2/sync/vaults/{vault}`.
    async fn rename_vault(&self, vault: TeamId, name: String, proof: DpopKey) -> Result<Vault, TransportError> {
        let _ = (vault, name, proof);
        Err(TransportError::NotFound)
    }

    // `PUT /v2/sync/vaults/{vault}/people/{account}`, for someone new and for another role.
    async fn put_vault_person(
        &self,
        vault: TeamId,
        account: AccountId,
        role: Role,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let _ = (vault, account, role, proof);
        Err(TransportError::NotFound)
    }

    // `DELETE /v2/sync/vaults/{vault}/people/{account}`. An account with no keys leaves without a proof.
    async fn remove_vault_person(&self, vault: TeamId, account: AccountId, proof: Proof) -> Result<(), TransportError> {
        let _ = (vault, account, proof);
        Err(TransportError::NotFound)
    }

    // `DELETE /v2/sync/vaults/{vault}`, which needs a fresh step-up unless the vault is unused.
    async fn delete_vault(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let _ = (vault, proof);
        Err(TransportError::NotFound)
    }

    // `GET /v2/sync/scopes/{vault}/records/{kind}/{id}/versions`, newest first (0161).
    async fn record_versions(&self, vault: TeamId, kind: Kind, id: String) -> Result<Vec<KeptCopy>, TransportError> {
        let _ = (vault, kind, id);
        Err(TransportError::NotFound)
    }

    // `DELETE` on the same path. The item stays.
    async fn clear_record_versions(
        &self,
        vault: TeamId,
        kind: Kind,
        id: String,
        proof: DpopKey,
    ) -> Result<(), TransportError> {
        let _ = (vault, kind, id, proof);
        Err(TransportError::NotFound)
    }

    async fn clear_vault_versions(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let _ = (vault, proof);
        Err(TransportError::NotFound)
    }

    // `GET /v2/sync/scopes/{team}/library`, for the team's owner (0152, Turning it on).
    async fn library(&self, team: TeamId, proof: DpopKey) -> Result<LibraryReadiness, TransportError> {
        let _ = (team, proof);
        Err(TransportError::NotFound)
    }

    // `POST /v2/sync/scopes/{team}/library/seal`, which needs a fresh step-up and takes no idempotency key: a team
    // already encrypted answers its state and nothing changes.
    async fn seal_library(
        &self,
        team: TeamId,
        marker: Value,
        acknowledged: Vec<AccountId>,
        proof: DpopKey,
    ) -> Result<LibrarySeal, TransportError> {
        let _ = (team, marker, acknowledged, proof);
        Err(TransportError::NotFound)
    }
}

// Where the server says a team's conversion stands. Live rows up to `sealed_from` are still to convert, whatever they
// look like; None but while `sealing`. The number names what the server wants, never what may go up unasked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibrarySeal {
    pub state: LibraryState,
    pub sealed_from: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryReadiness {
    pub seal: LibrarySeal,
    pub unsealed: u64,
    // The server's codes, one this build does not know included.
    pub blockers: Vec<String>,
    pub people: Vec<LibraryPerson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryPerson {
    pub account: AccountId,
    pub reasons: Vec<String>,
    pub devices: Vec<TeamRiskDevice>,
}

// The key device a removal cleared, as the server read it under the row's lock (`Key-Device`), None for none. A server
// from before that header, 0.3.0 and older, says nothing and took no `If-Key-Device` either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearedKeyDevice {
    Said(Option<KeyDeviceId>),
    NotSaid,
}

// A device row of the account and the key device it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowKeyDevice {
    pub device: DeviceRowId,
    pub key_device: KeyDeviceId,
}

// The device signing key a DPoP proof is signed with (0051, Whose key the proof carries). Which DSK that is depends on
// the call, so the caller names it.
#[derive(Clone)]
pub struct DpopKey(pub std::sync::Arc<Ed25519Seed>);

impl fmt::Debug for DpopKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DpopKey(redacted)")
    }
}

impl PartialEq for DpopKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.expose() == other.0.expose()
    }
}

// A team plaintext read or write carries no proof; every personal or history call and every key-object or envelope
// write does (0051, DPoP).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Proof {
    #[default]
    None,
    Dpop(DpopKey),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PullRequest {
    pub scope: ScopeName,
    // None takes a snapshot.
    pub cursor: Option<Cursor>,
    // At most 500 on the service; None takes the server's default.
    pub limit: Option<u32>,
    pub proof: Proof,
}

// A page of a pull. On the service a page with no records is caught up; on CloudKit `more` false is.
#[derive(Debug, Clone, PartialEq)]
pub struct PulledPage {
    pub records: Vec<PulledRecord>,
    // Where the next page starts. None on a scope with no records yet (0051, Scopes and records). On the history
    // scope's snapshot it pages older entries.
    pub cursor: Option<Cursor>,
    // The history scope's snapshot only: the changes after its mark (0051, Pull).
    pub changes_cursor: Option<Cursor>,
    pub caught_up: bool,
    // CloudKit names it changed but could not return; the engine fetches or holds them.
    pub unread: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PulledRecord {
    pub kind: KindName,
    pub record_id: String,
    pub tag: ChangeTag,
    // None on a tombstone, whose fields `/v2/sync` never sends.
    pub fields: Option<Value>,
    // The fields' JSON text exactly as served. A key object is parsed from it, so a duplicate member is refused
    // rather than collapsed (0051, Key object bodies). None on CloudKit and on a tombstone.
    pub fields_json: Option<String>,
    pub deleted: Option<DeletedReason>,
    // The service's columns; None on CloudKit.
    pub service: Option<ServiceMeta>,
}

// 0051, Pull: each record's server columns. Times are microseconds since the Unix epoch in UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceMeta {
    pub version: u64,
    pub revision: u64,
    pub epoch: EpochId,
    pub updated_at_us: i64,
    pub taken_at_us: i64,
    // A pending `key.reset`'s.
    pub held_until_us: Option<i64>,
    // A `key.request`'s.
    pub expires_at_us: Option<i64>,
    pub updated_by: Option<String>,
    pub updated_device: Option<DeviceRowId>,
    // A team record's writer, under the facade's rule for the caller's role.
    pub updated_by_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeletedReason {
    // A client deleted it; a device deletes its copy under the conflict rules.
    User,
    // A policy job tombstoned it; a device keeps its copy (0051, Tombstones).
    Policy,
}

impl DeletedReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Policy => "policy",
        }
    }
}

// One push: every change judged on its own, except a change set, which applies whole or not at all (0051, Push).
#[derive(Debug, Clone, PartialEq)]
pub struct PushBatch {
    pub scope: ScopeName,
    // The epoch the device holds; the service refuses another one whole with `epoch_changed`. None on CloudKit.
    pub epoch: Option<EpochId>,
    // A UUIDv4 per batch on the service, kept in the outbox until answered. None on CloudKit.
    pub idempotency_key: Option<IdempotencyKey>,
    pub changes: Vec<Change>,
    pub proof: Proof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: KindName,
    pub record_id: String,
    // None creates the record.
    pub base: Option<ChangeTag>,
    pub op: ChangeOp,
    // The server keeps the copy this replaces, however recent (0161). Only to one that lists `record_versions`: any other
    // refuses the whole push.
    pub keep_replaced: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChangeOp {
    // `patch` is the RFC 7396 merge patch from the base to `fields`, which the service applies; CloudKit sets the
    // top-level fields the patch names from `fields`. A create's patch is its fields.
    Write { fields: Value, patch: Value },
    // A team's unsealed row sealed as the server served it, by the owner while the team is being encrypted. The row
    // keeps its author and time (0152, Turning it on). Never on CloudKit.
    Convert { fields: Value },
    Delete,
}

// One answer per change, in the order sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushAnswer {
    pub outcomes: Vec<ChangeOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeOutcome {
    Applied {
        // None when the change wrote nothing and the server holds no such record, as a delete of an absent one.
        tag: Option<ChangeTag>,
        // The service's new version and revision.
        service: Option<AppliedStamp>,
    },
    // The stored record, or None when the server has no such record. The service names its tag and no fields, so the
    // device pulls; CloudKit's `serverRecordChanged` carries the copy, or none, when the engine fetches it by name.
    Conflict {
        stored: Option<StoredCopy>,
    },
    // CloudKit's `unknownItem`: a save rebuilt from system fields met no record.
    Gone,
    Rejected {
        code: RejectedCode,
    },
    // A CloudKit per-record failure the engine retries.
    Failed {
        code: i64,
        retry_after_ms: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedStamp {
    pub version: u64,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCopy {
    pub tag: ChangeTag,
    pub tombstone: bool,
    pub service: Option<StoredStamp>,
    // CloudKit's server copy, mapped to wire fields.
    pub fields: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredStamp {
    pub version: u64,
    pub revision: u64,
    pub epoch: EpochId,
}

// 0051's rejected codes, one per change.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RejectedCode {
    BadKind,
    BadRecordId,
    BadValue,
    SecretKey,
    TooLarge,
    KindNotInScope,
    Role,
    Policy,
    CreateOnly,
    WriterBound,
    RequestPending,
    RequestClosed,
    ResetHeld,
    KeyDependency,
    ChangeSet,
    TeamFull,
    IdCaseCollision,
    BadStatement,
    KeyVersionStale,
    KeyVersionUnknown,
    RotationDue,
    QuotaExceeded,
    // 0114: a personal data kind that is not a sealed body, a delete of one, or a push without
    // `TablePro-Sealed-Records`. 0152: the same of a team item once the team's library is encrypted.
    SealedRequired,
    // 0152: a sealed item, or the marker, in a team whose library is not encrypted.
    LibraryNotSealed,
    // A code a newer server sends that this build does not know.
    Other(String),
}

const REJECTED: [(RejectedCode, &str); 24] = [
    (RejectedCode::BadKind, "bad_kind"),
    (RejectedCode::BadRecordId, "bad_record_id"),
    (RejectedCode::BadValue, "bad_value"),
    (RejectedCode::SecretKey, "secret_key"),
    (RejectedCode::TooLarge, "too_large"),
    (RejectedCode::KindNotInScope, "kind_not_in_scope"),
    (RejectedCode::Role, "role"),
    (RejectedCode::Policy, "policy"),
    (RejectedCode::CreateOnly, "create_only"),
    (RejectedCode::WriterBound, "writer_bound"),
    (RejectedCode::RequestPending, "request_pending"),
    (RejectedCode::RequestClosed, "request_closed"),
    (RejectedCode::ResetHeld, "reset_held"),
    (RejectedCode::KeyDependency, "key_dependency"),
    (RejectedCode::ChangeSet, "change_set"),
    (RejectedCode::TeamFull, "team_full"),
    (RejectedCode::IdCaseCollision, "id_case_collision"),
    (RejectedCode::BadStatement, "bad_statement"),
    (RejectedCode::KeyVersionStale, "key_version_stale"),
    (RejectedCode::KeyVersionUnknown, "key_version_unknown"),
    (RejectedCode::RotationDue, "rotation_due"),
    (RejectedCode::QuotaExceeded, "quota_exceeded"),
    (RejectedCode::SealedRequired, "sealed_required"),
    (RejectedCode::LibraryNotSealed, "library_not_sealed"),
];

impl RejectedCode {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Other(code) => code,
            known => REJECTED
                .iter()
                .find(|(code, _)| code == known)
                .map_or("unknown", |(_, name)| name),
        }
    }

    pub fn parse(text: &str) -> Self {
        REJECTED
            .iter()
            .find(|(_, name)| *name == text)
            .map_or_else(|| Self::Other(text.to_owned()), |(code, _)| code.clone())
    }
}

// RFC 9470's challenge: `insufficient_user_authentication` with the methods and the age the call needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StepUpChallenge {
    pub acr_values: Vec<String>,
    pub max_age_secs: u64,
}

// A whole call refused or not made (0051, Whole-request refusals), and the transport's own failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    // The server asked for its nonce and the transport's retry with it was refused again.
    #[error("the server wants its DPoP nonce")]
    UseDpopNonce,
    #[error("the account lacks the feature")]
    FeatureRequired,
    #[error("the account has no seat in the team")]
    SeatRequired,
    #[error("the license is past grace")]
    LicenseExpired,
    // The device locks: it stops syncing, keeps its keys and cancels nothing (0056).
    #[error("this device's row was removed")]
    DeviceRemoved,
    #[error("the call needs a fresh step-up")]
    StepUpRequired(StepUpChallenge),
    #[error("this device is not approved for the call")]
    DeviceNotApproved,
    #[error("the sign-in came from a license key, not an interactive sign-in")]
    InteractiveSignInRequired,
    #[error("the scope is not reachable")]
    NotFound,
    #[error("the server refused the change of a vault: {}", .0.code())]
    Vault(VaultRefusal),
    #[error("the same idempotency key is still running")]
    IdempotencyInProgress,
    #[error("the request was malformed")]
    ValidationFailed,
    // Take a snapshot, and refill when the epoch changed (0051, Pull).
    #[error("the cursor expired")]
    CursorExpired,
    #[error("the server is in another epoch")]
    EpochChanged,
    #[error("the idempotency key was used with another body")]
    IdempotencyMismatch,
    #[error("rate limited")]
    RateLimited { retry_after_ms: Option<u64> },
    // 503: backed off as a 429 is, honoring `Retry-After`.
    #[error("the server cannot run its restore check")]
    RestoreCheckUnavailable { retry_after_ms: Option<u64> },
    // `GET /v2/sync/scopes` answered 404: the server has no `/v2/sync` (0051, Releases).
    #[error("the server is too old for TablePro Sync")]
    ServerTooOld,
    // 412 `key_device_changed`: the row holds another key device than the removal expected, and stays.
    #[error("the device row holds another key device")]
    KeyDeviceChanged,
    #[error("not signed in")]
    SignedOut,
    #[error("the network failed: {detail}")]
    Network { detail: String },
    // Another status or problem code, as the server sent it.
    #[error("the server answered {status} {code}")]
    Server {
        status: u16,
        code: String,
        retry_after_ms: Option<u64>,
    },
}

impl TransportError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UseDpopNonce => "sync.use_dpop_nonce",
            Self::FeatureRequired => "sync.feature_required",
            Self::SeatRequired => "sync.seat_required",
            Self::LicenseExpired => "sync.license_expired",
            Self::DeviceRemoved => "sync.device_removed",
            Self::StepUpRequired(_) => "sync.step_up_required",
            Self::DeviceNotApproved => "sync.device_not_approved",
            Self::InteractiveSignInRequired => "sync.interactive_sign_in_required",
            Self::NotFound => "sync.not_found",
            Self::Vault(refusal) => refusal.code(),
            Self::IdempotencyInProgress => "sync.idempotency_in_progress",
            Self::ValidationFailed => "sync.validation_failed",
            Self::CursorExpired => "sync.cursor_expired",
            Self::EpochChanged => "sync.epoch_changed",
            Self::IdempotencyMismatch => "sync.idempotency_mismatch",
            Self::RateLimited { .. } => "sync.rate_limited",
            Self::RestoreCheckUnavailable { .. } => "sync.restore_check_unavailable",
            Self::ServerTooOld => "sync.server_too_old",
            Self::KeyDeviceChanged => "sync.key_device_changed",
            Self::SignedOut => "sync.signed_out",
            Self::Network { .. } => "sync.network",
            Self::Server { .. } => "sync.server",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rejected_code_reads_back_as_itself() {
        for (code, name) in REJECTED {
            assert_eq!(code.as_str(), name);
            assert_eq!(RejectedCode::parse(name), code);
        }
        assert_eq!(
            RejectedCode::parse("new_code"),
            RejectedCode::Other("new_code".to_owned())
        );
        assert_eq!(RejectedCode::Other("new_code".to_owned()).as_str(), "new_code");
    }
}
