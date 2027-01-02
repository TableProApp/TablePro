// The end-to-end flows a person starts (core ADR 0056), over `tablepro_sync::api::KeyFlows`. Ids are upper-case
// UUID text, a team its scope name (`team_...`), which is the id `ProfileInfo.teams` gives it. A team's name comes
// from the profile and a member's name and email from the team's member list, which the server serves to owners and
// admins only, so each is None where the account cannot read it.

use std::future::Future;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_sync::SyncError;
use tablepro_sync::api::ScopeName;
use tablepro_sync::api::control::{PassReason, SyncControl};
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, ApprovalFlows, CancelWith, DeviceFlows, Fingerprint, LockCause, RemovalReview,
    ResetFlows, ReviewedMember, ShownAs, TeamFlows, TeamKeys, VaultKey, VaultKeyElse, VaultKeyEnd, VaultKeyWait,
};
use tablepro_sync::keys::KeyService;
use tablepro_sync_host::engines::ServiceEngine;
use tablepro_sync_host::keys::{CredentialToRotate, named_key_device};
use tablepro_sync_host::names::Names;

use super::key_records::{
    account_arg, draft_arg, ik_arg, key_device_arg, notice_arg, request_arg, reset_arg, team_arg, team_text, typed_arg,
};
use super::service::SyncService;
use super::vaults;
use crate::error::CoreError;
use crate::runtime::on_runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LockCauseTag {
    DeviceRemoved,
    LeftOutOfRotation,
    OwnAccountReset,
    AccountEnded,
    Unanchored,
    PersonalStopped,
    // The account's keys are of a kind only a newer app reads: no approval, recovery or reset is offered.
    UpdateNeeded,
}

