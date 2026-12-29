use std::sync::Arc;

use tablepro_session::runtime::Tasks;
use tablepro_sync::SyncError;
use tablepro_sync::api::{CloudKitFailure, KindName, TransportError};
use tablepro_sync_host::SyncHost;
use tablepro_sync_host::service::Call;

use super::keys::LockCauseTag;
use super::service_records::{categories_arg, digest_arg, record_arg};
use crate::account::SyncProviderTag;
use crate::error::CoreError;
use crate::runtime::on_runtime;

// The typed fields a sync refusal carries, which the app acts on: RFC 9470's challenge to step up and retry, a
// `Retry-After`, the rejected change's own code (0051, Push), and why the device locked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncFailureInfo {
    StepUp { acr_values: Vec<String>, max_age_secs: u64 },
    RetryAfter { ms: u64 },
    Rejected { code: String },
    Locked { cause: LockCauseTag },
}

fn failure_info(error: &SyncError) -> Option<SyncFailureInfo> {
    match error {
        SyncError::Transport(TransportError::StepUpRequired(challenge)) => Some(SyncFailureInfo::StepUp {
            acr_values: challenge.acr_values.clone(),
            max_age_secs: challenge.max_age_secs,
        }),
        SyncError::Transport(
            TransportError::RateLimited { retry_after_ms }
            | TransportError::RestoreCheckUnavailable { retry_after_ms }
            | TransportError::Server { retry_after_ms, .. },
        )
        | SyncError::CloudKit(CloudKitFailure::Throttled { retry_after_ms }) => {
            retry_after_ms.map(|ms| SyncFailureInfo::RetryAfter { ms })
        }
        SyncError::Rejected { code } => Some(SyncFailureInfo::Rejected {
            code: code.as_str().to_owned(),
        }),
        SyncError::Locked { cause } => Some(SyncFailureInfo::Locked { cause: (*cause).into() }),
        _ => None,
    }
}

