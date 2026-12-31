// A team's encryption over the engine (core ADR 0152): what the list and the banner say of each team, the check before
// turning it on, the conversion with the items the owner decides on, Send Again after a restore, and what a team key
// restart loses. `SyncListener.status_changed` says when any of it changed, a conversion's progress included, so an app
// reads again then and never polls.

use tablepro_keys::encoding::AccountId;
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::team_encryption::{
    TeamAccess, TeamConversion, TeamConversionPhase, TeamEncryption, TeamEncryptionBlocker, TeamEncryptionReadiness,
    TeamItemDecision, TeamMemberShown, TeamNamedItem, TeamPersonAtRisk, TeamRestartPreview, TeamRiskDevice,
    TeamRiskReason, TeamUndecidedItem, TeamUndecidedReason,
};
use tablepro_sync::api::team_library::{TeamId, TeamItemRef};
use tablepro_sync_host::names::Names;

use super::key_records::account_arg;
use super::keys::ids;
use super::service::SyncService;
use super::team_library::{
    TeamLibraryItemRef, TeamLibraryKindTag, TeamLibraryOwnerArg, TeamPublishInfo, item_ref, item_ref_info, kind_tag,
    publish_info, team,
};
use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TeamEncryptionTag {
    // Not encrypted, with nothing to turn on: the server has no encrypted libraries, or its admin keeps them closed.
    Unavailable,
    // Not encrypted. From `required_after_ms` on, the server takes no unencrypted edit.
    Off { required_after_ms: Option<i64> },
    // Being encrypted.
    Sealing,
    Sealed,
    // The server says the team is not encrypted, and this device knows it was. Edits wait.
    Undone,
    // The team is encrypted and the server is from before that. Edits wait.
    ServerTooOld,
}

impl From<TeamEncryption> for TeamEncryptionTag {
    fn from(encryption: TeamEncryption) -> Self {
        match encryption {
            TeamEncryption::Unavailable => Self::Unavailable,
            TeamEncryption::Off { required_after_ms } => Self::Off { required_after_ms },
            TeamEncryption::Sealing => Self::Sealing,
            TeamEncryption::Sealed => Self::Sealed,
            TeamEncryption::Undone => Self::Undone,
            TeamEncryption::ServerTooOld => Self::ServerTooOld,
        }
    }
}

// Why the team shows no item, or sends none. A team that is not encrypted is always `Ready`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TeamAccessTag {
    Ready,
    WaitingForConfirmation,
    // The owner has not created the team's keys.
    NoTeamKey,
    // This account never set up its own keys.
    NoAccountKeys,
    // A license key sign-in, which holds no key.
    SignInNeeded,
    // This device is not approved.
    ApprovalNeeded,
    // The items show and edits wait.
    RotationDue,
    // A team key restart waits for its word comparison.
    RestartHeld,
    // The items show and edits wait: this computer could not check the team's current key. The owner or an admin settles
    // it from their Team keys.
    KeyStopped,
    // Edits wait until this person compares someone's words. The items show if this computer opens the current key. A
    // vault's `VaultKeyInfo` names them, as `KeysChanged` or `WordsDiffer`.
    CompareWords,
    // The items show and edits stay here: this computer takes no new key of the team. The owner creates a new team and
    // shares the items there.
    KeyEnded,
    // The items it opens show and edits wait: the team's key, or this account's, is of a kind only a newer app reads.
    UpdateNeeded,
    // The items show and edits wait: the rotation that is due waits for the members the team's keys name as holders
    // past what this app reads, or to be confirmed again (0108).
    RotationBlocked,
}