impl From<LockCause> for LockCauseTag {
    fn from(cause: LockCause) -> Self {
        match cause {
            LockCause::DeviceRemoved => Self::DeviceRemoved,
            LockCause::LeftOutOfRotation => Self::LeftOutOfRotation,
            LockCause::OwnAccountReset => Self::OwnAccountReset,
            LockCause::AccountEnded => Self::AccountEnded,
            LockCause::Unanchored => Self::Unanchored,
            LockCause::PersonalStopped => Self::PersonalStopped,
            LockCause::UpdateNeeded => Self::UpdateNeeded,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum KeyStateInfo {
    NoDeviceStore,
    Unknown,
    NoKeys,
    NeedsApproval { request: Option<String> },
    Approved { av: u32, key_device: String },
    Locked { cause: LockCauseTag },
    // The plan gives this account no keys: neither TablePro Sync nor a Team Library seat.
    NotIncluded,
    // The sign-in came from a license key, which gets no personal scope and writes no key: the account's own sign-in
    // is needed (core ADR 0112).
    InteractiveSignInRequired,
}

// R, shown once, and the two of its 14 groups the person types back.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RecoveryKeyDraftInfo {
    pub draft: String,
    pub text: SecretString,
    pub check: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GenesisOutcomeTag {
    Created,
    AnotherDeviceWon,
    // Never answered: it goes up again on the next pass, and the recovery key shown is the account's once it applies.
    Queued,
}

// A replace never answered is queued: it goes up again on the next pass and can no longer be taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FinishOutcomeTag {
    Applied,
    Queued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SignOutOutcomeTag {
    Revoked,
    ErasedOffline,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FingerprintInfo {
    // The identity these words stand for, as base64url: `account_words_differ` and `words_compared` take it.
    pub ik: String,
    pub words: Vec<String>,
    pub qr: String,
    // Set when the person compared this account here before, under another name or email than the one shown now.
    #[uniffi(default = None)]
    pub compared_as: Option<ShownAsInfo>,
}

// Someone's name and email exactly as the screen shows them (0160).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShownAsInfo {
    pub name: Option<String>,
    pub email: Option<String>,
}

// The app says whom the person compared before only when it isn't who it shows now.
fn only_another_name(fingerprint: &mut Fingerprint, shown_as: Option<&ShownAs>) {
    fingerprint.compared_as = fingerprint
        .compared_as
        .take()
        .filter(|name| shown_as.is_some_and(|shown| !name.same_person(shown)));
}

impl From<ShownAsInfo> for ShownAs {
    fn from(shown: ShownAsInfo) -> Self {
        Self {
            name: shown.name,
            email: shown.email,
        }
    }
}

impl From<ShownAs> for ShownAsInfo {
    fn from(shown: ShownAs) -> Self {
        Self {
            name: shown.name,
            email: shown.email,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ScannedCodeInfo {
    Matches,
    Differs,
    // This account's own code, which says nothing about the member.
    Own,
    // The code of another person this device knows, which says nothing about the member either.
    Someone { account: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ResetStateTag {
    Pending,
    Cancelled,
    Superseded,
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ResetKindTag {
    KeepScopeKeys,
    StartEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
// Why a team stopped on this device (core ADR 0062): a catch-up an owner or admin confirms again, or a wait for a
// version a restore lost, which clears by itself once its signer's device pushes it back.
pub enum StopCauseTag {
    CatchUp,
    RestoreWait,
    // A team restart held until the person compares the restarting owner's words (core ADR 0064).
    RestartHeld,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum KeyNoticeKindTag {
    RecoveryKeyReplaced {
        account: String,
    },
    // This account's recovery key was replaced, from this device or another of the account's (core ADR 0056, Replace
    // Recovery Key). The person sees it as their own, never as a teammate's.
    OwnRecoveryKeyReplaced,
    KeysChanged {
        account: String,
    },
    TeamKeyRestarted {
        team: String,
    },
    RestartHeld {
        team: String,
        signer: String,
    },
    ResetPending {
        reset: String,
    },
    // A kind 3 reset a restore lost, proposed again only after a fresh step-up (core ADR 0065).
    ResetWaitsForStepUp {
        reset: String,
    },
    // With replace_recovery_key teammates may refuse the new keys until the recovery key is replaced (core ADR 0051,
    // Restore).
    ResetEnded {
        reset: String,
        state: ResetStateTag,
        replace_recovery_key: bool,
    },
    DeviceRemoved {
        device: String,
    },
    SupersededWrap {
        team: String,
    },
    Conflict {
        scope: String,
    },
    ScopeStopped {
        scope: String,
        cause: StopCauseTag,
    },
    ScopeEnded {
        scope: String,
    },
    Locked {
        cause: LockCauseTag,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyNoticeInfo {
    pub id: String,
    pub kind: KeyNoticeKindTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ApprovalRequestInfo {
    pub request: String,
    pub device: Option<String>,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    pub requested_at_us: i64,
    pub expires_at_us: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionRoleTag {
    NewDevice,
    Approver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionEndTag {
    User,
    Mismatch,
    Commitment,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SessionPhaseTag {
    Open,
    Chosen,
    // The five words, shown once per session.
    Compare { words: Vec<String> },
    Confirmed,
    Approved,
    // "Being approved on Mac mini."
    TakenElsewhere,
    Cancelled { reason: SessionEndTag },
    // The new device turned down an approval that had applied, for `code`'s reason, and took it back.
    Refused { code: String },
    // The new device's person ended the session after the approval had applied, so it was taken back.
    Withdrawn { reason: SessionEndTag },
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ApprovalSessionInfo {
    pub request: String,
    pub role: SessionRoleTag,
    pub phase: SessionPhaseTag,
    pub expires_at_us: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountDeviceInfo {
    pub key_device: String,
    pub device: Option<String>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub added_at_us: Option<i64>,
    pub this_device: bool,
    pub compared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReviewedDeviceInfo {
    pub device: AccountDeviceInfo,
    pub keep_by_default: bool,
    // The person can tick it. A key device no row holds was removed or signed out, and is never one.
    pub can_keep: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReviewedMemberInfo {
    pub team: String,
    pub team_name: Option<String>,
    pub account: String,
    pub name: Option<String>,
    pub email: Option<String>,
    // This account's own row.
    pub is_self: bool,
    pub confirmed_under_av: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemovalReviewInfo {
    pub review: String,
    pub devices: Vec<ReviewedDeviceInfo>,
    pub members: Vec<ReviewedMemberInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PendingResetInfo {
    pub reset: String,
    pub kind: ResetKindTag,
    pub state: ResetStateTag,
    pub mine: bool,
    pub proposed_by: Option<String>,
    pub taken_at_us: i64,
    pub held_until_us: i64,
}

// A finished reset, with each team that has not taken the account's new certificate yet; later passes send it again.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ResetActivatedInfo {
    pub teams_waiting: Vec<TeamWaitingInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamNameInfo {
    pub team: String,
    pub team_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamWaitingInfo {
    pub team: String,
    pub team_name: Option<String>,
    // Why it waits, as the core's error code: `sync.seat_required` for a team this account has no seat in.
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum KeyVersionStateTag {
    Ok,
    Stopped,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MemberKeyStatusTag {
    NoKeys,
    AwaitingConfirmation,
    Holder,
    Alert,
    // The member's words didn't match, here or on another of this account's devices, or two of them pinned other keys for
    // it. The person compares again: `account_fingerprint`, then `words_compared`.
    WordsDiffer,
    // The member's keys are of a kind only a newer app reads.
    UpdateNeeded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TeamRoleTag {
    Owner,
    Admin,
    Editor,
    Member,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MemberKeysInfo {
    pub account: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub is_self: bool,
    pub role: TeamRoleTag,
    pub status: MemberKeyStatusTag,
    // The member holds the current key, whatever else `status` says. One who does and awaits confirmation holds the
    // rotation up: the device can't prove they should get the next key (core ADR 0108).
    pub holder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamKeysInfo {
    pub team: String,
    pub team_name: Option<String>,
    pub version: Option<u32>,
    pub state: KeyVersionStateTag,
    pub stopped_cause: Option<StopCauseTag>,
    pub rotation_due: bool,
    pub holder: bool,
    // The device read who holds the version; until then no holder is known to be left, and no restart is offered.
    pub holders_known: bool,
    // The device read the team's roster; until then it cannot tell whether the team has a key, and no team key action is
    // offered (E2E O5).
    pub roster_known: bool,
    // This account is the team's only owner or admin while another member holds the key: no one else there confirms
    // it after a reset of this account (core ADR 0106).
    pub sole_confirmer: bool,
    pub members: Vec<MemberKeysInfo>,
    pub stopped: Vec<StoppedDeviceInfo>,
    // A newer key is of a kind only a newer app reads: no team key action is offered before an update.
    pub needs_update: bool,
    // The team's next key waits here until this person's new words are compared. What's written here waits too.
    pub next_version_waits_for: Option<NextVersionWaitInfo>,
}

// The person may no longer be in the team, and then `members` doesn't list them. Comparing gives them no key: don't
// confirm them after it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NextVersionWaitInfo {
    pub person: VaultPersonInfo,
    // Their words or keys didn't match on one of this account's devices: `account_fingerprint`, then `words_compared`.
    // Otherwise `key_change`, then `accept_key_change` as compared.
    pub words_differ: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HeldRestartInfo {
    pub team: String,
    pub version: u32,
    pub signer: String,
    pub signer_ik: String,
    pub words: FingerprintInfo,
    pub words_differed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StoppedDeviceInfo {
    pub account: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub is_self: bool,
    pub device: String,
    pub version: u32,
    // This account held that version, so the app offers to confirm the device again by rotating.
    pub can_reconfirm: bool,
    pub confirmed_again: bool,
}

// One envelope a removed party could read (core ADR 0056, Old data). `connection` is the parent's id when the parent is
// a connection, and `connection_name` and `connection_driver` its name and driver id in this Core's connection store,
// None once it is gone; `field` is the secret's key, as `password` or `plugin.<field>`, which the app words with that
// driver's label.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CredentialToRotateInfo {
    pub envelope: String,
    pub parent_kind: String,
    pub parent_id: String,
    pub connection: Option<String>,
    pub connection_name: Option<String>,
    pub connection_driver: Option<String>,
    pub field: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultPersonInfo {
    pub account: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub is_self: bool,
}

// What a vault's row says about its key on this device, and who can move it on (0163).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VaultKeyInfo {
    // The next pass answers. Nobody can do anything meanwhile.
    Reading,
    // `by` starts the key, with `request_vault_key` when that is this account.
    NoKey { by: VaultPersonInfo },
    // This device was asked to start the key, and does once `wait` ends.
    Starting { wait: VaultKeyWaitInfo },
    // There is a key, and none of it is for the keys this account has now.
    Unconfirmed { ends: VaultKeyEndInfo },
    // This person compares the new words of `person` first, and only then accepts the key, as compared. Don't offer to
    // accept it without: a server can make one up. The vault may have opened here before: its key changed since, and
    // what's written here waits until then.
    KeysChanged { person: VaultPersonInfo },
    // The words or keys of `person` didn't match on one of this account's devices. They are compared again: `words_compared`.
    WordsDiffer { person: VaultPersonInfo },
    // Nobody whose key this device can check stands behind the vault's key.
    Refused { ends: VaultKeyEndInfo },
    // With `newcomers_wait`, whoever is added may be refused until it ends that way.
    Held { newcomers_wait: Option<VaultKeyEndInfo> },
    // This device's key of the vault stopped or ended. `team_keys` says why.
    Stopped,
}

// What the Owner does when nothing comes of the people an ending names. Name those people first, and this second.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VaultKeyElseInfo {
    // Adds this person back as an Admin.
    AddBack { person: VaultPersonInfo },
    // One of the people used the key, or this account did, maybe on another computer. Deleting the vault is left only
    // once those apps don't open it either, as after a change of computer.
    DeleteOnceRefused,
    // The people were only given the key. If none of their apps opens it, nor another computer of this account, deleting
    // the vault is left.
    Delete,
}

// What comes next for a key this account can't take, or that someone new might not (0163).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VaultKeyEndInfo {
    // The app of any of these changes the key in a later pass, or asks its own person first.
    Opens {
        people: Vec<VaultPersonInfo>,
    },
    // This account settles the open alert on `person`: `account_key_change`, or `words_compared` when the row of the
    // person says their words didn't match. When they never match, an Owner or Admin takes `person` out. The Owner can't
    // be taken out: they replace their recovery key, and this account compares the new words.
    SettleAlert {
        person: VaultPersonInfo,
    },
    // This account confirms these, who may have the key already. Then this device changes it.
    ConfirmFirst {
        people: Vec<VaultPersonInfo>,
    },
    // The Owner sets up their keys, then one of `by` confirms them.
    OwnerSetsUpKeys {
        owner: VaultPersonInfo,
        by: Vec<VaultPersonInfo>,
    },
    // One of `by` confirms `person`.
    Confirm {
        person: VaultPersonInfo,
        by: Vec<VaultPersonInfo>,
    },
    // Only these have the key and none of them may confirm anyone: the Owner makes one of them an Admin.
    MakeAdmin {
        people: Vec<VaultPersonInfo>,
        otherwise: VaultKeyElseInfo,
    },
    // The Owner compares words with this person: `words_compared`, or their code.
    Compare {
        with: VaultPersonInfo,
    },
    // Once the app of one of these synced twice, the Owner has someone to compare words with. When it names this account
    // alone, another of their computers may have the key: they open TablePro there first.
    HolderSigns {
        people: Vec<VaultPersonInfo>,
        otherwise: VaultKeyElseInfo,
    },
    // The Owner adds `person` back as an Admin, or deletes the vault once that account is gone.
    AddBack {
        person: VaultPersonInfo,
    },
    // Nobody is known who still has the key. The Owner deletes the vault.
    KeyLost,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VaultKeyWaitInfo {
    // The next pass sends it.
    Pass,
    // This person compares the Owner's six words: `words_compared`, or their code with `compare_fingerprint_qr`.
    CompareOwner { owner: VaultPersonInfo },
    // The Owner's key changed, and this person answers that first: `account_key_change`.
    OwnerKeysChanged { owner: VaultPersonInfo },
    // The Owner's words or keys didn't match on one of this account's devices. They are compared again: `words_compared`.
    OwnerWordsDiffer { owner: VaultPersonInfo },
    // The vault lacks the Owner's newest certificate, which the server or the Owner's app brings.
    OwnerKeys { owner: VaultPersonInfo },
    // Nobody can say who owns the team yet. The person asks again once the list names them: `request_vault_key`.
    OwnerUnknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RotationDraftInfo {
    pub recovery: RecoveryKeyDraftInfo,
    pub devices: Vec<ReviewedDeviceInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyChangeInfo {
    pub account: String,
    pub pinned: FingerprintInfo,
    pub offered: FingerprintInfo,
    pub offered_ik: String,
}

impl SyncService {
    // Runs `work` over this sign-in's TablePro Sync engine on the runtime, which starts it again first after a start
    // that failed for a reason that passes.
    pub(super) async fn on_engine<T, F>(
        &self,
        work: impl FnOnce(Arc<ServiceEngine>) -> F + Send + 'static,
    ) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, SyncError>> + Send + 'static,
    {
        let slot = Arc::clone(self.host.slot());
        on_runtime(&self.tasks, async move {
            let engine = slot.engine().await?;
            work(engine).await.map_err(CoreError::from)
        })
        .await
    }

    async fn on_keys<T, F>(&self, work: impl FnOnce(Arc<KeyService>) -> F + Send + 'static) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, SyncError>> + Send + 'static,
    {
        self.on_engine(move |engine| work(Arc::clone(&engine.keys))).await
    }

    pub(super) fn names_account(&self) -> Option<tablepro_account::Account> {
        self.host.account().cloned()
    }

    pub(super) fn driver_names(&self) -> tablepro_sync::adapters::library::DriverNames {
        self.host.driver_names()
    }
}

pub(crate) fn vault_key_info(key: VaultKey, vault: TeamId, names: &Names, me: AccountId) -> VaultKeyInfo {
    let person = |account| vaults::person(account, vault, names, me);
    let all = |people: Vec<AccountId>| people.into_iter().map(person).collect();
    let other = |otherwise| match otherwise {
        VaultKeyElse::AddBack { account } => VaultKeyElseInfo::AddBack {
            person: person(account),
        },
        VaultKeyElse::DeleteOnceRefused => VaultKeyElseInfo::DeleteOnceRefused,
        VaultKeyElse::Delete => VaultKeyElseInfo::Delete,
    };
    let ends = |end| match end {
        VaultKeyEnd::Opens { people } => VaultKeyEndInfo::Opens { people: all(people) },
        VaultKeyEnd::SettleAlert { account } => VaultKeyEndInfo::SettleAlert {
            person: person(account),
        },
        VaultKeyEnd::ConfirmFirst { people } => VaultKeyEndInfo::ConfirmFirst { people: all(people) },
        VaultKeyEnd::OwnerSetsUpKeys { owner, by } => VaultKeyEndInfo::OwnerSetsUpKeys {
            owner: person(owner),
            by: all(by),
        },
        VaultKeyEnd::Confirm { account, by } => VaultKeyEndInfo::Confirm {
            person: person(account),
            by: all(by),
        },
        VaultKeyEnd::MakeAdmin { people, otherwise } => VaultKeyEndInfo::MakeAdmin {
            people: all(people),
            otherwise: other(otherwise),
        },
        VaultKeyEnd::Compare { with } => VaultKeyEndInfo::Compare { with: person(with) },
        VaultKeyEnd::HolderSigns { people, otherwise } => VaultKeyEndInfo::HolderSigns {
            people: all(people),
            otherwise: other(otherwise),
        },
        VaultKeyEnd::AddBack { account } => VaultKeyEndInfo::AddBack {
            person: person(account),
        },
        VaultKeyEnd::KeyLost => VaultKeyEndInfo::KeyLost,
    };
    match key {
        VaultKey::Reading => VaultKeyInfo::Reading,
        VaultKey::NoKey { by } => VaultKeyInfo::NoKey { by: person(by) },
        VaultKey::Starting { wait } => VaultKeyInfo::Starting {
            wait: match wait {
                VaultKeyWait::Pass => VaultKeyWaitInfo::Pass,
                VaultKeyWait::CompareOwner { owner } => VaultKeyWaitInfo::CompareOwner { owner: person(owner) },
                VaultKeyWait::OwnerKeysChanged { owner } => VaultKeyWaitInfo::OwnerKeysChanged { owner: person(owner) },
                VaultKeyWait::OwnerWordsDiffer { owner } => VaultKeyWaitInfo::OwnerWordsDiffer { owner: person(owner) },
                VaultKeyWait::OwnerKeys { owner } => VaultKeyWaitInfo::OwnerKeys { owner: person(owner) },
                VaultKeyWait::OwnerUnknown => VaultKeyWaitInfo::OwnerUnknown,
            },
        },
        VaultKey::Unconfirmed { ends: how } => VaultKeyInfo::Unconfirmed { ends: ends(how) },
        VaultKey::Stopped => VaultKeyInfo::Stopped,
        VaultKey::KeysChanged { account } => VaultKeyInfo::KeysChanged {
            person: person(account),
        },
        VaultKey::WordsDiffer { account } => VaultKeyInfo::WordsDiffer {
            person: person(account),
        },
        VaultKey::Refused { ends: how } => VaultKeyInfo::Refused { ends: ends(how) },
        VaultKey::Held { newcomers_wait } => VaultKeyInfo::Held {
            newcomers_wait: newcomers_wait.map(ends),
        },
    }
}

pub(crate) fn team_keys_info(keys: TeamKeys, names: &Names, me: AccountId) -> TeamKeysInfo {
    let team = keys.team;
    TeamKeysInfo {
        team: team_text(team),
        team_name: names.team(team),
        version: keys.version.map(|version| version.get()),
        state: keys.state.into(),
        stopped_cause: keys.stopped_cause.map(StopCauseTag::from),
        rotation_due: keys.rotation_due,
        holder: keys.holder,
        holders_known: keys.holders_known,
        roster_known: keys.roster_known,
        sole_confirmer: keys.sole_confirmer(me),
        needs_update: keys.needs_update,
        next_version_waits_for: keys.next_waits_for.map(|waits| NextVersionWaitInfo {
            person: vaults::person(waits.account, team, names, me),
            words_differ: waits.words_differ,
        }),
        members: keys
            .members
            .into_iter()
            .map(|member| {
                let person = names.person(team, member.account);
                MemberKeysInfo {
                    account: member.account.to_wire(),
                    name: person.name,
                    email: person.email,
                    is_self: member.account == me,
                    role: member.role.into(),
                    status: member.status.into(),
                    holder: member.holder,
                }
            })
            .collect(),
        stopped: keys
            .stopped
            .into_iter()
            .map(|stopped| {
                let person = names.person(team, stopped.account);
                StoppedDeviceInfo {
                    account: stopped.account.to_wire(),
                    name: person.name,
                    email: person.email,
                    is_self: stopped.account == me,
                    device: stopped.device.0,
                    version: stopped.version.get(),
                    can_reconfirm: stopped.can_reconfirm,
                    confirmed_again: stopped.confirmed_again,
                }
            })
            .collect(),
    }
}

pub(crate) fn reviewed_member_info(member: ReviewedMember, names: &Names, me: AccountId) -> ReviewedMemberInfo {
    let person = names.person(member.team, member.account);
    ReviewedMemberInfo {
        team: team_text(member.team),
        team_name: names.team(member.team),
        account: member.account.to_wire(),
        name: person.name,
        email: person.email,
        is_self: member.account == me,
        confirmed_under_av: member.confirmed_under_av.get(),
    }
}

fn removal_review_info(review: RemovalReview, names: &Names, me: AccountId) -> RemovalReviewInfo {
    RemovalReviewInfo {
        review: tablepro_keys::encoding::uuid_to_wire(review.review.0),
        devices: review.devices.into_iter().map(ReviewedDeviceInfo::from).collect(),
        members: review
            .members
            .into_iter()
            .map(|member| reviewed_member_info(member, names, me))
            .collect(),
    }
}

// What the person ticked to remove, as the review gave it; the names the app was shown carry nothing.
pub(crate) fn reviewed_member_arg(member: &ReviewedMemberInfo) -> Result<ReviewedMember, SyncError> {
    Ok(ReviewedMember {
        team: team_arg(&member.team)?,
        account: account_arg(&member.account)?,
        confirmed_under_av: tablepro_keys::encoding::Version::new(member.confirmed_under_av)
            .map_err(|_| SyncError::Malformed { what: "version" })?,
    })
}

impl From<CredentialToRotate> for CredentialToRotateInfo {
    fn from(credential: CredentialToRotate) -> Self {
        Self {
            envelope: credential.envelope.to_wire(),
            parent_kind: credential.envelope.parent_kind.name(),
            parent_id: credential.envelope.parent_id.clone(),
            connection: credential.connection,
            connection_name: credential.connection_name,
            connection_driver: credential.connection_driver,
            field: credential.envelope.secret_kind.name(),
        }
    }
}

pub(super) fn ids<T>(texts: &[String], parse: fn(&str) -> Result<T, SyncError>) -> Result<Vec<T>, SyncError> {
    texts.iter().map(|text| parse(text)).collect()
}

#[uniffi::export]
impl SyncService {
    pub async fn key_state(&self) -> Result<KeyStateInfo, CoreError> {
        self.on_keys(move |keys| async move { keys.key_state().await.map(KeyStateInfo::from) })
            .await
    }

    pub async fn begin_genesis(&self) -> Result<RecoveryKeyDraftInfo, CoreError> {
        self.on_keys(move |keys| async move { keys.begin_genesis().await.map(RecoveryKeyDraftInfo::from) })
            .await
    }

    // `typed` holds the two groups in the order `check` named them.
    pub async fn finish_genesis(
        &self,
        draft: String,
        typed: Vec<SecretString>,
    ) -> Result<GenesisOutcomeTag, CoreError> {
        let (draft, typed) = (draft_arg(&draft)?, typed_arg(typed)?);
        self.on_keys(move |keys| async move { keys.finish_genesis(draft, typed).await.map(GenesisOutcomeTag::from) })
            .await
    }

    // The person closed a Set Up, Replace, Remove or Reset sheet: its draft goes, and with it any recovery key it held.
    // A draft already gone, or a service with no engine running, holds nothing to discard.
    pub fn discard_key_draft(&self, draft: String) -> Result<(), CoreError> {
        let draft = draft_arg(&draft)?;
        if let Ok(engine) = self.host.slot().now() {
            engine.keys.drafts().remove(draft);
        }
        Ok(())
    }

    pub async fn sign_out_keys(&self) -> Result<SignOutOutcomeTag, CoreError> {
        self.on_engine(move |engine| async move { engine.sign_out_keys().await.map(SignOutOutcomeTag::from) })
            .await
    }

    // R' and the devices the rotation can keep.
    pub async fn begin_replace_recovery_key(&self, recovery_key: SecretString) -> Result<RotationDraftInfo, CoreError> {
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let draft = engine.keys.begin_replace(recovery_key).await?;
            let rows = engine.device_rows(account.as_ref()).await;
            Ok(RotationDraftInfo {
                recovery: draft.recovery.into(),
                devices: draft
                    .devices
                    .into_iter()
                    .map(|reviewed| ReviewedDeviceInfo::from(rows.name_reviewed(reviewed)))
                    .collect(),
            })
        })
        .await
    }

    // `keep` holds the key device ids the person ticked.
    pub async fn finish_replace_recovery_key(
        &self,
        draft: String,
        typed: Vec<SecretString>,
        keep: Vec<String>,
    ) -> Result<FinishOutcomeTag, CoreError> {
        let (draft, typed, keep) = (draft_arg(&draft)?, typed_arg(typed)?, ids(&keep, key_device_arg)?);
        self.on_keys(move |keys| async move {
            keys.finish_replace(draft, typed, keep)
                .await
                .map(FinishOutcomeTag::from)
        })
        .await
    }

    pub async fn own_fingerprint(&self) -> Result<FingerprintInfo, CoreError> {
        self.on_keys(move |keys| async move { keys.own_fingerprint().await.map(FingerprintInfo::from) })
            .await
    }

    pub async fn account_fingerprint(
        &self,
        account: String,
        shown_as: Option<ShownAsInfo>,
    ) -> Result<FingerprintInfo, CoreError> {
        let (account, shown_as) = (account_arg(&account)?, shown_as.map(ShownAs::from));
        self.on_keys(move |keys| async move {
            let mut fingerprint = keys.fingerprint(account).await?;
            only_another_name(&mut fingerprint, shown_as.as_ref());
            Ok(FingerprintInfo::from(fingerprint))
        })
        .await
    }

    pub async fn compare_fingerprint_qr(
        &self,
        account: String,
        text: String,
        shown_as: ShownAsInfo,
    ) -> Result<ScannedCodeInfo, CoreError> {
        let account = account_arg(&account)?;
        self.on_keys(move |keys| async move {
            keys.compare_qr(account, text, shown_as.into())
                .await
                .map(ScannedCodeInfo::from)
        })
        .await
    }

    // `ik` is the one of the words the person saw. Nothing is shared with it until a later comparison matches or the
    // account's keys change.
    pub async fn account_words_differ(&self, account: String, ik: String) -> Result<(), CoreError> {
        let (account, shown) = (account_arg(&account)?, ik_arg(&ik)?);
        self.on_keys(move |keys| async move { keys.account_words_differ(account, shown).await })
            .await
    }

    pub async fn words_compared(&self, account: String, ik: String, shown_as: ShownAsInfo) -> Result<(), CoreError> {
        let (account, shown) = (account_arg(&account)?, ik_arg(&ik)?);
        self.on_keys(move |keys| async move { keys.words_compared(account, shown, shown_as.into()).await })
            .await
    }

    // The pinned and the offered identity of an account under a key-change alert, to compare.
    // `pinned` says whom the person compared before when that isn't `shown_as`.
    pub async fn account_key_change(
        &self,
        account: String,
        shown_as: Option<ShownAsInfo>,
    ) -> Result<Option<KeyChangeInfo>, CoreError> {
        let (account, shown_as) = (account_arg(&account)?, shown_as.map(ShownAs::from));
        self.on_keys(move |keys| async move {
            Ok(keys.key_change(account).await?.map(|mut change| {
                only_another_name(&mut change.pinned, shown_as.as_ref());
                KeyChangeInfo::from(change)
            }))
        })
        .await
    }

    // `offered_ik` is the one `account_key_change` showed, as base64url. Accepting without comparing is recorded as
    // `first_use`.
    pub async fn accept_key_change(
        &self,
        account: String,
        offered_ik: String,
        compared: bool,
        shown_as: ShownAsInfo,
    ) -> Result<(), CoreError> {
        let (account, offered) = (account_arg(&account)?, ik_arg(&offered_ik)?);
        let how = if compared {
            Acceptance::Compared
        } else {
            Acceptance::WithoutComparing
        };
        self.on_keys(move |keys| async move { keys.accept_key_change(account, offered, how, shown_as.into()).await })
            .await
    }

    pub async fn key_notices(&self) -> Result<Vec<KeyNoticeInfo>, CoreError> {
        self.on_keys(move |keys| async move {
            let own = keys.account();
            let notices = keys.notices().await?;
            Ok(notices
                .into_iter()
                .map(|notice| KeyNoticeInfo::of(notice, own))
                .collect())
        })
        .await
    }

    pub async fn dismiss_key_notice(&self, notice: String) -> Result<(), CoreError> {
        let notice = notice_arg(&notice)?;
        self.on_keys(move |keys| async move { keys.dismiss_notice(notice).await })
            .await
    }

    pub async fn request_approval(&self) -> Result<String, CoreError> {
        self.on_keys(move |keys| async move { keys.request_approval().await.map(|request| request.to_wire()) })
            .await
    }

    pub async fn approval_requests(&self) -> Result<Vec<ApprovalRequestInfo>, CoreError> {
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let requests = engine.keys.approval_requests().await?;
            if requests.is_empty() {
                return Ok(Vec::new());
            }
            let rows = engine.device_rows(account.as_ref()).await;
            Ok(requests
                .into_iter()
                .map(|request| ApprovalRequestInfo::from(rows.name_request(request)))
                .collect())
        })
        .await
    }

    pub async fn choose_approval_request(&self, request: String) -> Result<ApprovalSessionInfo, CoreError> {
        let request = request_arg(&request)?;
        self.on_keys(move |keys| async move { keys.choose_request(request).await.map(ApprovalSessionInfo::from) })
            .await
    }

    pub async fn approval_session(&self, request: String) -> Result<ApprovalSessionInfo, CoreError> {
        let request = request_arg(&request)?;
        self.on_keys(move |keys| async move { keys.approval_session(request).await.map(ApprovalSessionInfo::from) })
            .await
    }

    pub async fn confirm_approval_session(&self, request: String) -> Result<ApprovalSessionInfo, CoreError> {
        let request = request_arg(&request)?;
        self.on_keys(move |keys| async move { keys.confirm_session(request).await.map(ApprovalSessionInfo::from) })
            .await
    }

    pub async fn approval_words_differ(&self, request: String) -> Result<(), CoreError> {
        let request = request_arg(&request)?;
        self.on_keys(move |keys| async move { keys.words_differ(request).await })
            .await
    }

    pub async fn cancel_approval_session(&self, request: String) -> Result<(), CoreError> {
        let request = request_arg(&request)?;
        self.on_keys(move |keys| async move { keys.cancel_session(request).await })
            .await
    }

    // A pass of the engine that holds the account's keys, with no iCloud pass: a key screen asks for one as it opens,
    // so it shows a device another one approved or removed since this one's last pass (E2E F21).
    pub async fn sync_keys_now(&self) -> Result<(), CoreError> {
        self.on_engine(move |engine| async move { engine.sync.sync_now(PassReason::Person).await })
            .await
    }

    pub async fn account_devices(&self) -> Result<Vec<AccountDeviceInfo>, CoreError> {
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let devices = engine.keys.account_devices().await?;
            let rows = engine.device_rows(account.as_ref()).await;
            Ok(devices
                .into_iter()
                .map(|device| AccountDeviceInfo::from(rows.name(device)))
                .collect())
        })
        .await
    }

    // The key device the server says a device row holds, None when it holds none, so its removal changes no keys.
    pub async fn row_key_device(&self, device: String) -> Result<Option<AccountDeviceInfo>, CoreError> {
        let row = tablepro_sync::api::DeviceRowId(device);
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let held = engine.keys.row_key_device(row.clone()).await?;
            Ok(named_key_device(&engine, account.as_ref(), row, held)
                .await
                .map(AccountDeviceInfo::from))
        })
        .await
    }

    // `sync.step_up_required` until the account's step-up is fresh. The key device the row held just before it went,
    // which the key change then takes; None when it held none.
    pub async fn remove_device_row(&self, device: String) -> Result<Option<AccountDeviceInfo>, CoreError> {
        let row = tablepro_sync::api::DeviceRowId(device);
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let held = engine.keys.remove_device_row(row.clone()).await?;
            Ok(named_key_device(&engine, account.as_ref(), row, held)
                .await
                .map(AccountDeviceInfo::from))
        })
        .await
    }

    pub async fn begin_device_removal(
        &self,
        recovery_key: SecretString,
        lost: Vec<String>,
    ) -> Result<RemovalReviewInfo, CoreError> {
        let lost = ids(&lost, key_device_arg)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let mut review = engine.keys.begin_removal(recovery_key, lost).await?;
            let teams: Vec<TeamId> = review.members.iter().map(|member| member.team).collect();
            let names = engine.names(account.as_ref(), &teams).await;
            let rows = engine.device_rows(account.as_ref()).await;
            review.devices = review
                .devices
                .into_iter()
                .map(|reviewed| rows.name_reviewed(reviewed))
                .collect();
            Ok(removal_review_info(review, &names, engine.keys.account()))
        })
        .await
    }

    pub async fn finish_device_removal(
        &self,
        review: String,
        keep: Vec<String>,
        remove: Vec<ReviewedMemberInfo>,
    ) -> Result<(), CoreError> {
        let (review, keep) = (draft_arg(&review)?, ids(&keep, key_device_arg)?);
        let remove = remove.iter().map(reviewed_member_arg).collect::<Result<Vec<_>, _>>()?;
        self.on_keys(move |keys| async move { keys.finish_removal(review, keep, remove).await })
            .await
    }

    pub async fn recover_with_recovery_key(&self, recovery_key: SecretString) -> Result<(), CoreError> {
        self.on_keys(move |keys| async move { keys.recover(recovery_key).await })
            .await
    }

    pub async fn pending_reset(&self) -> Result<Option<PendingResetInfo>, CoreError> {
        self.on_keys(move |keys| async move { Ok(keys.pending_reset().await?.map(PendingResetInfo::from)) })
            .await
    }

    pub async fn begin_reset(&self, kind: ResetKindTag) -> Result<RecoveryKeyDraftInfo, CoreError> {
        self.on_keys(move |keys| async move { keys.begin_reset(kind.into()).await.map(RecoveryKeyDraftInfo::from) })
            .await
    }

    pub async fn finish_reset_proposal(
        &self,
        draft: String,
        typed: Vec<SecretString>,
    ) -> Result<PendingResetInfo, CoreError> {
        let (draft, typed) = (draft_arg(&draft)?, typed_arg(typed)?);
        self.on_keys(move |keys| async move {
            keys.finish_reset_proposal(draft, typed)
                .await
                .map(PendingResetInfo::from)
        })
        .await
    }

    // With no recovery key, this device cancels as one certified at the current `av`.
    pub async fn cancel_reset(&self, reset: String, recovery_key: Option<SecretString>) -> Result<(), CoreError> {
        let reset = reset_arg(&reset)?;
        let with = recovery_key.map_or(CancelWith::ThisDevice, CancelWith::RecoveryKey);
        self.on_keys(move |keys| async move { keys.cancel_reset(reset, with).await })
            .await
    }

    pub async fn activate_reset(&self, reset: String) -> Result<ResetActivatedInfo, CoreError> {
        let reset = reset_arg(&reset)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let activated = engine.keys.activate_reset(reset).await?;
            let teams: Vec<TeamId> = activated.teams_waiting.iter().map(|waiting| waiting.team).collect();
            let names = engine.names(account.as_ref(), &teams).await;
            Ok(ResetActivatedInfo {
                teams_waiting: activated
                    .teams_waiting
                    .into_iter()
                    .map(|waiting| TeamWaitingInfo {
                        team: team_text(waiting.team),
                        team_name: names.team(waiting.team),
                        code: waiting.error.code().to_owned(),
                    })
                    .collect(),
            })
        })
        .await
    }

    // The teams a reset of this account would leave with no one to confirm it again, which the reset sheet names.
    pub async fn teams_only_this_account_confirms(&self) -> Result<Vec<TeamNameInfo>, CoreError> {
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let teams = engine.keys.teams_only_this_account_confirms().await?;
            let names = engine.names(account.as_ref(), &teams).await;
            Ok(teams
                .into_iter()
                .map(|team| TeamNameInfo {
                    team: team_text(team),
                    team_name: names.team(team),
                })
                .collect())
        })
        .await
    }

    pub async fn team_keys(&self, team: String) -> Result<TeamKeysInfo, CoreError> {
        let team = team_arg(&team)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let team_keys = engine.keys.team_keys(team).await?;
            let names = engine.key_names(account.as_ref(), team).await;
            Ok(team_keys_info(team_keys, &names, engine.keys.account()))
        })
        .await
    }

    // None for a team's first vault, whose key `team_keys` tells about.
    pub async fn vault_key(&self, vault: String) -> Result<Option<VaultKeyInfo>, CoreError> {
        let vault = team_arg(&vault)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let Some(key) = engine.keys.vault_key(vault).await? else {
                return Ok(None);
            };
            let names = engine.key_names(account.as_ref(), vault).await;
            Ok(Some(vault_key_info(key, vault, &names, engine.keys.account())))
        })
        .await
    }

    // Asks this device to start the vault's key. It remembers that until the key is there or someone else may start it.
    // `owner` as `make_vault` takes it. Called again once the words match where `CompareOwner`, `OwnerKeysChanged` or
    // `OwnerWordsDiffer` asked for them: a comparison made elsewhere says nothing of who the Owner is.
    pub async fn request_vault_key(
        &self,
        vault: String,
        owner: Option<ShownAsInfo>,
    ) -> Result<VaultKeyInfo, CoreError> {
        let vault = team_arg(&vault)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let key = engine.keys.request_vault_key(vault, owner.map(Into::into)).await?;
            let names = engine.key_names(account.as_ref(), vault).await;
            Ok(vault_key_info(key, vault, &names, engine.keys.account()))
        })
        .await
    }

    pub async fn create_team_keys(&self, team: String) -> Result<(), CoreError> {
        let team = team_arg(&team)?;
        self.on_keys(move |keys| async move { keys.create_team_keys(team).await })
            .await
    }

    // `sync.name_changed` when the person was compared here under another name than the one shown: the words again, whose
    // `account_fingerprint` says which.
    pub async fn confirm_member(&self, team: String, account: String, shown_as: ShownAsInfo) -> Result<(), CoreError> {
        let (team, account) = (team_arg(&team)?, account_arg(&account)?);
        self.on_keys(move |keys| async move { keys.confirm_member(team, account, shown_as.into()).await })
            .await
    }

    pub async fn rotate_team_key(&self, team: String, remove: Vec<String>) -> Result<(), CoreError> {
        let (team, remove) = (team_arg(&team)?, ids(&remove, account_arg)?);
        self.on_keys(move |keys| async move { keys.rotate_team(team, remove).await })
            .await
    }

    pub async fn restart_team_key(&self, team: String, confirm: Vec<String>) -> Result<(), CoreError> {
        let (team, confirm) = (team_arg(&team)?, ids(&confirm, account_arg)?);
        self.on_keys(move |keys| async move { keys.restart_team(team, confirm).await })
            .await
    }

    // A restart this device holds until the person compares the restarting owner's words.
    pub async fn held_team_restart(&self, team: String) -> Result<Option<HeldRestartInfo>, CoreError> {
        let team = team_arg(&team)?;
        self.on_keys(move |keys| async move { Ok(keys.held_restart(team).await?.map(HeldRestartInfo::from)) })
            .await
    }

    // `signer_ik` is the one `held_team_restart` showed, as base64url; there is no accept without comparing.
    pub async fn accept_team_restart(&self, team: String, signer_ik: String) -> Result<(), CoreError> {
        let (team, signer_ik) = (team_arg(&team)?, ik_arg(&signer_ik)?);
        self.on_keys(move |keys| async move { keys.accept_restart(team, signer_ik).await })
            .await
    }

    // The envelope ids a removed party could read, for "Credentials to rotate", judged with the team's copies this
    // device holds (core ADR 0101).
    pub async fn credentials_to_rotate(&self, scope: String) -> Result<Vec<CredentialToRotateInfo>, CoreError> {
        let scope = ScopeName::parse(&scope)?;
        let credentials = self.run(self.host.credentials_to_rotate(scope)).await?;
        Ok(credentials.into_iter().map(CredentialToRotateInfo::from).collect())
    }

    // A kind 3 reset of this device that a restore lost, proposed again after a fresh step-up, as the
    // `ResetWaitsForStepUp` notice asks; `sync.step_up_required` carries the challenge until then.
    pub async fn resume_reset(&self, reset: String) -> Result<(), CoreError> {
        let reset = reset_arg(&reset)?;
        self.on_keys(move |keys| async move { keys.resume_reset(reset).await })
            .await
    }
}