impl From<SyncError> for CoreError {
    fn from(error: SyncError) -> Self {
        if error == SyncError::Cancelled {
            return Self::Cancelled;
        }
        let sync = failure_info(&error);
        // The challenge goes where an account step-up carries its own, so a host reads it from one place.
        let step_up = match &error {
            SyncError::Transport(TransportError::StepUpRequired(challenge)) => {
                Some(crate::account::StepUpChallengeInfo {
                    acr_values: challenge.acr_values.clone(),
                    max_age_secs: Some(challenge.max_age_secs),
                })
            }
            _ => None,
        };
        match Self::failed(error.code(), error.to_string()) {
            Self::Failed { mut info } => {
                info.sync = sync;
                info.step_up = step_up;
                Self::Failed { info }
            }
            cancelled @ Self::Cancelled => cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncPlatformTag {
    Macos,
    Ios,
    Linux,
    Windows,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncConfig {
    pub platform: SyncPlatformTag,
    // The provider for personal data that the app keeps (core ADR 0054, The provider key). Team scopes and the key
    // objects always use TablePro Sync.
    pub provider: SyncProviderTag,
    pub categories: SyncCategoriesArg,
    // The iCloud account whose state file this device used last, which `SyncService::icloud_account` gives the app to
    // keep; None on first use. A switch made while the app was closed deletes that account's file.
    #[uniffi(default = None)]
    pub icloud_account: Option<String>,
    // The TablePro Sync sign-in whose state file this device used last, as `SyncService::service_account` gave it;
    // None on first use. Another account or server then waits for Move my data or Start empty (core ADR 0054).
    #[uniffi(default = None)]
    pub service_account: Option<String>,
    // This device's id as the host keeps it, which names the SSH routes it publishes, so it clears only its own.
    #[uniffi(default = None)]
    pub route_publisher: Option<String>,
}

// The kinds turned off on this device, by their wire names, and the password switch.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct SyncCategoriesArg {
    pub off_kinds: Vec<String>,
    pub passwords: bool,
}

// Told that something changed, on a runtime thread. It only schedules a read on the app's own thread: no work, and
// nothing that blocks (core ADR 0002).
#[uniffi::export(callback_interface)]
pub trait SyncListener: Send + Sync {
    // `status`, the conflicts or the held records changed.
    fn status_changed(&self);

    // The key state, a session, a reset, a team's keys, the key notices or the requests waiting for approval changed.
    fn keys_changed(&self);

    // The values waiting for the person changed: a pull brought or cleared some, or a decision took some, so the app
    // reads `approvals` again.
    fn approvals_changed(&self);
}

// One per app, over the stores of the Core it was opened on and the sign-in it was given. The app closes it when it is
// done with it, at a sign-in change, a provider change and a quit; dropping it stops the engines too.
#[derive(uniffi::Object)]
pub struct SyncService {
    pub(crate) tasks: Tasks,
    pub(crate) config: SyncConfig,
    pub(crate) host: Arc<SyncHost>,
}

impl std::fmt::Debug for SyncService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncService")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncPhaseTag {
    Off,
    Unavailable,
    Idle,
    Syncing,
    Waiting { retry_in_ms: u64 },
    PullOnly,
    ZoneRemoved,
    NewIdentity,
    // Nothing else to do, with values waiting for the person: `approvals` lists them.
    NeedsApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncStatusInfo {
    pub provider: Option<SyncProviderTag>,
    pub phase: SyncPhaseTag,
    // When the last pass ended, whatever it ended in.
    pub last_pass_ms: Option<i64>,
    // When a pass last ended without an error, kept across launches: what an app shows as the last sync.
    pub last_synced_ms: Option<i64>,
    // The last pass's error code.
    pub problem: Option<String>,
    // Records with a value waiting for the person, the team scopes' included whatever the personal provider is.
    pub waiting_approvals: u32,
    pub conflicts: u32,
    pub held: u32,
    pub queued_changes: u32,
    pub unsynced: UnsyncedInfo,
}

// Pulled copies this device did not apply and its own changes kept here, by why; the app words each count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct UnsyncedInfo {
    pub changed_on_server: u32,
    // Sealed under a key version a rotation replaced since.
    pub replaced_keys: u32,
    pub older_copy: u32,
    pub unreadable: u32,
    // Held for a reason the core cannot name now.
    pub other: u32,
    pub too_large: u32,
    pub refused: u32,
}

// A scope as the server's last scopes body named it (core ADR 0051, Scopes; Policies). A switch is None where the scope
// carries none; `writable` is false past grace or after a lapse, when only key-object writes are taken.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScopeStatusInfo {
    pub scope: String,
    pub writable: bool,
    pub personal_sync: Option<bool>,
    pub password_sync: Option<bool>,
    pub history_sync: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PassReasonTag {
    // A store the app keeps wrote, after the write landed.
    Journal,
    // `CKAccountChanged`, after the operations in flight were cancelled.
    AccountChanged,
    Launch,
    Foreground,
    NetworkBack,
    CloudKitPush,
    Person,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NewIdentityChoiceTag {
    MoveMyData,
    StartEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConflictChoiceTag {
    KeepMine,
    KeepTheirs,
}

// A synced record: its scope as the wire names it (`personal`, `history` or `team_...`), its kind and its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct SyncRecordRef {
    pub scope: String,
    pub kind: String,
    pub record_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MovePlanInfo {
    pub records: u64,
    // Local only and sample connections.
    pub local_connections: u64,
    // What a category this device turned off holds back, passwords included.
    pub turned_off: u64,
    pub secrets_to_seal: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MoveBackPlanInfo {
    pub icloud_deletions: u64,
}

// The changes the last account's file held unsent, for the Move my data or Start empty prompt, and the account the
// prompt is for, which the answer names back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewIdentityPlanInfo {
    pub unsent: u64,
    pub account: String,
}

// A record with values a pull brought that wait for the person (core ADR 0044, Fields a pull applies only with
// approval). `digest` names every value listed, as lower-case hex, and goes back with a decision on the whole record.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecordApprovalInfo {
    pub record: SyncRecordRef,
    // The record's name, else its settings category; None when it has neither.
    pub name: Option<String>,
    // The device holds no copy: the record lands once every value is approved, and a refusal keeps it off the device.
    pub new_record: bool,
    pub digest: String,
    pub fields: Vec<FieldApprovalInfo>,
}

// Values are JSON text. `field` is a JSON Pointer into the record. `current` is None when the device holds no value,
// `pulled` when the pull removes it. `digest` names the pulled value, as lower-case hex, and goes back with a decision
// on this value: one a pull changed since is not decided (core ADR 0066).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FieldApprovalInfo {
    pub field: String,
    pub current: Option<String>,
    pub pulled: Option<String>,
    pub digest: String,
}

// None is a deletion. `digest` names the conflict as listed, as lower-case hex, and goes back with the choice.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamConflictInfo {
    pub record: SyncRecordRef,
    pub fields: Vec<String>,
    pub mine: Option<String>,
    pub theirs: Option<String>,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HeldReasonTag {
    Unreadable,
    UnknownKind,
    AwaitingApproval,
    // This device is not approved yet, so it holds what it may not apply (core ADR 0056).
    AwaitingDeviceApproval,
    // Over 1 MiB, or a value the server's rules refuse, with the server's code.
    Refused { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HeldRecordInfo {
    pub record: SyncRecordRef,
    pub reason: HeldReasonTag,
}

impl SyncService {
    // A call the host began: its answer, or the rest run on the runtime, a move's once sync settled the moves it opened
    // with.
    pub(crate) async fn run<T, E>(&self, call: Call<T, E>) -> Result<T, CoreError>
    where
        T: Send + 'static,
        E: Into<CoreError> + 'static,
    {
        let rest = match call {
            Call::Done(answer) => return answer.map_err(Into::into),
            Call::Run(rest) => rest,
            Call::AfterSettle(settled, rest) => {
                settled.wait().await;
                rest
            }
        };
        on_runtime(&self.tasks, async move { rest.await.map_err(Into::into) }).await
    }
}

#[uniffi::export]
impl SyncService {
    pub fn status(&self) -> SyncStatusInfo {
        self.host.status().into()
    }

    // A pass of each engine that holds records here; the first failure is the answer, after every pass ran.
    pub async fn sync_now(&self, why: PassReasonTag) -> Result<(), CoreError> {
        self.run(self.host.sync_now(why.into())).await
    }

    // At once, for a pass the app asks for on its own; `sync_now` runs one now, past any retry delay. A network that came
    // back is told here, which also opens a new event stream (core ADR 0159).
    pub fn wake(&self, why: PassReasonTag) {
        self.host.wake(why.into());
    }

    // An iOS or Android app says each time it comes to the front or leaves it: TablePro Sync hears of a change at once
    // only while it is in front (core ADR 0159). Until the first call it is not. A desktop app never calls this.
    pub fn set_in_front(&self, in_front: bool) {
        self.host.set_in_front(in_front);
    }

    // Each running engine takes them; the iCloud engine reads a category turned on whole on its next fetch.
    pub async fn set_categories(&self, categories: SyncCategoriesArg) -> Result<(), CoreError> {
        let categories = categories_arg(&categories)?;
        self.run(self.host.set_categories(categories)).await
    }

    // A store the app still keeps wrote these records of `kind`, after its write landed (core ADR 0060).
    pub async fn record_host_changes(
        &self,
        kind: String,
        written: Vec<String>,
        deleted: Vec<String>,
    ) -> Result<(), CoreError> {
        let kind = KindName::parse(&kind)?
            .known()
            .ok_or(SyncError::Unknown { what: "kind" })?;
        self.host.record_host_changes(kind, written, deleted);
        Ok(())
    }

    // The engine whose file waits for the choice: TablePro Sync's after another account or server, whatever the
    // personal provider is now, else the personal provider's, as iCloud after another Apple ID.
    pub async fn plan_new_identity(&self) -> Result<NewIdentityPlanInfo, CoreError> {
        Ok(self.run(self.host.plan_new_identity()).await?.into())
    }

    // `account` is the plan's; an answer for another account than the one signed in now answers `sync.changed`.
    pub async fn choose_for_new_identity(
        &self,
        choice: NewIdentityChoiceTag,
        account: String,
    ) -> Result<(), CoreError> {
        self.run(self.host.choose_for_new_identity(choice.into(), account))
            .await
    }

    pub async fn upload_again(&self) -> Result<(), CoreError> {
        self.run(self.host.upload_again()).await
    }

    // One entry per record, the personal provider's first, then the team scopes'.
    pub async fn approvals(&self) -> Result<Vec<RecordApprovalInfo>, CoreError> {
        let approvals = self.run(self.host.approvals()).await?;
        Ok(approvals.into_iter().map(RecordApprovalInfo::from).collect())
    }

    // One value. `digest` is the field's, as `approvals` gave it; a pull that changed the value since answers
    // `sync.changed`. A refusal keeps the device's value, and the same pulled value is not asked again.
    pub async fn decide_approval(
        &self,
        record: SyncRecordRef,
        field: String,
        digest: String,
        approve: bool,
    ) -> Result<(), CoreError> {
        let (key, seen) = (record_arg(&record)?, digest_arg(&digest)?);
        self.run(self.host.decide_approval(key, field, seen, approve)).await
    }

    // Every value the record's entry listed. `digest` is the record's, as `approvals` gave it; a pull that changed any
    // of them since answers `sync.changed` and decides nothing. Approving a new record lands it before this returns.
    pub async fn decide_record_approval(
        &self,
        record: SyncRecordRef,
        digest: String,
        approve: bool,
    ) -> Result<(), CoreError> {
        let (key, seen) = (record_arg(&record)?, digest_arg(&digest)?);
        self.run(self.host.decide_record_approval(key, seen, approve)).await
    }

    // Team records meet in a conflict, and so do personal ones both sides changed while this device was off (0104). All
    // are TablePro Sync's, so with no sign-in there are none.
    pub async fn conflicts(&self) -> Result<Vec<TeamConflictInfo>, CoreError> {
        let conflicts = self.run(self.host.conflicts()).await?;
        Ok(conflicts.into_iter().map(TeamConflictInfo::from).collect())
    }

    // `digest` is the conflict's, as `conflicts` gave it; a pull that replaced the conflict since answers `sync.changed`.
    pub async fn resolve_conflict(
        &self,
        record: SyncRecordRef,
        digest: String,
        keep: ConflictChoiceTag,
    ) -> Result<(), CoreError> {
        let (key, seen) = (record_arg(&record)?, digest_arg(&digest)?);
        self.run(self.host.resolve_conflict(key, seen, keep.into())).await
    }

    pub async fn held_records(&self) -> Result<Vec<HeldRecordInfo>, CoreError> {
        let held = self.run(self.host.held_records()).await?;
        Ok(held.into_iter().map(HeldRecordInfo::from).collect())
    }

    // True while older entries remain on the server.
    pub async fn load_older_history(&self) -> Result<bool, CoreError> {
        self.run(self.host.load_older_history()).await
    }

    // The history entries this device keeps, its retention setting: a snapshot of the history scope takes that many,
    // newest first, and `load_older_history` pages back. None keeps every entry.
    pub fn set_history_window(&self, entries: Option<u32>) {
        self.host.set_history_window(entries);
    }

    // The scopes TablePro Sync's last scopes body named, for the server's policy switches; empty before its first
    // poll or while it does not run. `status_changed` follows a body that changed them.
    pub fn scope_statuses(&self) -> Vec<ScopeStatusInfo> {
        self.host
            .scope_statuses()
            .into_iter()
            .map(ScopeStatusInfo::from)
            .collect()
    }

    // The app awaits it as it quits: it returns once every write the app reported so far has marked the Swift sync
    // metadata the previous stable reads, and fails while the app refuses a mark (core ADR 0054, Downgrade mirror).
    pub async fn flush_legacy_marks(&self) -> Result<(), CoreError> {
        self.run(self.host.flush_legacy_marks()).await
    }

    // The app is done with the service: no pass runs from now on, the one in flight has ended when this returns, and no
    // engine starts again. iCloud's engine lets go of its state file at once, TablePro Sync's once the app lets go of
    // the service, which no scheduler holds any more, so a service opened next starts on them at once. A call that is
    // no pass, as Team Library's delete after a sign-out, still runs. Calling it again waits as the first does.
    pub async fn close(&self) -> Result<(), CoreError> {
        self.run(self.host.close()).await
    }

    // The iCloud account whose state file the device uses now, for the app to keep and pass back as
    // `SyncConfig::icloud_account` at the next launch.
    pub fn icloud_account(&self) -> Option<String> {
        self.host.icloud_account()
    }

    // The TablePro Sync sign-in whose state file the device uses now, for the app to keep and pass back as
    // `SyncConfig::service_account` at the next launch.
    pub fn service_account(&self) -> Option<String> {
        self.host.service_account()
    }
}