impl From<TeamAccess> for TeamAccessTag {
    fn from(access: TeamAccess) -> Self {
        match access {
            TeamAccess::Ready => Self::Ready,
            TeamAccess::WaitingForConfirmation => Self::WaitingForConfirmation,
            TeamAccess::NoTeamKey => Self::NoTeamKey,
            TeamAccess::NoAccountKeys => Self::NoAccountKeys,
            TeamAccess::SignInNeeded => Self::SignInNeeded,
            TeamAccess::ApprovalNeeded => Self::ApprovalNeeded,
            TeamAccess::RotationDue => Self::RotationDue,
            TeamAccess::RestartHeld => Self::RestartHeld,
            TeamAccess::KeyStopped => Self::KeyStopped,
            TeamAccess::CompareWords => Self::CompareWords,
            TeamAccess::KeyEnded => Self::KeyEnded,
            TeamAccess::UpdateNeeded => Self::UpdateNeeded,
            TeamAccess::RotationBlocked => Self::RotationBlocked,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamNamedItemInfo {
    pub item: TeamLibraryItemRef,
    pub name: Option<String>,
}

// Any one disables the button.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TeamEncryptionBlockerTag {
    // This account lacks the team key.
    NotHolder,
    RotationDue,
    // A device reported a stopped team key.
    StoppedDevice,
    UnsentEdits { count: u32 },
    OpenConflicts { count: u32 },
    TooLarge { items: Vec<TeamNamedItemInfo> },
    // One this version does not know, by the server's code.
    Unknown { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TeamRiskReasonTag {
    // Never set up encryption.
    NoKeys,
    // Set up, and not confirmed for this team.
    NotConfirmed,
    // Signs in with a license key only.
    LicenseKey,
    // Uses an app that cannot read an encrypted team, on the devices listed.
    OldApp,
    Unknown { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamRiskDeviceInfo {
    pub device: String,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub app_version: Option<String>,
    pub last_seen_ms: Option<i64>,
}

// `account` is spelled as `MemberKeysInfo.account` is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamPersonAtRiskInfo {
    pub account: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub is_self: bool,
    pub reasons: Vec<TeamRiskReasonTag>,
    pub devices: Vec<TeamRiskDeviceInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamEncryptionReadinessInfo {
    pub state: TeamEncryptionTag,
    // Items to encrypt.
    pub unsealed: u32,
    pub blockers: Vec<TeamEncryptionBlockerTag>,
    // Each needs Turn On Anyway.
    pub people: Vec<TeamPersonAtRiskInfo>,
    // This account is the only one holding the team key. It blocks nothing.
    pub sole_holder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TeamConversionPhaseTag {
    Converting,
    // Until `resume_team_conversion`: paused here, after a relaunch, or started on another computer.
    Paused,
    WaitingForDecisions,
    WaitingForNetwork,
    // The core tries again on its next pass; `code` says what it met.
    Failed { code: String },
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TeamUndecidedReasonTag {
    // Its id differs from another item's only in case. Only Remove settles it, and the other item stays.
    SameId,
    // The owner refused it, or a value of it, on this computer. Keep decides for the team alone: it stays refused here.
    NotApplied,
    // As above, with the question still open; Keep leaves it open.
    WaitingForApproval,
    // The connection goes elsewhere than this computer's copy of it.
    NewDestination,
    // The server's copy is not the one this computer has.
    Changed,
    NotOnThisDevice,
    // This device knew the item and kept no copy of it.
    NoLocalCopy,
    // It looks encrypted and does not open.
    Unreadable,
    // Refused once encrypted, as one too large. Keep does nothing: Resume tries it again, and an edit of the item or Remove
    // settles it. Only Remove settles a `secret_key`: an edit keeps the member, which no app knows.
    Refused { code: String },
}

// Where a connection goes and what it runs. A port is text, as the served copy may hold anything.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamConnectionShownInfo {
    pub engine: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub database: Option<String>,
    pub username: Option<String>,
    pub ssh_host: Option<String>,
    pub tunnel_command: Option<String>,
    pub startup_commands: Option<String>,
}

// `path` names the member as the item nests it, as `sshConfig.port`. `value` is None for one whose name reads as a
// secret's.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamMemberShownInfo {
    pub path: String,
    pub value: Option<String>,
}

// One item the owner decides on. Keep vouches for all of it to the whole team, so an app shows `connection`, `query` and
// `others` whole, with no choice preselected.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamUndecidedItemInfo {
    // None for a kind this version does not know, which `kind_name` names.
    pub kind: Option<TeamLibraryKindTag>,
    pub kind_name: String,
    pub id: String,
    // The exact copy shown, passed back with the decision.
    pub digest: String,
    pub name: Option<String>,
    pub connection: Option<TeamConnectionShownInfo>,
    // A saved query's SQL.
    pub query: Option<String>,
    // Every other member the copy sets.
    pub others: Vec<TeamMemberShownInfo>,
    // This computer has the connection with another destination, whatever `reason` says.
    pub destination_changed: bool,
    pub reason: TeamUndecidedReasonTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamConversionInfo {
    pub phase: TeamConversionPhaseTag,
    // Since this computer started or resumed.
    pub done: u32,
    // `done` and what is left; 0 until the server first said. It can grow.
    pub total: u32,
    // Empty while paused.
    pub undecided: Vec<TeamUndecidedItemInfo>,
}

// `keep` false deletes the item for the whole team.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamItemDecisionArg {
    pub kind_name: String,
    pub id: String,
    pub digest: String,
    pub keep: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TeamRestartPreviewInfo {
    // Items this computer sends again under the new key; 0 means the library is gone.
    pub local_items: u32,
    // Of those, the ones a teammate changed since: that change is lost.
    pub newer_on_server: u32,
    // Items only the server has, which nobody can open again.
    pub only_on_server: u32,
}

fn named_item_info(item: TeamNamedItem) -> TeamNamedItemInfo {
    TeamNamedItemInfo {
        item: item_ref_info(item.item),
        name: item.name,
    }
}

fn blocker_tag(blocker: TeamEncryptionBlocker) -> TeamEncryptionBlockerTag {
    match blocker {
        TeamEncryptionBlocker::NotHolder => TeamEncryptionBlockerTag::NotHolder,
        TeamEncryptionBlocker::RotationDue => TeamEncryptionBlockerTag::RotationDue,
        TeamEncryptionBlocker::StoppedDevice => TeamEncryptionBlockerTag::StoppedDevice,
        TeamEncryptionBlocker::UnsentEdits { count } => TeamEncryptionBlockerTag::UnsentEdits { count },
        TeamEncryptionBlocker::OpenConflicts { count } => TeamEncryptionBlockerTag::OpenConflicts { count },
        TeamEncryptionBlocker::TooLarge { items } => TeamEncryptionBlockerTag::TooLarge {
            items: items.into_iter().map(named_item_info).collect(),
        },
        TeamEncryptionBlocker::Unknown { code } => TeamEncryptionBlockerTag::Unknown { code },
    }
}

fn reason_tag(reason: TeamRiskReason) -> TeamRiskReasonTag {
    match reason {
        TeamRiskReason::NoKeys => TeamRiskReasonTag::NoKeys,
        TeamRiskReason::NotConfirmed => TeamRiskReasonTag::NotConfirmed,
        TeamRiskReason::LicenseKey => TeamRiskReasonTag::LicenseKey,
        TeamRiskReason::OldApp => TeamRiskReasonTag::OldApp,
        TeamRiskReason::Unknown { code } => TeamRiskReasonTag::Unknown { code },
    }
}

impl From<TeamRiskDevice> for TeamRiskDeviceInfo {
    fn from(device: TeamRiskDevice) -> Self {
        Self {
            device: device.device,
            name: device.name,
            platform: device.platform,
            app_version: device.app_version,
            last_seen_ms: device.last_seen_ms,
        }
    }
}

fn person_info(person: TeamPersonAtRisk, team: TeamId, names: &Names, me: AccountId) -> TeamPersonAtRiskInfo {
    let named = names.person(team, person.account);
    TeamPersonAtRiskInfo {
        account: person.account.to_wire(),
        name: named.name,
        email: named.email,
        is_self: person.account == me,
        reasons: person.reasons.into_iter().map(reason_tag).collect(),
        devices: person.devices.into_iter().map(TeamRiskDeviceInfo::from).collect(),
    }
}

fn readiness_info(
    readiness: TeamEncryptionReadiness,
    team: TeamId,
    names: &Names,
    me: AccountId,
) -> TeamEncryptionReadinessInfo {
    TeamEncryptionReadinessInfo {
        state: readiness.state.into(),
        unsealed: readiness.unsealed,
        blockers: readiness.blockers.into_iter().map(blocker_tag).collect(),
        people: readiness
            .people
            .into_iter()
            .map(|person| person_info(person, team, names, me))
            .collect(),
        sole_holder: readiness.sole_holder,
    }
}

fn phase_tag(phase: TeamConversionPhase) -> TeamConversionPhaseTag {
    match phase {
        TeamConversionPhase::Converting => TeamConversionPhaseTag::Converting,
        TeamConversionPhase::Paused => TeamConversionPhaseTag::Paused,
        TeamConversionPhase::WaitingForDecisions => TeamConversionPhaseTag::WaitingForDecisions,
        TeamConversionPhase::WaitingForNetwork => TeamConversionPhaseTag::WaitingForNetwork,
        TeamConversionPhase::Failed { code } => TeamConversionPhaseTag::Failed { code },
        TeamConversionPhase::Done => TeamConversionPhaseTag::Done,
    }
}

fn undecided_reason_tag(reason: TeamUndecidedReason) -> TeamUndecidedReasonTag {
    match reason {
        TeamUndecidedReason::SameId => TeamUndecidedReasonTag::SameId,
        TeamUndecidedReason::NotApplied => TeamUndecidedReasonTag::NotApplied,
        TeamUndecidedReason::WaitingForApproval => TeamUndecidedReasonTag::WaitingForApproval,
        TeamUndecidedReason::NewDestination => TeamUndecidedReasonTag::NewDestination,
        TeamUndecidedReason::Changed => TeamUndecidedReasonTag::Changed,
        TeamUndecidedReason::NotOnThisDevice => TeamUndecidedReasonTag::NotOnThisDevice,
        TeamUndecidedReason::NoLocalCopy => TeamUndecidedReasonTag::NoLocalCopy,
        TeamUndecidedReason::Unreadable => TeamUndecidedReasonTag::Unreadable,
        TeamUndecidedReason::Refused { code } => TeamUndecidedReasonTag::Refused { code },
    }
}

impl From<TeamMemberShown> for TeamMemberShownInfo {
    fn from(member: TeamMemberShown) -> Self {
        Self {
            path: member.path,
            value: member.value,
        }
    }
}

fn undecided_info(item: TeamUndecidedItem) -> TeamUndecidedItemInfo {
    TeamUndecidedItemInfo {
        kind: item.library_kind.map(kind_tag),
        kind_name: item.kind.as_str().to_owned(),
        id: item.id,
        digest: item.digest,
        name: item.name,
        connection: item.connection.map(|shown| TeamConnectionShownInfo {
            engine: shown.engine,
            host: shown.host,
            port: shown.port,
            database: shown.database,
            username: shown.username,
            ssh_host: shown.ssh_host,
            tunnel_command: shown.tunnel_command,
            startup_commands: shown.startup_commands,
        }),
        query: item.query,
        others: item.others.into_iter().map(TeamMemberShownInfo::from).collect(),
        destination_changed: item.destination_changed,
        reason: undecided_reason_tag(item.reason),
    }
}

fn conversion_info(conversion: TeamConversion) -> TeamConversionInfo {
    TeamConversionInfo {
        phase: phase_tag(conversion.phase),
        done: conversion.done,
        total: conversion.total,
        undecided: conversion.undecided.into_iter().map(undecided_info).collect(),
    }
}

fn decision(arg: TeamItemDecisionArg) -> Result<TeamItemDecision, CoreError> {
    Ok(TeamItemDecision {
        kind: KindName::parse(&arg.kind_name)?,
        id: arg.id,
        digest: arg.digest,
        keep: arg.keep,
    })
}

impl From<TeamRestartPreview> for TeamRestartPreviewInfo {
    fn from(preview: TeamRestartPreview) -> Self {
        Self {
            local_items: preview.local_items,
            newer_on_server: preview.newer_on_server,
            only_on_server: preview.only_on_server,
        }
    }
}

// Turning it on and the conversion, for the team's owner: anyone else gets `sync.team_library.not_owner`, and an owner
// without a seat `sync.seat_required`.
#[uniffi::export]
impl SyncService {
    // Syncs first, then asks the server, so an edit the app is only about to send is no blocker.
    pub async fn team_encryption_readiness(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<TeamEncryptionReadinessInfo, CoreError> {
        let team = team(&team_id)?;
        let readiness = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_encryption_readiness(team).await
            })
            .await?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let names = engine.names(account.as_ref(), &[team]).await;
            Ok(readiness_info(readiness, team, &names, engine.keys.account()))
        })
        .await
    }

    // `acknowledged` is every `TeamPersonAtRiskInfo.account` shown. `sync.step_up_required` carries the challenge until
    // the person confirms it is them; `sync.team_library.not_ready` means the readiness changed since it was read. It
    // returns once the server took the start, and the items are encrypted in the background from there. Also turns it on
    // again after `Undone`.
    pub async fn turn_on_team_encryption(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        acknowledged: Vec<String>,
    ) -> Result<TeamConversionInfo, CoreError> {
        let (team, acknowledged) = (team(&team_id)?, ids(&acknowledged, account_arg)?);
        let conversion = self
            .on_team_library(expected_owner, move |control| async move {
                control.turn_on_team_encryption(team, acknowledged).await
            })
            .await?;
        Ok(conversion_info(conversion))
    }

    pub async fn resume_team_conversion(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<TeamConversionInfo, CoreError> {
        let team = team(&team_id)?;
        let conversion = self
            .on_team_library(expected_owner, move |control| async move {
                control.resume_team_conversion(team).await
            })
            .await?;
        Ok(conversion_info(conversion))
    }

    pub async fn pause_team_conversion(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<(), CoreError> {
        let team = team(&team_id)?;
        self.on_team_library(expected_owner, move |control| async move {
            control.pause_team_conversion(team).await
        })
        .await
    }

    // None unless the team is being encrypted, or this run finished encrypting it. Never waits on the network.
    pub async fn team_conversion(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<Option<TeamConversionInfo>, CoreError> {
        let team = team(&team_id)?;
        let conversion = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_conversion(team).await
            })
            .await?;
        Ok(conversion.map(conversion_info))
    }

    // Some or all of the items listed. One the server changed since comes back in `undecided` with another digest.
    pub async fn decide_team_items(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        decisions: Vec<TeamItemDecisionArg>,
    ) -> Result<TeamConversionInfo, CoreError> {
        let team = team(&team_id)?;
        let decisions = decisions.into_iter().map(decision).collect::<Result<Vec<_>, _>>()?;
        let conversion = self
            .on_team_library(expected_owner, move |control| async move {
                control.decide_team_items(team, decisions).await
            })
            .await?;
        Ok(conversion_info(conversion))
    }
}

#[uniffi::export]
impl SyncService {
    // After a restore, for an owner or admin: the items this computer holds that the server lost or serves older, and
    // that the core does not send on its own. Empty for anyone else.
    pub async fn team_items_to_send_again(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<Vec<TeamNamedItemInfo>, CoreError> {
        let team = team(&team_id)?;
        let items = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_items_to_send_again(team).await
            })
            .await?;
        Ok(items.into_iter().map(named_item_info).collect())
    }

    pub async fn send_team_items_again(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        items: Vec<TeamLibraryItemRef>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let items: Vec<TeamItemRef> = items.into_iter().map(item_ref).collect();
        let publish = self
            .on_team_library(expected_owner, move |control| async move {
                control.send_team_items_again(team, items).await
            })
            .await?;
        Ok(publish_info(publish))
    }

    // For the owner, before `restart_team_key` when nobody else holds the team's key.
    pub async fn team_restart_preview(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<TeamRestartPreviewInfo, CoreError> {
        let team = team(&team_id)?;
        let preview = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_restart_preview(team).await
            })
            .await?;
        Ok(preview.into())
    }

    // For the owner, after a restart: the items `TeamLibraryTeamInfo.unreadable_items` counts, deleted for the whole
    // team. Answers how many went.
    pub async fn remove_unreadable_team_items(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
    ) -> Result<u32, CoreError> {
        let team = team(&team_id)?;
        self.on_team_library(expected_owner, move |control| async move {
            control.remove_unreadable_team_items(team).await
        })
        .await
    }
}
